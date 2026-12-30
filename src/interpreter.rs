//! Executable Floyd subset: scalar values, global functions, named world classes,
//! class fields, inherited methods, class-body initialization and init() hooks.
//! Interactive input now resolves registered verb patterns and named world objects.
use crate::{
    lexer::Kind,
    object_model::{class_value, ClassRegistry},
    parser::{Expr, Node, Program},
    runtime::{Environment, RuntimeType, Value},
};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, Read, Write},
    path::PathBuf,
};

enum OutputChunk {
    Text(String),
    Image(PathBuf),
    ImageData {
        sidecar: Option<PathBuf>,
        index: i32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExecError {
    Runtime(String),
    Unsupported(&'static str),
    Return(Value),
    Break,
    Halt(i32),
    Quit,
}
impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Runtime(s) => write!(f, "{s}"),
            Self::Unsupported(s) => write!(f, "noch nicht unterstützt: {s}"),
            Self::Return(_) => write!(f, "unerwartetes return"),
            Self::Break => write!(f, "break außerhalb einer Schleife"),
            Self::Halt(code) => write!(f, "halt({code})"),
            Self::Quit => write!(f, "Spielende"),
        }
    }
}
impl std::error::Error for ExecError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerbDefinition {
    /// User-visible verb pattern, for example `"nimm #noun"`.
    pub pattern: String,
    /// Numeric Floyd action code passed to `onAction`.
    pub action: i32,
    /// Whether this is a meta command handled independently of object matching.
    pub meta: bool,
    /// Source declaration order, used to resolve equally matching verbs.
    pub declaration_order: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedCommand {
    verb: VerbDefinition,
    first: Vec<String>,
    second: Vec<String>,
    first_name_indices: Vec<i32>,
    second_name_indices: Vec<i32>,
    second_is_held: bool,
}

/// Read one command in terminal raw mode, supporting history navigation and editing.
/// Non-terminal input keeps the ordinary line-oriented path above.
pub(crate) fn read_interactive_line<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    history: &mut Vec<String>,
    line: &mut String,
    use_terminal_editor: bool,
) -> Result<usize, ExecError> {
    if !use_terminal_editor {
        write!(output, "> ")
            .and_then(|_| output.flush())
            .map_err(|e| ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}")))?;
        line.clear();
        let read = input
            .read_line(line)
            .map_err(|e| ExecError::Runtime(format!("Eingabe fehlgeschlagen: {e}")))?;
        if line.contains('\u{3}') {
            return request_quit(line, output);
        }
        return Ok(read);
    }
    use std::{
        fs::OpenOptions,
        process::{Command, Stdio},
    };
    // Use the controlling terminal explicitly. stdin.lock() can be buffered and
    // stty without an explicit tty can otherwise configure a different stream.
    let mut tty = match OpenOptions::new().read(true).write(true).open("/dev/tty") {
        Ok(file) => file,
        Err(_) => {
            write!(output, "> ")
                .and_then(|_| output.flush())
                .map_err(|e| ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}")))?;
            line.clear();
            return input
                .read_line(line)
                .map_err(|e| ExecError::Runtime(format!("Eingabe fehlgeschlagen: {e}")));
        }
    };
    let stty = ["stty", "/bin/stty", "/usr/bin/stty"]
        .iter()
        .copied()
        .find(|candidate| {
            Command::new(candidate)
                .arg("-g")
                .stdin(
                    tty.try_clone()
                        .ok()
                        .map(Stdio::from)
                        .unwrap_or(Stdio::null()),
                )
                .output()
                .map(|r| r.status.success())
                .unwrap_or(false)
        })
        .unwrap_or("stty");
    let saved_output = Command::new(stty)
        .arg("-g")
        .stdin(Stdio::from(
            tty.try_clone()
                .map_err(|e| ExecError::Runtime(e.to_string()))?,
        ))
        .output()
        .map_err(|e| {
            ExecError::Runtime(format!("Terminalmodus konnte nicht gelesen werden: {e}"))
        })?;
    if !saved_output.status.success() {
        write!(output, "> ")
            .and_then(|_| output.flush())
            .map_err(|e| ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}")))?;
        line.clear();
        return input
            .read_line(line)
            .map_err(|e| ExecError::Runtime(format!("Eingabe fehlgeschlagen: {e}")));
    }
    let saved = String::from_utf8_lossy(&saved_output.stdout)
        .trim()
        .to_string();
    let raw_output = Command::new(stty)
        .args(["-echo", "-icanon", "-isig", "min", "1", "time", "0"])
        .stdin(Stdio::from(
            tty.try_clone()
                .map_err(|e| ExecError::Runtime(e.to_string()))?,
        ))
        .status()
        .map_err(|e| {
            ExecError::Runtime(format!("Terminalmodus konnte nicht gesetzt werden: {e}"))
        })?;
    if !raw_output.success() {
        return Err(ExecError::Runtime(
            "Terminal konnte nicht in den Eingabemodus geschaltet werden".into(),
        ));
    }
    let result = (|| -> Result<usize, ExecError> {
        let mut chars: Vec<char> = Vec::new();
        let mut cursor = 0usize;
        let mut history_index = history.len();
        let mut draft = String::new();
        write!(output, "> ")
            .and_then(|_| output.flush())
            .map_err(|e| ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}")))?;
        loop {
            let mut byte = [0u8; 1];
            if tty
                .read(&mut byte)
                .map_err(|e| ExecError::Runtime(format!("Eingabe fehlgeschlagen: {e}")))?
                == 0
            {
                return Ok(0);
            }
            match byte[0] {
                b'\r' | b'\n' => {
                    *line = chars.iter().collect();
                    writeln!(output).and_then(|_| output.flush()).map_err(|e| {
                        ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}"))
                    })?;
                    if !line.trim().is_empty()
                        && history.last().map(String::as_str) != Some(line.trim())
                    {
                        history.push(line.trim().to_string());
                    }
                    return Ok(line.len() + 1);
                }
                0x04 => {
                    if chars.is_empty() {
                        return Ok(0);
                    }
                }
                0x03 => {
                    return request_quit(line, output);
                }
                0x7f | 0x08 => {
                    if cursor > 0 {
                        chars.remove(cursor - 1);
                        cursor -= 1;
                    }
                }
                0x1b => {
                    let mut introducer = [0u8; 1];
                    if tty.read(&mut introducer).unwrap_or(0) == 0 {
                        continue;
                    }
                    if introducer[0] == b'[' {
                        // CSI sequences can contain parameters: Delete is ESC [ 3 ~.
                        // Read through the final byte so the trailing '~' is never inserted
                        // into the command line as ordinary text.
                        let mut sequence = Vec::new();
                        loop {
                            let mut next = [0u8; 1];
                            if tty.read(&mut next).unwrap_or(0) == 0 {
                                break;
                            }
                            sequence.push(next[0]);
                            if (0x40..=0x7e).contains(&next[0]) {
                                break;
                            }
                            if sequence.len() >= 16 {
                                break;
                            }
                        }
                        if let Some(&final_byte) = sequence.last() {
                            let parameters = String::from_utf8_lossy(
                                &sequence[..sequence.len().saturating_sub(1)],
                            );
                            match final_byte {
                                b'A' if history_index > 0 => {
                                    if history_index == history.len() {
                                        draft = chars.iter().collect();
                                    }
                                    history_index -= 1;
                                    chars = history[history_index].chars().collect();
                                    cursor = chars.len();
                                }
                                b'B' if history_index < history.len() => {
                                    history_index += 1;
                                    chars = if history_index == history.len() {
                                        draft.chars().collect()
                                    } else {
                                        history[history_index].chars().collect()
                                    };
                                    cursor = chars.len();
                                }
                                b'C' if cursor < chars.len() => cursor += 1,
                                b'D' if cursor > 0 => cursor -= 1,
                                b'H' => cursor = 0,
                                b'F' => cursor = chars.len(),
                                b'~' if parameters == "3" && cursor < chars.len() => {
                                    chars.remove(cursor);
                                }
                                b'~' if parameters == "1" || parameters == "7" => cursor = 0,
                                b'~' if parameters == "4" || parameters == "8" => {
                                    cursor = chars.len()
                                }
                                _ => {}
                            }
                        }
                    } else if introducer[0] == b'O' {
                        let mut final_byte = [0u8; 1];
                        if tty.read(&mut final_byte).unwrap_or(0) > 0 {
                            match final_byte[0] {
                                b'H' => cursor = 0,
                                b'F' => cursor = chars.len(),
                                _ => {}
                            }
                        }
                    }
                }
                0x01 => cursor = 0,
                0x05 => cursor = chars.len(),
                b if b >= 0x20 => {
                    let mut bytes = vec![b];
                    let width = if b & 0x80 == 0 {
                        0
                    } else if b & 0xe0 == 0xc0 {
                        1
                    } else if b & 0xf0 == 0xe0 {
                        2
                    } else {
                        3
                    };
                    for _ in 0..width {
                        let mut next = [0u8; 1];
                        if tty.read(&mut next).unwrap_or(0) == 0 {
                            break;
                        }
                        bytes.push(next[0]);
                    }
                    if let Ok(text) = std::str::from_utf8(&bytes) {
                        for ch in text.chars() {
                            chars.insert(cursor, ch);
                            cursor += 1;
                        }
                    }
                }
                _ => {}
            }
            let text: String = chars.iter().collect();
            // Use an absolute terminal column instead of moving left from the end.
            // This avoids off-by-one cursor placement in terminals with a prompt prefix.
            // Floyd's German characters used here occupy one terminal column each.
            let cursor_column = 3 + chars[..cursor]
                .iter()
                .map(|ch| if *ch == '\t' { 8 } else { 1 })
                .sum::<usize>();
            write!(output, "\r\x1b[2K> {}\x1b[{}G", text, cursor_column)
                .and_then(|_| output.flush())
                .map_err(|e| ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}")))?;
        }
    })();
    if let Ok(restore_tty) = tty.try_clone() {
        let _ = Command::new(stty)
            .arg(&saved)
            .stdin(Stdio::from(restore_tty))
            .status();
    }
    result
}

pub(crate) fn read_menu_selection<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    entries: &[String],
    use_terminal: bool,
) -> Result<Option<usize>, ExecError> {
    if !use_terminal {
        let mut line = String::new();
        input
            .read_line(&mut line)
            .map_err(|error| ExecError::Runtime(format!("Menüeingabe fehlgeschlagen: {error}")))?;
        return Ok(line
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|value| value.checked_sub(1))
            .filter(|value| *value < entries.len()));
    }

    use std::{
        fs::OpenOptions,
        io::Read,
        process::{Command, Stdio},
    };
    writeln!(output, "(ESC = zurück  ENTER = Auswahl)").ok();
    for (index, entry) in entries.iter().enumerate() {
        if index == 0 {
            writeln!(output, "\x1b[1m> {}\x1b[0m", entry).ok();
        } else {
            writeln!(output, "  {}", entry).ok();
        }
    }
    output.flush().ok();
    let mut tty = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .map_err(|error| {
            ExecError::Runtime(format!("Terminal konnte nicht geöffnet werden: {error}"))
        })?;
    let stty = ["stty", "/bin/stty", "/usr/bin/stty"]
        .iter()
        .copied()
        .find(|candidate| {
            Command::new(candidate)
                .arg("-g")
                .stdin(
                    tty.try_clone()
                        .ok()
                        .map(Stdio::from)
                        .unwrap_or(Stdio::null()),
                )
                .output()
                .map(|result| result.status.success())
                .unwrap_or(false)
        })
        .unwrap_or("stty");
    let saved = Command::new(stty)
        .arg("-g")
        .stdin(Stdio::from(
            tty.try_clone()
                .map_err(|error| ExecError::Runtime(error.to_string()))?,
        ))
        .output()
        .map_err(|error| ExecError::Runtime(error.to_string()))?;
    let saved = String::from_utf8_lossy(&saved.stdout).trim().to_owned();
    Command::new(stty)
        .args(["-echo", "-icanon", "-isig", "min", "1", "time", "0"])
        .stdin(Stdio::from(
            tty.try_clone()
                .map_err(|error| ExecError::Runtime(error.to_string()))?,
        ))
        .status()
        .map_err(|error| ExecError::Runtime(error.to_string()))?;

    let result = (|| -> Result<Option<usize>, ExecError> {
        let mut selected = 0usize;
        loop {
            let mut byte = [0u8; 1];
            if tty
                .read(&mut byte)
                .map_err(|error| ExecError::Runtime(error.to_string()))?
                == 0
            {
                return Ok(None);
            }
            match byte[0] {
                27 => {
                    let _ = Command::new(stty)
                        .args(["min", "0", "time", "1"])
                        .stdin(Stdio::from(
                            tty.try_clone()
                                .map_err(|error| ExecError::Runtime(error.to_string()))?,
                        ))
                        .status();
                    let mut sequence = [0u8; 2];
                    if tty.read(&mut sequence[..1]).unwrap_or(0) == 0 {
                        let _ = Command::new(stty)
                            .args(["min", "1", "time", "0"])
                            .stdin(Stdio::from(
                                tty.try_clone()
                                    .map_err(|error| ExecError::Runtime(error.to_string()))?,
                            ))
                            .status();
                        return Ok(None);
                    }
                    if sequence[0] != b'[' {
                        let _ = Command::new(stty)
                            .args(["min", "1", "time", "0"])
                            .stdin(Stdio::from(
                                tty.try_clone()
                                    .map_err(|error| ExecError::Runtime(error.to_string()))?,
                            ))
                            .status();
                        return Ok(None);
                    }
                    if tty.read(&mut sequence[1..]).unwrap_or(0) == 0 {
                        let _ = Command::new(stty)
                            .args(["min", "1", "time", "0"])
                            .stdin(Stdio::from(
                                tty.try_clone()
                                    .map_err(|error| ExecError::Runtime(error.to_string()))?,
                            ))
                            .status();
                        return Ok(None);
                    }
                    let _ = Command::new(stty)
                        .args(["min", "1", "time", "0"])
                        .stdin(Stdio::from(
                            tty.try_clone()
                                .map_err(|error| ExecError::Runtime(error.to_string()))?,
                        ))
                        .status();
                    if sequence == [91, 65] {
                        selected = if selected == 0 {
                            entries.len().saturating_sub(1)
                        } else {
                            selected - 1
                        };
                    } else if sequence == [91, 66] {
                        selected = if selected + 1 >= entries.len() {
                            0
                        } else {
                            selected + 1
                        };
                    }
                }
                b'\r' | b'\n' => return Ok(Some(selected)),
                _ => {}
            }
            write!(output, "\x1b[{}A", entries.len()).ok();
            for (index, entry) in entries.iter().enumerate() {
                write!(output, "\x1b[2K\r").ok();
                if index == selected {
                    write!(output, "\x1b[1m> {}\x1b[0m", entry).ok();
                } else {
                    write!(output, "  {}", entry).ok();
                }
                if index + 1 < entries.len() {
                    writeln!(output).ok();
                }
            }
            writeln!(output).ok();
            output.flush().ok();
        }
    })();
    let _ = Command::new(stty)
        .arg(saved)
        .stdin(Stdio::from(
            tty.try_clone()
                .map_err(|error| ExecError::Runtime(error.to_string()))?,
        ))
        .status();
    result
}

pub(crate) fn read_space_pause<R: BufRead, W: Write>(
    input: &mut R,
    _output: &mut W,
    use_terminal: bool,
) -> Result<(), ExecError> {
    if !use_terminal {
        let mut line = String::new();
        input.read_line(&mut line).map_err(|error| {
            ExecError::Runtime(format!("Tasteneingabe fehlgeschlagen: {error}"))
        })?;
        return Ok(());
    }

    use std::{
        fs::OpenOptions,
        io::Read,
        process::{Command, Stdio},
    };
    let mut tty = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .map_err(|error| {
            ExecError::Runtime(format!("Terminal konnte nicht geöffnet werden: {error}"))
        })?;
    let stty = "stty";
    let saved = Command::new(stty)
        .arg("-g")
        .stdin(Stdio::from(
            tty.try_clone()
                .map_err(|error| ExecError::Runtime(error.to_string()))?,
        ))
        .output()
        .map_err(|error| ExecError::Runtime(error.to_string()))?;
    let saved = String::from_utf8_lossy(&saved.stdout).trim().to_owned();
    Command::new(stty)
        .args(["-echo", "-icanon", "-isig", "min", "1", "time", "0"])
        .stdin(Stdio::from(
            tty.try_clone()
                .map_err(|error| ExecError::Runtime(error.to_string()))?,
        ))
        .status()
        .map_err(|error| ExecError::Runtime(error.to_string()))?;
    let mut byte = [0u8; 1];
    let result = tty
        .read_exact(&mut byte)
        .map_err(|error| ExecError::Runtime(error.to_string()));
    let _ = Command::new(stty)
        .arg(saved)
        .stdin(Stdio::from(
            tty.try_clone()
                .map_err(|error| ExecError::Runtime(error.to_string()))?,
        ))
        .status();
    result
}

/// Ctrl-C requests exactly the same frontend action as typing q. The caller
/// displays the common end menu after the terminal mode has been restored.
fn request_quit<W: Write>(line: &mut String, output: &mut W) -> Result<usize, ExecError> {
    line.clear();
    line.push('q');
    writeln!(output)
        .and_then(|_| output.flush())
        .map_err(|e| ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}")))?;
    Ok(line.len() + 1)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GameEndChoice {
    Continue,
    Restart,
    Exit,
}

pub(crate) fn read_game_end_choice<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    use_terminal_editor: bool,
) -> Result<GameEndChoice, ExecError> {
    writeln!(output, "W = weiterspielen, N = neues Spiel, E = Ende")
        .and_then(|_| output.flush())
        .map_err(|e| ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}")))?;
    let mut history = Vec::new();
    let mut line = String::new();
    loop {
        let read =
            read_interactive_line(input, output, &mut history, &mut line, use_terminal_editor)?;
        if read == 0 || read == usize::MAX {
            return Ok(GameEndChoice::Exit);
        }
        match line.trim().to_lowercase().as_str() {
            "w" | "weiter" | "weiterspielen" => return Ok(GameEndChoice::Continue),
            "n" | "nein" | "neues spiel" => return Ok(GameEndChoice::Restart),
            "e" | "ende" | "q" | "quit" | ":q" => return Ok(GameEndChoice::Exit),
            _ => {
                writeln!(output, "Bitte W, N oder E eingeben.")
                    .and_then(|_| output.flush())
                    .map_err(|e| {
                        ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}"))
                    })?;
            }
        }
    }
}

pub struct Interpreter {
    env: Environment,
    functions: Vec<(String, Vec<(String, String)>, Node)>,
    output: Vec<OutputChunk>,
    image_mode: crate::terminal::ImageMode,
    image_root: Option<PathBuf>,
    image_sidecar: Option<PathBuf>,
    steps: usize,
    classes: Option<ClassRegistry>,
    class_fields: HashMap<String, HashMap<String, Value>>,
    class_attributes: HashMap<String, HashSet<String>>,
    class_short_names: HashMap<String, String>,
    object_name_indices: HashMap<String, i32>,
    used_objects: HashSet<String>,
    class_long_descriptions: HashMap<String, String>,
    class_locations: HashMap<String, Option<String>>,
    current_class: Option<String>,
    current_method_owner: Option<String>,
    player: Option<String>,
    actor: Option<String>,
    fetch_count: i32,
    verbs: Vec<VerbDefinition>,
    parser_first: Option<String>,
    parser_second: Option<String>,
    noun: Option<String>,
    topic: String,
    quote: String,
    registered_daemons: Vec<String>,
    registered_timers: Vec<(String, i32)>,
    /// Halt mode requested by the current action. Floyd uses three modes:
    /// 1/2 stop the current object dispatch, while 3 additionally suppresses
    /// daemon and timer processing for this turn.
    halt_mode: Option<i32>,
    clock_minute: i32,
    clock_rate: i32,
    clock_day: i32,
    clock_turn: i32,
    moves: i32,
    scores: i32,
    title: String,
    status_line_format: i32,
    random_state: u64,
    input_words: Vec<String>,
    input_word_index: usize,
}
impl Interpreter {
    /// Create an interpreter with an empty environment and clean game state.
    pub fn new() -> Self {
        Self {
            env: Environment::new(),
            functions: Vec::new(),
            output: Vec::new(),
            image_mode: crate::terminal::ImageMode::Auto,
            image_root: None,
            image_sidecar: None,
            steps: 0,
            classes: None,
            class_fields: HashMap::new(),
            class_attributes: HashMap::new(),
            class_short_names: HashMap::new(),
            object_name_indices: HashMap::new(),
            used_objects: HashSet::new(),
            class_long_descriptions: HashMap::new(),
            class_locations: HashMap::new(),
            current_class: None,
            current_method_owner: None,
            player: None,
            actor: None,
            fetch_count: 0,
            verbs: Vec::new(),
            parser_first: None,
            parser_second: None,
            noun: None,
            topic: String::new(),
            quote: String::new(),
            registered_daemons: Vec::new(),
            registered_timers: Vec::new(),
            halt_mode: None,
            clock_minute: 0,
            clock_rate: 0,
            clock_day: 0,
            clock_turn: 0,
            moves: 0,
            scores: 0,
            title: String::new(),
            status_line_format: 0,
            random_state: 0x9E3779B97F4A7C15,
            input_words: Vec::new(),
            input_word_index: 0,
        }
    }
    fn initialize_program(&mut self, program: &Program) -> Result<(), ExecError> {
        // Initialization follows Floyd's world model: collect global
        // functions, register named classes, execute initialization statements,
        // and finally call main().
        self.functions.clear();
        for item in &program.items {
            if let Node::Function {
                name, params, body, ..
            } = item
            {
                self.functions
                    .push((name.clone(), params.clone(), (**body).clone()));
            }
        }
        let registry = ClassRegistry::from_program(&program.items)
            .map_err(|e| ExecError::Runtime(e.to_string()))?;
        self.classes = Some(registry);
        for item in &program.items {
            if !matches!(item, Node::Function { .. } | Node::Class { .. }) {
                self.statement(item)?;
            }
        }
        self.initialize_classes()?;
        if self.functions.iter().any(|f| f.0 == "main") {
            self.call_function("main", Vec::new())?;
        }
        Ok(())
    }
    /// Initialize and execute a non-interactive Floyd program.
    ///
    /// This entry point is used by audits and tests. It returns the raw Floyd
    /// output buffer instead of writing to a terminal.
    pub fn run(mut self, program: &Program) -> Result<String, ExecError> {
        // Non-interactive execution stops after main(). It is used by audits
        // and tests and therefore never waits for player input.
        for item in &program.items {
            if let Node::Function {
                name, params, body, ..
            } = item
            {
                self.functions
                    .push((name.clone(), params.clone(), (**body).clone()));
            }
        }
        let registry = ClassRegistry::from_program(&program.items)
            .map_err(|e| ExecError::Runtime(e.to_string()))?;
        self.classes = Some(registry);
        for item in &program.items {
            if !matches!(item, Node::Function { .. } | Node::Class { .. }) {
                self.statement(item)?;
            }
        }
        self.initialize_classes()?;
        if self.functions.iter().any(|f| f.0 == "main") {
            self.call_function("main", Vec::new())?;
        }
        Ok(self
            .output
            .into_iter()
            .filter_map(|chunk| match chunk {
                OutputChunk::Text(text) => Some(text),
                OutputChunk::Image(_) | OutputChunk::ImageData { .. } => None,
            })
            .collect())
    }
    /// Runs a Floyd adventure as an interactive terminal session. The existing
    /// `run` API remains a non-interactive mode for tests and tooling.
    #[cfg(test)]
    /// Execute a program with line-oriented interactive input.
    ///
    /// `input` and `output` are injected so callers can use a terminal, a
    /// script, or an in-memory test buffer.
    pub fn run_interactive<R: BufRead, W: Write>(
        self,
        program: &Program,
        input: &mut R,
        output: &mut W,
        ansi: bool,
    ) -> Result<(), ExecError> {
        self.run_interactive_mode(program, input, output, ansi, false)
    }
    /// Interactive terminal entry point. Unlike the testable line-oriented API,
    /// this explicitly enables /dev/tty raw-mode editing and command history.
    /// Execute a program using the terminal editor and command history.
    ///
    /// The generic streams remain injectable for tests; terminal editing is
    /// enabled only when the caller requests it.
    pub fn run_interactive_terminal<R: BufRead, W: Write>(
        self,
        program: &Program,
        input: &mut R,
        output: &mut W,
        ansi: bool,
    ) -> Result<(), ExecError> {
        self.run_interactive_mode(program, input, output, ansi, true)
    }
    /// Select how `showImage("...")` is rendered by the terminal frontend.
    pub fn with_image_mode(mut self, image_mode: crate::terminal::ImageMode) -> Self {
        self.image_mode = image_mode;
        self
    }
    /// Resolve relative image paths against the game's source directory.
    pub fn with_image_root(mut self, image_root: impl Into<PathBuf>) -> Self {
        self.image_root = Some(image_root.into());
        self
    }
    /// Select the historical JavaFloyd `.images` sidecar.
    pub fn with_image_sidecar(mut self, image_sidecar: impl Into<PathBuf>) -> Self {
        self.image_sidecar = Some(image_sidecar.into());
        self
    }
    fn run_interactive_mode<R: BufRead, W: Write>(
        mut self,
        program: &Program,
        input: &mut R,
        output: &mut W,
        ansi: bool,
        use_terminal_editor: bool,
    ) -> Result<(), ExecError> {
        // Each input turn follows the serialized order:
        // parse command -> action hooks -> action dispatch -> events.
        self.initialize_program(program)?;
        self.flush_output(output, ansi)?;
        let mut line = String::new();
        let mut history: Vec<String> = Vec::new();
        loop {
            // Input editing is independent of ANSI output styling. Even when ANSI
            // styling is disabled, an interactive TTY should still get history/cursor keys.
            let read =
                read_interactive_line(input, output, &mut history, &mut line, use_terminal_editor)?;
            if read == 0 || read == usize::MAX {
                break;
            }
            let command = line.trim();
            if command.is_empty() {
                continue;
            }
            // A leading object followed by a comma addresses an NPC. The
            // remaining text is parsed as the order, for example
            // `robot,n` means that the robot receives the north command.
            self.actor = self.player.clone();
            let action_command = if let Some((address, order)) = command.split_once(',') {
                let address = address.trim();
                if let Some((object, _)) = self.resolve_command_object(address, "#noun") {
                    self.actor = Some(object);
                    order.trim()
                } else {
                    command
                }
            } else {
                command
            };
            self.input_words = input_words(action_command);
            self.input_word_index = 0;
            self.topic = action_command
                .split_once(char::is_whitespace)
                .map(|(_, rest)| rest.trim().to_string())
                .unwrap_or_default();
            self.quote = quoted_input_text(action_command).unwrap_or_default();
            // `halt(3)` only applies to the current turn. The original
            // interpreter clears this flag when it starts parsing the next
            // command.
            self.halt_mode = None;
            if command == ":quit" || command == ":q" {
                break;
            }
            let action_result = (|| -> Result<(), ExecError> {
                // Quit commands take precedence over broad noun patterns such as #noun.
                if matches!(action_command.trim().to_lowercase().as_str(), "q" | "quit") {
                    return Err(ExecError::Quit);
                }
                match self.match_verb(action_command) {
                    Some(parsed) => {
                        self.update_game_time();
                        let world_order: Vec<String> = self
                            .classes
                            .as_ref()
                            .map(|r| {
                                r.classes_in_declaration_order()
                                    .iter()
                                    .map(|c| c.name.clone())
                                    .collect()
                            })
                            .unwrap_or_default();
                        for object in &world_order {
                            // beforeAction is a world-wide hook. It runs before
                            // noun dispatch so games can prepare or veto actions.
                            if self
                                .classes
                                .as_ref()
                                .and_then(|r| r.method(object, "beforeAction").ok().flatten())
                                .is_some()
                            {
                                self.call_method(
                                    object,
                                    "beforeAction",
                                    vec![Value::Int(parsed.verb.action)],
                                )?;
                            }
                        }
                        if self.actor != self.player {
                            // Orders addressed to an NPC are offered to that
                            // actor before ordinary object action handling.
                            if let Some(actor) = self.actor.clone() {
                                if self
                                    .classes
                                    .as_ref()
                                    .and_then(|r| r.method(&actor, "onOrder").ok().flatten())
                                    .is_some()
                                {
                                    self.call_method(
                                        &actor,
                                        "onOrder",
                                        vec![Value::Int(parsed.verb.action)],
                                    )?;
                                }
                            }
                        }
                        self.parser_first = parsed.first.first().cloned();
                        self.parser_second = parsed.second.first().cloned();
                        // A single first object becomes the current pronoun
                        // target for subsequent commands.
                        if parsed.first.len() == 1 {
                            self.noun = parsed.first.first().cloned();
                        }
                        if parsed.verb.meta {
                            // Meta verbs bypass noun resolution and go directly
                            // to the player object.
                            let player = self.player.clone().ok_or_else(|| {
                                ExecError::Runtime(
                                    "Spielerobjekt wurde nicht mit setPlayer() gesetzt".into(),
                                )
                            })?;
                            self.call_method(
                                &player,
                                "onAction",
                                vec![Value::Int(parsed.verb.action)],
                            )?;
                        } else if (0..=9).contains(&parsed.verb.action) && parsed.first.is_empty() {
                            // Actions 0..9 are room directions when no noun
                            // was supplied explicitly.
                            let player = self.player.clone().ok_or_else(|| {
                                ExecError::Runtime(
                                    "Spielerobjekt wurde nicht mit setPlayer() gesetzt".into(),
                                )
                            })?;
                            let room = self.room_of(&player).ok_or_else(|| {
                                ExecError::Runtime(
                                    "Der Spieler befindet sich in keinem Raum".into(),
                                )
                            })?;
                            let player_id = self.class_object_id(&player)?;
                            self.call_method(
                                &room,
                                "goto",
                                vec![
                                    Value::Int(parsed.verb.action),
                                    Value::Object(Some(player_id)),
                                ],
                            )?;
                        } else {
                            let mut handled = false;
                            // A #held object is an instrument, not a second action target. Other
                            // two-object commands (e.g. "gib ... an ...") dispatch to both objects.
                            for (target, name_index) in
                                parsed.first.iter().zip(parsed.first_name_indices.iter())
                            {
                                self.object_name_indices.insert(target.clone(), *name_index);
                                self.used_objects.insert(target.clone());
                                handled |= self.dispatch_action_to(target, parsed.verb.action)?;
                                // halt(2) only clears the second noun list in
                                // Floyd. The first list must therefore
                                // continue dispatching; halt(1) and halt(3)
                                // stop both lists.
                                if matches!(self.halt_mode, Some(1 | 3)) {
                                    break;
                                }
                            }
                            if !parsed.second_is_held && self.halt_mode.is_none() {
                                for (target, name_index) in
                                    parsed.second.iter().zip(parsed.second_name_indices.iter())
                                {
                                    self.object_name_indices.insert(target.clone(), *name_index);
                                    self.used_objects.insert(target.clone());
                                    handled |=
                                        self.dispatch_action_to(target, parsed.verb.action)?;
                                    if self.halt_mode.is_some() {
                                        break;
                                    }
                                }
                            }
                            if !handled && self.halt_mode.is_none() {
                                if let Some(actor) =
                                    self.actor.clone().or_else(|| self.player.clone())
                                {
                                    if !self.dispatch_action_to(&actor, parsed.verb.action)? {
                                        self.push_text("Das geht leider nicht.^");
                                    }
                                }
                            }
                        }
                        if self.halt_mode != Some(3) {
                            self.run_daemons_and_timers()?;
                        }
                    }
                    None => self.push_text("Das verstehe ich nicht.^"),
                }
                Ok(())
            })();
            if action_result.is_ok() {
                // Floyd increments the move counter after processing the
                // complete input turn, so action code observes the previous
                // value while daemons and timers are running.
                self.moves = self.moves.saturating_add(1);
            }
            match action_result {
                Ok(()) => self.flush_output(output, ansi)?,
                Err(ExecError::Quit) => {
                    self.flush_output(output, ansi)?;
                    match read_game_end_choice(input, output, use_terminal_editor)? {
                        GameEndChoice::Restart => {
                            self = Interpreter::new();
                            self.initialize_program(program)?;
                            self.flush_output(output, ansi)?;
                        }
                        GameEndChoice::Continue => {}
                        GameEndChoice::Exit => break,
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
    fn update_game_time(&mut self) {
        // Positive rates advance clock minutes. Negative rates implement the
        // serialized turn-based mode using clock_turn as a sub-counter.
        let previous = self.clock_minute;
        self.clock_minute += 1;
        if self.clock_rate < 0 {
            if self.clock_turn == self.clock_rate.abs() {
                self.clock_turn = 0;
            } else {
                self.clock_turn += 1;
            }
        } else {
            self.clock_minute += self.clock_rate;
        }
        self.clock_minute %= 1440;
        if self.clock_minute < previous {
            self.clock_day += 1;
        }
    }
    fn run_daemons_and_timers(&mut self) -> Result<(), ExecError> {
        // Daemons run after each completed action in registration order.
        // Timers decrement once per action and are removed before callbacks,
        // making them one-shot events in the serialized runtime.
        let daemons = self.registered_daemons.clone();
        for object in daemons {
            if self
                .classes
                .as_ref()
                .and_then(|r| r.method(&object, "daemon").ok().flatten())
                .is_some()
            {
                self.call_method(&object, "daemon", Vec::new())?;
            }
        }
        let mut expired = Vec::new();
        for (object, counter) in &mut self.registered_timers {
            if *counter > 0 {
                *counter -= 1;
            }
            if *counter == 0 {
                expired.push(object.clone());
            }
        }
        self.registered_timers.retain(|(_, counter)| *counter != 0);
        for object in expired {
            if self
                .classes
                .as_ref()
                .and_then(|r| r.method(&object, "timeout").ok().flatten())
                .is_some()
            {
                self.call_method(&object, "timeout", Vec::new())?;
            }
        }
        Ok(())
    }
    fn match_verb(&self, command: &str) -> Option<ParsedCommand> {
        // Matching is source-order stable. Noun placeholders use greedy
        // longest-phrase matching, followed by scope filtering.
        let words: Vec<String> = command
            .split_whitespace()
            .map(|w| {
                w.trim_matches(|c: char| c == ',' || c == '?' || c == '!')
                    .to_lowercase()
            })
            .filter(|w| !w.is_empty())
            .collect();
        if words.is_empty() {
            return None;
        }
        for verb in &self.verbs {
            let pattern: Vec<&str> = verb.pattern.split_whitespace().collect();
            let mut pos = 0usize;
            let mut first = Vec::new();
            let mut second = Vec::new();
            let mut first_name_indices = Vec::new();
            let mut second_name_indices = Vec::new();
            let mut list_index = 0usize;
            let mut second_is_held = false;
            let mut valid = true;
            for (pi, token) in pattern.iter().enumerate() {
                if pos >= words.len() {
                    valid = false;
                    break;
                }
                if token.starts_with('#') {
                    let kind = *token;
                    let next_literal = pattern.get(pi + 1).copied();
                    let mut found = None;
                    // Longest matching noun phrase wins, as in the serialized parser's greedy name lookup.
                    for end in (pos + 1..=words.len()).rev() {
                        let phrase = words[pos..end].join(" ");
                        if let Some((object, name_index)) =
                            self.resolve_command_object(&phrase, kind)
                        {
                            found = Some((end, object, name_index));
                            break;
                        }
                        if next_literal.is_none() && kind != "#topic" && end == words.len() {
                            continue;
                        }
                    }
                    if let Some((end, object, name_index)) = found {
                        if list_index == 0 {
                            first.push(object);
                            first_name_indices.push(name_index);
                        } else {
                            second.push(object);
                            second_name_indices.push(name_index);
                            second_is_held = kind == "#held";
                        }
                        pos = end;
                    } else if kind == "#topic" {
                        pos = words.len();
                    } else {
                        valid = false;
                        break;
                    }
                    list_index = 1;
                } else {
                    let alternatives: Vec<&str> = token.split('|').collect();
                    if !alternatives
                        .iter()
                        .any(|a| words[pos] == *a || format!("{}e", a) == words[pos])
                    {
                        valid = false;
                        break;
                    }
                    pos += 1;
                }
            }
            if valid && pos == words.len() {
                return Some(ParsedCommand {
                    verb: verb.clone(),
                    first,
                    second,
                    first_name_indices,
                    second_name_indices,
                    second_is_held,
                });
            }
        }
        None
    }
    fn resolve_command_object(&self, phrase: &str, kind: &str) -> Option<(String, i32)> {
        // Resolve player text to one of Floyd's unique named world objects.
        // Alias normalization handles gender markers, articles, declension,
        // and the natural-language "mit" connector used by German adventures.
        let actor = self.actor.as_ref().or(self.player.as_ref());
        let actor_room = actor.and_then(|a| self.room_of(a));
        let mut candidates: Vec<(usize, String, i32)> = Vec::new();
        for class in self.classes.as_ref()?.classes_in_declaration_order() {
            let name = &class.name;
            let mut aliases = vec![(name.to_lowercase(), 0)];
            if let Some(raw) = self.class_short_names.get(name) {
                // In Floyd, each comma-separated short name may carry its own gender
                // marker. Strip it per alias, not just once at the beginning of the list.
                for (name_index, alias) in raw.split(',').enumerate() {
                    let alias = alias.trim();
                    let alias = alias.trim_start_matches(|c| matches!(c, '+' | '-' | '$' | '&'));
                    // A trailing question mark marks an indeclinable name; it is not part
                    // of the spelling the player has to type.
                    let alias = alias.strip_suffix('?').unwrap_or(alias);
                    let full = alias.replace('*', "").trim().to_lowercase();
                    if !full.is_empty() {
                        aliases.push((full.clone(), name_index as i32));
                    }
                    if let Some((_, noun)) = alias.split_once('*') {
                        if let Some((adjective, _)) = alias.split_once('*') {
                            let adjective = adjective.trim().to_lowercase();
                            let noun = noun.trim().to_lowercase();
                            if !adjective.is_empty() && !noun.is_empty() {
                                for ending in ["e", "es", "en", "em", "er"] {
                                    aliases.push((
                                        format!("{adjective}{ending} {noun}"),
                                        name_index as i32,
                                    ));
                                }
                            }
                        }
                        let noun = noun.trim().to_lowercase();
                        if !noun.is_empty() {
                            aliases.push((noun.clone(), name_index as i32));
                            aliases
                                .push((strip_german_article(&noun).to_string(), name_index as i32));
                        }
                    } else {
                        let without_article = strip_german_article(&full);
                        if without_article != full {
                            aliases.push((without_article.to_string(), name_index as i32));
                        }
                    }
                }
            }
            if self.noun.as_deref() == Some(name.as_str()) {
                let pronouns = match self.object_gender(name) {
                    1 => ["sie", "sie", "ihre", "ihr"],
                    2 => ["es", "es", "seine", "ihm"],
                    4 => ["sie", "sie", "ihre", "ihnen"],
                    _ => ["er", "ihn", "seine", "ihm"],
                };
                aliases.extend(pronouns.into_iter().map(|pronoun| (pronoun.to_string(), 0)));
            }
            if self.player.as_deref() == Some(name.as_str()) {
                aliases.push(("mich".into(), 0));
                aliases.push(("mir".into(), 0));
            }
            if self.actor.as_deref() == Some(name.as_str()) {
                aliases.push(("dich".into(), 0));
                aliases.push(("dir".into(), 0));
            }
            // A natural-language description may insert the connective "mit"
            // ("Tüte mit Erdnüssen") although the short name is "Tüte Erdnüsse".
            // Allow the natural-language connector "mit" inside compound object
            // names ("Tüte mit Erdnüssen"), but never consume a trailing "mit":
            // in patterns such as "öffne #noun mit #held" it belongs to the verb.
            let canonical = |value: &str| {
                let raw: Vec<&str> = value.split_whitespace().collect();
                let words: Vec<String> = raw
                    .iter()
                    .enumerate()
                    .filter(|(i, word)| !(**word == "mit" && *i > 0 && *i + 1 < raw.len()))
                    .map(|(_, word)| {
                        // Accept the dative plural form users naturally type after verbs such
                        // as "gib ... an ...": Erdnüssen -> Erdnüsse.
                        if word.ends_with("n") && word.len() > 4 {
                            word[..word.len() - 1].to_string()
                        } else {
                            (*word).to_string()
                        }
                    })
                    .collect();
                words.join(" ")
            };
            if !aliases
                .iter()
                .any(|(a, _)| a == phrase || canonical(a) == canonical(phrase))
            {
                continue;
            }
            let parent = self.class_locations.get(name).and_then(|p| p.as_ref());
            let in_actor = actor
                .map(|a| name == a || self.is_descendant_of(name, a))
                .unwrap_or(false);
            let in_room = actor_room
                .as_ref()
                .map(|r| self.room_of(name).as_ref() == Some(r) && parent.is_some())
                .unwrap_or(false);
            let in_scope = in_actor || in_room;
            let permitted = match kind {
                "#single" => in_scope,
                "#held" => in_actor,
                "#reachable" => in_scope && !in_actor,
                "#oos" => !in_scope,
                _ => true,
            };
            if permitted {
                candidates.push((
                    aliases
                        .iter()
                        .filter(|(a, _)| a == phrase)
                        .map(|(a, _)| a.len())
                        .max()
                        .unwrap_or(0),
                    name.clone(),
                    aliases
                        .iter()
                        .find(|(a, _)| a == phrase)
                        .map(|(_, index)| *index)
                        .unwrap_or(0),
                ));
            }
        }
        candidates.sort_by(|a, b| b.0.cmp(&a.0));
        candidates
            .into_iter()
            .next()
            .map(|(_, n, index)| (n, index))
    }
    fn is_descendant_of(&self, child: &str, ancestor: &str) -> bool {
        let mut current = Some(child);
        let mut seen = HashSet::new();
        while let Some(name) = current {
            if name == ancestor {
                return true;
            }
            if !seen.insert(name.to_string()) {
                break;
            }
            current = self.class_locations.get(name).and_then(|p| p.as_deref());
        }
        false
    }
    fn method_owner(&self, class: &str, name: &str) -> Option<String> {
        let registry = self.classes.as_ref()?;
        let chain = registry.inheritance_chain(class).ok()?;
        chain
            .iter()
            .rev()
            .find(|def| def.methods.contains_key(name))
            .map(|def| def.name.clone())
    }
    fn dispatch_action_to(&mut self, target: &str, action: i32) -> Result<bool, ExecError> {
        // A true onAction result means the target handled the action. False
        // permits fallback to the actor's handler.
        let method = self
            .classes
            .as_ref()
            .and_then(|r| r.method(target, "onAction").ok().flatten())
            .cloned();
        if let Some(method) = method {
            let owner = self
                .method_owner(target, "onAction")
                .unwrap_or_else(|| target.to_string());
            let result =
                match self.call_method_node(target, &owner, method, vec![Value::Int(action)]) {
                    Ok(value) => value,
                    Err(ExecError::Halt(mode)) => {
                        self.halt_mode = Some(mode);
                        return Ok(true);
                    }
                    Err(error) => return Err(error),
                };
            Ok(truth(&result))
        } else {
            Ok(false)
        }
    }
    fn flush_output<W: Write>(&mut self, output: &mut W, ansi: bool) -> Result<(), ExecError> {
        let pending = std::mem::take(&mut self.output);
        for chunk in pending {
            match chunk {
                OutputChunk::Text(text) => {
                    let rendered = crate::terminal::render(&text, ansi);
                    write!(output, "{rendered}").map_err(|e| {
                        ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}"))
                    })?;
                }
                OutputChunk::Image(path) => {
                    let path = if path.is_relative() {
                        self.image_root
                            .as_ref()
                            .map(|root| root.join(&path))
                            .unwrap_or(path)
                    } else {
                        path
                    };
                    match crate::terminal::render_image(&path, self.image_mode) {
                        Ok(bytes) => output.write_all(&bytes),
                        Err(error) => write!(
                            output,
                            "[Bild konnte nicht dargestellt werden: {} ({error})]\n",
                            path.display()
                        ),
                    }
                    .map_err(|e| {
                        ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}"))
                    })?;
                }
                OutputChunk::ImageData { sidecar, index } => {
                    let result = sidecar
                        .as_deref()
                        .ok_or_else(|| {
                            std::io::Error::new(
                                std::io::ErrorKind::NotFound,
                                "keine .images-Datei für showImage() konfiguriert",
                            )
                        })
                        .and_then(|sidecar| {
                            crate::terminal::render_format_image(sidecar, index, self.image_mode)
                        });
                    match result {
                        Ok(bytes) => output.write_all(&bytes),
                        Err(error) => write!(
                            output,
                            "[Bild {index} konnte nicht dargestellt werden: {error}]\n"
                        ),
                    }
                    .map_err(|e| {
                        ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}"))
                    })?;
                }
            }
        }
        output
            .flush()
            .map_err(|e| ExecError::Runtime(format!("Terminalausgabe fehlgeschlagen: {e}")))
    }
    fn push_text(&mut self, text: impl Into<String>) {
        self.output.push(OutputChunk::Text(text.into()));
    }
    fn push_image(&mut self, path: impl Into<PathBuf>) {
        self.output.push(OutputChunk::Image(path.into()));
    }
    fn tick(&mut self) -> Result<(), ExecError> {
        self.steps += 1;
        if self.steps > 1_000_000 {
            Err(ExecError::Runtime(
                "Ausführungslimit von 1.000.000 Schritten erreicht".into(),
            ))
        } else {
            Ok(())
        }
    }
    fn statement(&mut self, n: &Node) -> Result<(), ExecError> {
        // Count every statement to protect audit and scripted runs from
        // accidental infinite loops without changing language control flow.
        self.tick()?;
        match n {
            Node::Block(xs) => {
                self.env.enter_scope();
                let r = (|| {
                    for x in xs {
                        self.statement(x)?;
                    }
                    Ok(())
                })();
                self.env
                    .leave_scope()
                    .map_err(|e| ExecError::Runtime(e.to_string()))?;
                r
            }
            Node::Variable { ty, declarators } => {
                let scalar = RuntimeType::from_floyd_name(ty)
                    .ok_or(ExecError::Unsupported("Variablentyp"))?;
                for d in declarators {
                    let rt = if d.array_size.is_some() {
                        match scalar {
                            RuntimeType::Int => RuntimeType::IntArray,
                            RuntimeType::String => RuntimeType::StringArray,
                            RuntimeType::Object => RuntimeType::ObjectArray,
                            _ => return Err(ExecError::Unsupported("Arrayelementtyp")),
                        }
                    } else {
                        scalar
                    };
                    self.env
                        .declare(&d.name, rt)
                        .map_err(|e| ExecError::Runtime(e.to_string()))?;
                    if let Some(size) = &d.array_size {
                        let n = as_int(self.expression(size)?)?;
                        if !(0..=100_000).contains(&n) {
                            return Err(ExecError::Runtime(format!(
                                "Arraygröße außerhalb des gültigen Bereichs: {n}"
                            )));
                        }
                        let value = make_array(scalar, n as usize)?;
                        self.env
                            .assign(&d.name, value)
                            .map_err(|e| ExecError::Runtime(e.to_string()))?;
                    }
                    if let Some(e) = &d.init {
                        let v = self.expression(e)?;
                        self.env
                            .assign(&d.name, v)
                            .map_err(|e| ExecError::Runtime(e.to_string()))?;
                    }
                }
                Ok(())
            }
            Node::Expression(Expr::Identifier(name)) if name == "quit" => Err(ExecError::Quit),
            Node::Expression(e) => {
                self.expression(e)?;
                Ok(())
            }
            Node::If {
                condition,
                then_branch,
                else_branch,
            } => {
                if truth(&self.expression(condition)?) {
                    self.statement(then_branch)
                } else if let Some(b) = else_branch {
                    self.statement(b)
                } else {
                    Ok(())
                }
            }
            Node::While { condition, body } => {
                while truth(&self.expression(condition)?) {
                    self.tick()?;
                    match self.statement(body) {
                        Err(ExecError::Break) => break,
                        other => other?,
                    }
                }
                Ok(())
            }
            Node::DoWhile { body, condition } => {
                loop {
                    self.tick()?;
                    match self.statement(body) {
                        Err(ExecError::Break) => break,
                        other => other?,
                    }
                    if !truth(&self.expression(condition)?) {
                        break;
                    }
                }
                Ok(())
            }
            Node::For {
                init,
                condition,
                step,
                body,
            } => {
                if let Some(e) = init {
                    self.expression(e)?;
                }
                loop {
                    if let Some(c) = condition {
                        if !truth(&self.expression(c)?) {
                            break;
                        }
                    }
                    self.tick()?;
                    match self.statement(body) {
                        Err(ExecError::Break) => break,
                        other => other?,
                    }
                    if let Some(s) = step {
                        self.expression(s)?;
                    }
                }
                Ok(())
            }
            Node::Return(e) => Err(ExecError::Return(if let Some(e) = e {
                self.expression(e)?
            } else {
                Value::Void
            })),
            Node::Break => Err(ExecError::Break),
            Node::Empty => Ok(()),
            Node::Fetch { args, body } => self.fetch_statement(args, body),
            Node::Switch { value, body } => self.switch_statement(value, body),
            Node::Case(_) | Node::Default => Ok(()),
            Node::Class { .. } | Node::Function { .. } => Ok(()),
        }
    }
    fn fetch_statement(&mut self, args: &[Expr], body: &Node) -> Result<(), ExecError> {
        if args.len() != 3 {
            return Err(ExecError::Runtime(
                "fetch(): erwartet (Variable, Bedingung, Bereich)".into(),
            ));
        }
        let variable = match &args[0] {
            Expr::Identifier(name) => name.clone(),
            _ => {
                return Err(ExecError::Runtime(
                    "fetch(): erster Parameter muss eine einfache Variable sein".into(),
                ))
            }
        };
        self.fetch_count = 0;
        let scope = as_int(self.expression(&args[2])?)?;
        if scope != 0 && scope != 1 {
            return Err(ExecError::Runtime(
                "fetch(): Bereich muss 0 oder 1 sein".into(),
            ));
        }
        let names: Vec<String> = self
            .classes
            .as_ref()
            .ok_or(ExecError::Unsupported("Klassenmodell"))?
            .classes_in_declaration_order()
            .iter()
            .map(|c| c.name.clone())
            .collect();
        let player_room = if let Some(player) = self.player.clone() {
            self.room_of(&player)
        } else {
            None
        };
        let effective_scope = if player_room.is_none() { 1 } else { scope };
        let mut matches = Vec::new();
        for name in names {
            if effective_scope == 0 {
                let scenery = self
                    .class_attributes
                    .get(&name)
                    .map(|a| a.contains("scenery"))
                    .unwrap_or(false);
                if scenery {
                    if player_room.as_deref() != Some(name.as_str()) {
                        continue;
                    }
                } else if self
                    .class_locations
                    .get(&name)
                    .and_then(|p| p.as_ref())
                    .is_none()
                    || self.room_of(&name) != player_room
                {
                    continue;
                }
            }
            // Serialized Floyd fetch ignores objects that have no short-name declaration.
            if !self.class_short_names.contains_key(&name) {
                continue;
            }
            matches.push(name);
        }
        // Floyd calculates the complete fetch list first: the condition is
        // evaluated for every candidate, and only matching objects contribute to
        // `count`. The body then runs over that stable list.
        let mut selected = Vec::new();
        for name in &matches {
            let value = class_value(self.classes.as_ref().unwrap(), name)
                .map_err(|e| ExecError::Runtime(e.to_string()))?;
            self.assign_fetch_variable(&variable, value)?;
            if truth(&self.expression(&args[1])?) {
                selected.push(name.clone());
            }
        }
        self.fetch_count = i32::try_from(selected.len()).unwrap_or(i32::MAX);
        for name in &selected {
            let value = class_value(self.classes.as_ref().unwrap(), name)
                .map_err(|e| ExecError::Runtime(e.to_string()))?;
            self.assign_fetch_variable(&variable, value)?;
            self.statement(body)?;
        }
        Ok(())
    }
    fn assign_fetch_variable(&mut self, variable: &str, value: Value) -> Result<(), ExecError> {
        if let Some(current) = self.current_class.clone() {
            if let Some(slot) = self
                .class_fields
                .get_mut(&current)
                .and_then(|fields| fields.get_mut(variable))
            {
                if slot.runtime_type() != RuntimeType::Object {
                    return Err(ExecError::Runtime(format!(
                        "fetch(): {variable} muss vom Typ object sein"
                    )));
                }
                *slot = value;
            } else {
                self.env
                    .assign(variable, value)
                    .map_err(|e| ExecError::Runtime(e.to_string()))?;
            }
        } else {
            self.env
                .assign(variable, value)
                .map_err(|e| ExecError::Runtime(e.to_string()))?;
        }
        Ok(())
    }
    fn room_of(&self, name: &str) -> Option<String> {
        // Floyd room resolution starts at the parent and returns the
        // outermost ancestor; an object without a parent has no room (NULL).
        let mut current = self.class_locations.get(name).and_then(|p| p.clone())?;
        let mut seen = HashSet::new();
        while seen.insert(current.clone()) {
            match self.class_locations.get(&current).and_then(|p| p.clone()) {
                Some(parent) => current = parent,
                None => return Some(current),
            }
        }
        None
    }
    fn switch_statement(&mut self, value: &Expr, body: &Node) -> Result<(), ExecError> {
        // Floyd stores each case as its own statement list. Once a case matches,
        // execution falls through subsequent cases until break. The serialized runtime
        // evaluates the default list after the case lists (unless break was raised).
        let selected = self.expression(value)?;
        let nodes = match body {
            Node::Block(xs) => xs.as_slice(),
            other => std::slice::from_ref(other),
        };
        let mut cases: Vec<(&Expr, Vec<&Node>)> = Vec::new();
        let mut default_nodes: Vec<&Node> = Vec::new();
        let mut active: Option<usize> = None;
        let mut in_default = false;
        for node in nodes {
            match node {
                Node::Case(Some(label)) => {
                    cases.push((label, Vec::new()));
                    active = Some(cases.len() - 1);
                    in_default = false;
                }
                Node::Default => {
                    active = None;
                    in_default = true;
                }
                other => {
                    if let Some(i) = active {
                        cases[i].1.push(other);
                    } else if in_default {
                        default_nodes.push(other);
                    }
                }
            }
        }
        let result = (|| -> Result<(), ExecError> {
            let mut first_match = None;
            for (i, (label, _)) in cases.iter().enumerate() {
                if self.expression(label)? == selected {
                    first_match = Some(i);
                    break;
                }
            }
            if let Some(start) = first_match {
                for (_, statements) in cases.iter().skip(start) {
                    for statement in statements {
                        self.statement(statement)?;
                    }
                }
            }
            for statement in &default_nodes {
                self.statement(statement)?;
            }
            Ok(())
        })();
        match result {
            Err(ExecError::Break) => Ok(()),
            other => other,
        }
    }
    fn expression(&mut self, e: &Expr) -> Result<Value, ExecError> {
        match e {
            Expr::Integer(s) => {
                Ok(Value::Int(s.parse().map_err(|_| {
                    ExecError::Runtime(format!("ungültige Zahl {s}"))
                })?))
            }
            Expr::String(s) => {
                let raw = s
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .unwrap_or(s);
                let x = normalize_string_literal(raw).replace('^', "\n");
                Ok(Value::String(self.substitute_text(&x)?))
            }
            Expr::Bool(b) => Ok(Value::Int(if *b { 1 } else { 0 })),
            Expr::Null => Ok(Value::Object(None)),
            Expr::Identifier(n) => {
                if n == "count" {
                    return Ok(Value::Int(self.fetch_count));
                }
                if n == "title" {
                    return Ok(Value::String(self.title.clone()));
                }
                if n == "topic" {
                    return Ok(Value::String(self.topic.clone()));
                }
                if n == "quote" {
                    return Ok(Value::String(self.quote.clone()));
                }
                if n == "player" {
                    return match self.player.clone() {
                        Some(class) => class_value(
                            self.classes
                                .as_ref()
                                .ok_or(ExecError::Unsupported("Klassenmodell"))?,
                            &class,
                        )
                        .map_err(|e| ExecError::Runtime(e.to_string())),
                        None => Ok(Value::Object(None)),
                    };
                }
                if n == "actor" {
                    return match self.actor.clone() {
                        Some(class) => class_value(
                            self.classes
                                .as_ref()
                                .ok_or(ExecError::Unsupported("Klassenmodell"))?,
                            &class,
                        )
                        .map_err(|e| ExecError::Runtime(e.to_string())),
                        None => Ok(Value::Object(None)),
                    };
                }
                if n == "this" {
                    let class = self.current_class.as_ref().ok_or_else(|| {
                        ExecError::Runtime(
                            "this ist nur innerhalb einer Klassenmethode verfügbar".into(),
                        )
                    })?;
                    return class_value(
                        self.classes
                            .as_ref()
                            .ok_or(ExecError::Unsupported("Klassenmodell"))?,
                        class,
                    )
                    .map_err(|e| ExecError::Runtime(e.to_string()));
                }
                if let Some(class) = &self.current_class {
                    if let Some(v) = self.class_fields.get(class).and_then(|m| m.get(n)) {
                        return Ok(v.clone());
                    }
                }
                if let Some(reg) = &self.classes {
                    if let Ok(v) = class_value(reg, n) {
                        return Ok(v);
                    }
                }
                self.env
                    .get(n)
                    .cloned()
                    .map_err(|e| ExecError::Runtime(e.to_string()))
            }
            Expr::Unary { op, value } => {
                let v = self.expression(value)?;
                match *op {
                    Kind::Minus => Ok(Value::Int(-as_int(v)?)),
                    Kind::Plus => Ok(Value::Int(as_int(v)?)),
                    Kind::Not => Ok(Value::Int((!truth(&v)) as i32)),
                    Kind::PlusPlus | Kind::MinusMinus => {
                        let delta = if *op == Kind::PlusPlus { 1 } else { -1 };
                        match &**value {
                            Expr::Identifier(name) => {
                                let old = if name == "player" {
                                    return Err(ExecError::Runtime(
                                        "player kann nicht inkrementiert werden".into(),
                                    ));
                                } else if name == "title" {
                                    return Err(ExecError::Runtime(
                                        "title kann nicht inkrementiert werden".into(),
                                    ));
                                } else if let Some(c) = self.current_class.as_ref() {
                                    self.class_fields
                                        .get(c)
                                        .and_then(|m| m.get(name))
                                        .cloned()
                                        .or_else(|| self.env.get(name).ok().cloned())
                                        .ok_or_else(|| {
                                            ExecError::Runtime(format!(
                                                "unbekannte Variable {name}"
                                            ))
                                        })?
                                } else {
                                    self.env
                                        .get(name)
                                        .cloned()
                                        .map_err(|e| ExecError::Runtime(e.to_string()))?
                                };
                                let new = as_int(old)? + delta;
                                if let Some(c) = self.current_class.clone() {
                                    if let Some(slot) =
                                        self.class_fields.get_mut(&c).and_then(|m| m.get_mut(name))
                                    {
                                        *slot = Value::Int(new);
                                        return Ok(Value::Int(new));
                                    }
                                }
                                self.env
                                    .assign(name, Value::Int(new))
                                    .map_err(|e| ExecError::Runtime(e.to_string()))?;
                                Ok(Value::Int(new))
                            }
                            Expr::Member { object, name } => {
                                let class = if let Expr::Identifier(c) = &**object {
                                    if self.classes.as_ref().and_then(|r| r.get(c).ok()).is_some() {
                                        c.clone()
                                    } else {
                                        let target = self.expression(object)?;
                                        self.object_class(target)?
                                    }
                                } else {
                                    let target = self.expression(object)?;
                                    self.object_class(target)?
                                };
                                let slot = self
                                    .class_fields
                                    .get_mut(&class)
                                    .and_then(|m| m.get_mut(name))
                                    .ok_or_else(|| {
                                        ExecError::Runtime(format!(
                                            "unbekanntes Klassenattribut {class}.{name}"
                                        ))
                                    })?;
                                let new = as_int(slot.clone())? + delta;
                                *slot = Value::Int(new);
                                Ok(Value::Int(new))
                            }
                            _ => Err(ExecError::Unsupported("inkrementierter Ausdruck")),
                        }
                    }
                    _ => Err(ExecError::Unsupported("unärer Operator")),
                }
            }
            Expr::Binary { left, op, right } => {
                if *op == Kind::And {
                    let l = self.expression(left)?;
                    if !truth(&l) {
                        return Ok(Value::Int(0));
                    }
                    return Ok(Value::Int(truth(&self.expression(right)?) as i32));
                }
                if *op == Kind::Or {
                    let l = self.expression(left)?;
                    if truth(&l) {
                        return Ok(Value::Int(1));
                    }
                    return Ok(Value::Int(truth(&self.expression(right)?) as i32));
                }
                if *op == Kind::Assign
                    || matches!(
                        *op,
                        Kind::PlusAssign
                            | Kind::MinusAssign
                            | Kind::StarAssign
                            | Kind::SlashAssign
                            | Kind::PercentAssign
                    )
                {
                    let rhs = self.expression(right)?;
                    let old_for_compound =
                        |old: Value, rhs: Value, op: Kind| -> Result<Value, ExecError> {
                            if op == Kind::Assign {
                                return Ok(rhs);
                            }
                            if op == Kind::PlusAssign {
                                if let (Value::String(a), Value::String(b)) =
                                    (old.clone(), rhs.clone())
                                {
                                    return Ok(Value::String(format!("{a}{b}")));
                                }
                            }
                            let a = as_int(old)?;
                            let b = as_int(rhs)?;
                            Ok(Value::Int(match op {
                                Kind::PlusAssign => a + b,
                                Kind::MinusAssign => a - b,
                                Kind::StarAssign => a * b,
                                Kind::SlashAssign => a.checked_div(b).ok_or_else(|| {
                                    ExecError::Runtime("Division durch null".into())
                                })?,
                                Kind::PercentAssign => a.checked_rem(b).ok_or_else(|| {
                                    ExecError::Runtime("Division durch null".into())
                                })?,
                                _ => a,
                            }))
                        };
                    if let Expr::Identifier(name) = &**left {
                        if name == "title" {
                            let value =
                                old_for_compound(Value::String(self.title.clone()), rhs, *op)?;
                            if let Value::String(text) = value {
                                self.title = text.clone();
                                return Ok(Value::String(text));
                            }
                            return Err(ExecError::Runtime("title erwartet String".into()));
                        }
                        if name == "player" {
                            if *op != Kind::Assign {
                                return Err(ExecError::Runtime(
                                    "player unterstützt nur einfache Zuweisung".into(),
                                ));
                            }
                            let class = self.object_class(rhs)?;
                            self.player = Some(class.clone());
                            self.actor = Some(class.clone());
                            return class_value(
                                self.classes
                                    .as_ref()
                                    .ok_or(ExecError::Unsupported("Klassenmodell"))?,
                                &class,
                            )
                            .map_err(|e| ExecError::Runtime(e.to_string()));
                        }
                        let old_value = if let Some(c) = &self.current_class {
                            self.class_fields.get(c).and_then(|m| m.get(name)).cloned()
                        } else {
                            None
                        };
                        let old = match old_value {
                            Some(v) => v,
                            None => self
                                .env
                                .get(name)
                                .cloned()
                                .map_err(|e| ExecError::Runtime(e.to_string()))?,
                        };
                        let val = old_for_compound(old, rhs, *op)?;
                        if let Some(c) = self.current_class.clone() {
                            if let Some(slot) =
                                self.class_fields.get_mut(&c).and_then(|m| m.get_mut(name))
                            {
                                if slot.runtime_type() != val.runtime_type() {
                                    return Err(ExecError::Runtime(format!(
                                        "Typfehler bei Klassenvariable {name}"
                                    )));
                                }
                                *slot = val.clone();
                                return Ok(val);
                            }
                        }
                        self.env
                            .assign(name, val.clone())
                            .map_err(|e| ExecError::Runtime(e.to_string()))?;
                        return Ok(val);
                    }
                    if let Expr::Member { object, name } = &**left {
                        let class = if let Expr::Identifier(c) = &**object {
                            if c != "this"
                                && self.classes.as_ref().and_then(|r| r.get(c).ok()).is_some()
                            {
                                c.clone()
                            } else {
                                let target = self.expression(object)?;
                                self.object_class(target)?
                            }
                        } else {
                            let target = self.expression(object)?;
                            self.object_class(target)?
                        };
                        let old = self
                            .class_fields
                            .get(&class)
                            .and_then(|m| m.get(name))
                            .cloned()
                            .ok_or_else(|| {
                                ExecError::Runtime(format!(
                                    "unbekanntes Klassenattribut {class}.{name}"
                                ))
                            })?;
                        let val = old_for_compound(old.clone(), rhs, *op)?;
                        if old.runtime_type() != val.runtime_type() {
                            return Err(ExecError::Runtime(format!(
                                "Typfehler bei Klassenattribut {class}.{name}"
                            )));
                        }
                        self.class_fields
                            .get_mut(&class)
                            .and_then(|m| m.get_mut(name))
                            .map(|slot| *slot = val.clone());
                        return Ok(val);
                    }
                    if let Expr::Index { object, index } = &**left {
                        let idx = as_int(self.expression(index)?)?;
                        let old = self.expression(object)?;
                        let new = self.array_set(old, idx, rhs, *op)?;
                        self.assign_array_base(object, new)?;
                        let updated = self.expression(object)?;
                        return self.array_get(updated, idx);
                    }
                    return Err(ExecError::Unsupported("Zuweisung an Nicht-Variable"));
                }
                let a = self.expression(left)?;
                let b = self.expression(right)?;
                binary(a, *op, b)
            }
            Expr::Conditional { condition, yes, no } => {
                if truth(&self.expression(condition)?) {
                    self.expression(yes)
                } else {
                    self.expression(no)
                }
            }
            Expr::Call { callee, args } => {
                // `super.method(...)` is a statically dispatched call to the direct
                // superclass implementation, while retaining the current world object
                // (`this`) as the receiver.
                if let Expr::Member { object, name } = &**callee {
                    if matches!(&**object, Expr::Identifier(keyword) if keyword=="super") {
                        let receiver = self.current_class.clone().ok_or_else(|| {
                            ExecError::Runtime(
                                "super ist nur innerhalb einer Klassenmethode verfügbar".into(),
                            )
                        })?;
                        let owner = self
                            .current_method_owner
                            .clone()
                            .unwrap_or_else(|| receiver.clone());
                        let base = self
                            .classes
                            .as_ref()
                            .and_then(|r| r.get(&owner).ok())
                            .and_then(|d| d.base.clone())
                            .ok_or_else(|| {
                                ExecError::Runtime(format!(
                                    "Klasse {owner} hat keine Basisklasse für super.{name}()"
                                ))
                            })?;
                        let method = self
                            .classes
                            .as_ref()
                            .ok_or(ExecError::Unsupported("Klassenmodell"))?
                            .method(&base, name)
                            .map_err(|e| ExecError::Runtime(e.to_string()))?
                            .cloned()
                            .ok_or_else(|| {
                                ExecError::Runtime(format!(
                                    "unbekannte Basisklassenmethode {base}.{name}"
                                ))
                            })?;
                        let mut values = Vec::new();
                        for arg in args {
                            values.push(self.expression(arg)?);
                        }
                        return self.call_method_node(&receiver, &base, method, values);
                    }
                }
                // Floyds has/toggle/with are internal object functions: their attribute
                // argument is an identifier token, not a variable expression. Resolve the
                // explicit receiver before evaluating any arguments.
                if let Expr::Member { object, name } = &**callee {
                    if name == "isfirst" || name == "issecond" {
                        if !args.is_empty() {
                            return Err(ExecError::Runtime(format!(
                                "{name}(): keine Argumente erwartet"
                            )));
                        }
                        let target = if matches!(&**object, Expr::Identifier(keyword) if keyword=="this")
                        {
                            self.current_class.clone().ok_or_else(|| {
                                ExecError::Runtime(format!("{name}(): kein aktuelles Objekt"))
                            })?
                        } else if let Expr::Identifier(class_name) = &**object {
                            if self
                                .classes
                                .as_ref()
                                .and_then(|r| r.get(class_name).ok())
                                .is_some()
                            {
                                class_name.clone()
                            } else {
                                let value = self.expression(object)?;
                                self.object_class(value)?
                            }
                        } else {
                            let value = self.expression(object)?;
                            self.object_class(value)?
                        };
                        let expected = if name == "isfirst" {
                            self.parser_first.as_ref()
                        } else {
                            self.parser_second.as_ref()
                        };
                        return Ok(Value::Int((expected == Some(&target)) as i32));
                    }
                    if name == "has" || name == "toggle" || name == "with" {
                        let class = if let Expr::Identifier(c) = &**object {
                            if c != "this"
                                && self.classes.as_ref().and_then(|r| r.get(c).ok()).is_some()
                            {
                                c.clone()
                            } else {
                                let target = self.expression(object)?;
                                self.object_class(target)?
                            }
                        } else {
                            let target = self.expression(object)?;
                            self.object_class(target)?
                        };
                        let arg_count = args.len();
                        let mut add = Vec::new();
                        let mut remove = Vec::new();
                        for arg in args {
                            let (attribute, negated) = match arg {
                                Expr::Identifier(a) => (a.clone(), false),
                                Expr::String(a) => (a.clone(), false),
                                Expr::Unary {
                                    op: Kind::Not | Kind::BitNot,
                                    value,
                                } => {
                                    if let Expr::Identifier(a) = &**value {
                                        (a.clone(), true)
                                    } else {
                                        return Err(ExecError::Runtime(format!(
                                            "{name}(): Attributname erwartet"
                                        )));
                                    }
                                }
                                _ => {
                                    return Err(ExecError::Runtime(format!(
                                        "{name}(): Attributname erwartet"
                                    )))
                                }
                            };
                            if negated {
                                remove.push(attribute);
                            } else {
                                add.push(attribute);
                            }
                        }
                        let attrs = self.class_attributes.entry(class).or_default();
                        if name == "has" {
                            if arg_count != 1 || add.len() != 1 || !remove.is_empty() {
                                return Err(ExecError::Runtime(
                                    "has(): genau ein Attribut erwartet".into(),
                                ));
                            }
                            return Ok(Value::Int(attrs.contains(&add[0]) as i32));
                        }
                        if name == "toggle" {
                            if arg_count != 1 || add.len() != 1 || !remove.is_empty() {
                                return Err(ExecError::Runtime(
                                    "toggle(): genau ein Attribut erwartet".into(),
                                ));
                            }
                            let a = add.remove(0);
                            if !attrs.remove(&a) {
                                attrs.insert(a);
                            }
                            return Ok(Value::Void);
                        }
                        for a in add {
                            attrs.insert(a);
                        }
                        for a in remove {
                            attrs.remove(&a);
                        }
                        return Ok(Value::Void);
                    }
                }
                if let Expr::Identifier(name) = &**callee {
                    if name == "setPlayer" {
                        if args.len() != 1 {
                            return Err(ExecError::Runtime(
                                "setPlayer(): genau ein Objekt-Argument erwartet".into(),
                            ));
                        }
                        let value = if let Expr::Identifier(object_name) = &args[0] {
                            if let Some(registry) = &self.classes {
                                if let Ok(value) = class_value(registry, object_name) {
                                    value
                                } else {
                                    self.expression(&args[0])?
                                }
                            } else {
                                self.expression(&args[0])?
                            }
                        } else {
                            self.expression(&args[0])?
                        };
                        let class = self.object_class(value)?;
                        self.player = Some(class.clone());
                        self.actor = Some(class);
                        return Ok(Value::Void);
                    }
                    if name == "setNoun" {
                        if args.len() != 1 {
                            return Err(ExecError::Runtime(
                                "setNoun(): genau ein Objekt-Argument erwartet".into(),
                            ));
                        }
                        let value = self.expression(&args[0])?;
                        self.noun = Some(self.object_class(value)?);
                        return Ok(Value::Void);
                    }
                    if name == "room" {
                        if !args.is_empty() {
                            return Err(ExecError::Runtime(
                                "room(): keine Argumente erwartet".into(),
                            ));
                        }
                        let receiver = self
                            .player
                            .clone()
                            .or_else(|| self.current_class.clone())
                            .ok_or_else(|| {
                            ExecError::Runtime(
                                "room(): kein Spielerobjekt und kein aktuelles Objekt verfügbar"
                                    .into(),
                            )
                        })?;
                        let room = self.room_of(&receiver);
                        let id = room.as_ref().and_then(|n| {
                            self.classes
                                .as_ref()?
                                .classes_in_declaration_order()
                                .iter()
                                .find(|c| &c.name == n)
                                .and_then(|c| u64::try_from(c.declaration_order + 1).ok())
                        });
                        return Ok(Value::Object(id));
                    }
                    if name == "with" {
                        let class = self.current_class.clone().ok_or_else(|| {
                            ExecError::Runtime("with(): kein aktuelles Weltobjekt".into())
                        })?;
                        for arg in args {
                            let (attribute, remove) = match arg {
                                Expr::Identifier(a) => (a.clone(), false),
                                Expr::Unary {
                                    op: Kind::Not | Kind::BitNot,
                                    value,
                                } => {
                                    if let Expr::Identifier(a) = &**value {
                                        (a.clone(), true)
                                    } else {
                                        return Err(ExecError::Runtime(
                                            "with(): Attributname erwartet".into(),
                                        ));
                                    }
                                }
                                _ => {
                                    return Err(ExecError::Runtime(
                                        "with(): Attributname erwartet".into(),
                                    ))
                                }
                            };
                            let attrs = self.class_attributes.entry(class.clone()).or_default();
                            if remove {
                                attrs.remove(&attribute);
                            } else {
                                attrs.insert(attribute);
                            }
                        }
                        return Ok(Value::Void);
                    }
                    if name == "setShort" || name == "setLong" {
                        if args.len() != 1 {
                            return Err(ExecError::Runtime(format!(
                                "{name}(): genau ein String-Argument erwartet"
                            )));
                        }
                        let value = match self.expression(&args[0])? {
                            Value::String(s) => s,
                            _ => {
                                return Err(ExecError::Runtime(format!(
                                    "{name}(): String erwartet"
                                )))
                            }
                        };
                        let class = self.current_class.clone().ok_or_else(|| {
                            ExecError::Runtime(format!("{name}(): kein aktuelles Weltobjekt"))
                        })?;
                        if name == "setShort" {
                            self.class_short_names.insert(class, value);
                        } else {
                            self.class_long_descriptions.insert(class, value);
                        }
                        return Ok(Value::Void);
                    }
                    if name == "getLong" {
                        if !args.is_empty() {
                            return Err(ExecError::Runtime(
                                "getLong(): keine Argumente erwartet".into(),
                            ));
                        }
                        let class = self.current_class.clone().ok_or_else(|| {
                            ExecError::Runtime("getLong(): kein aktuelles Weltobjekt".into())
                        })?;
                        return Ok(Value::String(
                            self.class_long_descriptions
                                .get(&class)
                                .cloned()
                                .unwrap_or_default(),
                        ));
                    }
                    if name == "has" || name == "toggle" {
                        if args.len() != 1 {
                            return Err(ExecError::Runtime(format!(
                                "{name}(): genau ein Attribut erwartet"
                            )));
                        }
                        let attribute = match &args[0] {
                            Expr::Identifier(a) => a.clone(),
                            Expr::String(a) => a.clone(),
                            _ => {
                                return Err(ExecError::Runtime(format!(
                                    "{name}(): Attributname erwartet"
                                )))
                            }
                        };
                        let class = self.current_class.clone().ok_or_else(|| {
                            ExecError::Runtime(format!("{name}(): kein aktuelles Weltobjekt"))
                        })?;
                        let attrs = self.class_attributes.entry(class.clone()).or_default();
                        if name == "has" {
                            return Ok(Value::Int(attrs.contains(&attribute) as i32));
                        }
                        if !attrs.remove(&attribute) {
                            attrs.insert(attribute);
                        }
                        return Ok(Value::Void);
                    }
                    if name == "moveto" {
                        if args.len() != 1 {
                            return Err(ExecError::Runtime(
                                "moveto(): genau ein Zielobjekt erwartet".into(),
                            ));
                        }
                        let dest = self.expression(&args[0])?;
                        let dest_name = match dest {
                            Value::Object(Some(id)) => self
                                .classes
                                .as_ref()
                                .and_then(|r| {
                                    r.classes_in_declaration_order()
                                        .iter()
                                        .find(|c| {
                                            u64::try_from(c.declaration_order + 1).ok() == Some(id)
                                        })
                                        .map(|c| c.name.clone())
                                })
                                .ok_or_else(|| {
                                    ExecError::Runtime("moveto(): unbekanntes Zielobjekt".into())
                                })?,
                            Value::Object(None) => {
                                let moving = self.current_class.clone().ok_or_else(|| {
                                    ExecError::Runtime("moveto(): kein aktuelles Weltobjekt".into())
                                })?;
                                self.class_locations.insert(moving, None);
                                return Ok(Value::Void);
                            }
                            _ => {
                                return Err(ExecError::Runtime("moveto(): Objekt erwartet".into()))
                            }
                        };
                        let moving = self.current_class.clone().ok_or_else(|| {
                            ExecError::Runtime("moveto(): kein aktuelles Weltobjekt".into())
                        })?;
                        if moving == dest_name {
                            return Err(ExecError::Runtime(
                                "moveto(): Objekt kann nicht in sich selbst verschoben werden"
                                    .into(),
                            ));
                        }
                        self.class_locations.insert(moving, Some(dest_name));
                        return Ok(Value::Void);
                    }
                }
                let mut values = Vec::new();
                for a in args {
                    values.push(self.expression(a)?);
                }
                if let Expr::Identifier(name) = &**callee {
                    if name == "verb" {
                        if values.len() != 2 && values.len() != 3 {
                            return Err(ExecError::Runtime(format!(
                                "verb(): 2 oder 3 Argumente erwartet, {} erhalten",
                                values.len()
                            )));
                        }
                        let pattern = match &values[0] {
                            Value::String(s) => s.clone(),
                            _ => {
                                return Err(ExecError::Runtime(
                                    "verb(): Satzschablone muss ein String sein".into(),
                                ))
                            }
                        };
                        if pattern != pattern.to_lowercase() {
                            return Err(ExecError::Runtime(
                                "verb(): Satzschablonen dürfen keine Großbuchstaben enthalten"
                                    .into(),
                            ));
                        }
                        let action = as_int(values[1].clone())?;
                        let meta = if values.len() == 3 {
                            as_int(values[2].clone())?
                        } else {
                            0
                        };
                        if meta != 0 && meta != 1 {
                            return Err(ExecError::Runtime(
                                "verb(): istMetaverb muss 0 oder 1 sein".into(),
                            ));
                        }
                        let declaration_order = self.verbs.len();
                        self.verbs.push(VerbDefinition {
                            pattern,
                            action,
                            meta: meta == 1,
                            declaration_order,
                        });
                        Ok(Value::Void)
                    } else if name == "StatusLineFormat" {
                        if values.len() != 1 {
                            return Err(ExecError::Runtime(
                                "StatusLineFormat(): genau ein Ganzzahlparameter erwartet".into(),
                            ));
                        }
                        self.status_line_format = as_int(values[0].clone())?;
                        Ok(Value::Void)
                    } else if name == "write" {
                        for v in values {
                            self.push_text(display(&v));
                        }
                        Ok(Value::Void)
                    } else if name == "halt" {
                        if values.len() != 1 {
                            return Err(ExecError::Runtime(
                                "halt(): genau einen Ganzzahlparameter erwartet".into(),
                            ));
                        }
                        let code = as_int(values[0].clone())?;
                        if !(1..=3).contains(&code) {
                            return Err(ExecError::Runtime(
                                "halt(): Parameter muss 1, 2 oder 3 sein".into(),
                            ));
                        }
                        Err(ExecError::Halt(code))
                    } else if name == "substr" {
                        if values.len() != 3 {
                            return Err(ExecError::Runtime(format!(
                                "substr(): 3 Argumente erwartet, {} erhalten",
                                values.len()
                            )));
                        }
                        let source = match &values[0] {
                            Value::String(value) => value,
                            _ => {
                                return Err(ExecError::Runtime(
                                    "Erstes Argument von substr muss vom Typ string sein".into(),
                                ))
                            }
                        };
                        let start = as_int(values[1].clone())?;
                        let length = as_int(values[2].clone())?;
                        if start < 0 || length < 0 {
                            return Err(ExecError::Runtime(
                                "substr(): Position und Länge dürfen nicht negativ sein".into(),
                            ));
                        }
                        let chars: Vec<char> = source.chars().collect();
                        let begin = start as usize;
                        let end = begin.saturating_add(length as usize);
                        if begin > chars.len() || end > chars.len() {
                            return Err(ExecError::Runtime(format!("substr(): Bereich {start}..{end} liegt außerhalb des Strings mit {} Zeichen",chars.len())));
                        }
                        Ok(Value::String(chars[begin..end].iter().collect()))
                    } else if matches!(
                        name.as_str(),
                        "in" | "location"
                            | "getShort"
                            | "getLong"
                            | "pnoun"
                            | "pluralInside"
                            | "name"
                            | "isfirst"
                            | "issecond"
                            | "used"
                            | "items"
                            | "objectsInside"
                            | "startDaemon"
                            | "stopDaemon"
                            | "startTimer"
                            | "stopTimer"
                    ) && !(name == "objectsInside" && !values.is_empty())
                    {
                        let class = self.current_class.clone().ok_or_else(|| {
                            ExecError::Runtime(format!("{name}(): kein aktuelles Weltobjekt"))
                        })?;
                        self.call_method(&class, name, values)
                    } else if let Some(class) = self.current_class.clone() {
                        if self
                            .classes
                            .as_ref()
                            .and_then(|r| r.method(&class, name).ok().flatten())
                            .is_some()
                        {
                            self.call_method(&class, name, values)
                        } else {
                            self.call_function(name, values)
                        }
                    } else {
                        self.call_function(name, values)
                    }
                } else if let Expr::Member { object, name } = &**callee {
                    let class = if let Expr::Identifier(c) = &**object {
                        if c != "this"
                            && self.classes.as_ref().and_then(|r| r.get(c).ok()).is_some()
                        {
                            c.clone()
                        } else {
                            let target = self.expression(object)?;
                            self.object_class(target)?
                        }
                    } else {
                        let target = self.expression(object)?;
                        self.object_class(target)?
                    };
                    self.call_method(&class, name, values)
                } else {
                    Err(ExecError::Unsupported("indirekter Funktionsaufruf"))
                }
            }
            Expr::Member { object, name } => {
                let class = if let Expr::Identifier(c) = &**object {
                    if c != "this" && self.classes.as_ref().and_then(|r| r.get(c).ok()).is_some() {
                        c.clone()
                    } else {
                        let target = self.expression(object)?;
                        self.object_class(target)?
                    }
                } else {
                    let target = self.expression(object)?;
                    self.object_class(target)?
                };
                self.class_fields
                    .get(&class)
                    .and_then(|m| m.get(name))
                    .cloned()
                    .ok_or_else(|| {
                        ExecError::Runtime(format!("unbekannte Klassenvariable {class}.{name}"))
                    })
            }
            Expr::List(items) => {
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    values.push(self.expression(item)?);
                }
                if values.is_empty() {
                    return Ok(Value::IntArray(Vec::new()));
                }
                match &values[0] {
                    Value::Int(_) => Ok(Value::IntArray(
                        values
                            .into_iter()
                            .map(as_int)
                            .collect::<Result<Vec<_>, _>>()?,
                    )),
                    Value::String(_) => values
                        .into_iter()
                        .map(|v| {
                            if let Value::String(s) = v {
                                Ok(s)
                            } else {
                                Err(ExecError::Runtime("gemischte Typen in String-Liste".into()))
                            }
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .map(Value::StringArray),
                    Value::Object(_) => values
                        .into_iter()
                        .map(|v| {
                            if let Value::Object(o) = v {
                                Ok(o)
                            } else {
                                Err(ExecError::Runtime("gemischte Typen in Objekt-Liste".into()))
                            }
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .map(Value::ObjectArray),
                    _ => Err(ExecError::Runtime(
                        "Listeninitialisierung unterstützt nur int, string und object".into(),
                    )),
                }
            }
            Expr::Index { object, index } => {
                let array = self.expression(object)?;
                let idx = as_int(self.expression(index)?)?;
                self.array_get(array, idx)
            }
        }
    }
    fn object_gender(&self, class: &str) -> i32 {
        match self
            .class_short_names
            .get(class)
            .and_then(|s| s.chars().next())
        {
            None | Some('+') => 0,
            Some('-') => 1,
            Some('$') => 3,
            Some('&') => 4,
            Some(_) => 2,
        }
    }
    fn format_short_name(&self, class: &str, casus: i32, article: i32) -> String {
        let raw = self
            .class_short_names
            .get(class)
            .cloned()
            .unwrap_or_default();
        if raw.is_empty() {
            return format!("<ShortName fehlt:{class}>");
        }
        let first = raw.split(',').next().unwrap_or("").trim();
        let marker = first.chars().next().unwrap_or(' ');
        let gender = self.object_gender(class);
        let body = if matches!(marker, '+' | '-' | '$' | '&') {
            &first[marker.len_utf8()..]
        } else {
            first
        };
        let (adj, raw_noun) = if let Some((a, n)) = body.split_once('*') {
            (Some(a.trim()), n.trim())
        } else {
            (None, body.trim())
        };
        let indeclinable = raw_noun.ends_with('?');
        let noun = raw_noun.trim_end_matches('?');
        if marker == '$' {
            return noun.to_string();
        }
        let plural = gender == 4;
        let g = if plural { 0 } else { gender.min(2) as usize };
        let definite = [
            ["der ", "die ", "das "],
            ["den ", "die ", "das "],
            ["des ", "der ", "des "],
            ["dem ", "der ", "dem "],
        ];
        let indefinite = [
            ["ein ", "eine ", "ein "],
            ["einen ", "eine ", "ein "],
            ["eines ", "einer ", "eines "],
            ["einem ", "einer ", "einem "],
        ];
        let plural_articles = ["die ", "die ", "der ", "den "];
        let prefix = match article {
            0 => "",
            1 => {
                if plural {
                    plural_articles[casus as usize]
                } else {
                    definite[casus as usize][g]
                }
            }
            _ => {
                if plural {
                    plural_articles[casus as usize]
                } else {
                    indefinite[casus as usize][g]
                }
            }
        };
        let mut inflected = noun.to_string();
        if casus == 1
            && !indeclinable
            && g == 0
            && !plural
            && !noun.is_empty()
            && !noun.chars().skip(1).any(char::is_uppercase)
            && !noun.ends_with('n')
            && !noun.ends_with("ling")
            && !noun.ends_with("er")
            && !(noun.ends_with('e')
                && noun
                    .chars()
                    .rev()
                    .nth(1)
                    .map(|c| c == 'i' || c == 'e')
                    .unwrap_or(false))
        {
            inflected.push('n');
        }
        if casus == 2 && !plural && g == 0 && !noun.ends_with('s') {
            inflected.push_str("s");
        }
        if casus == 3 && plural && !noun.ends_with('n') {
            inflected.push('n');
        }
        if let Some(adjective) = adj {
            let ending = if article == 1 {
                match (casus, g) {
                    (0, 0) => "e",
                    (0, 1 | 2) => "e",
                    (1, 0) => "en",
                    (1, 1 | 2) => "e",
                    (2, _) | (3, _) => "en",
                    _ => "e",
                }
            } else {
                match (casus, g) {
                    (0, 0) => "er",
                    (0, 1) => "e",
                    (0, 2) => "es",
                    (1, 0) => "en",
                    (1, 1) => "e",
                    (1, 2) => "es",
                    (2, 0) => "en",
                    (2, 1) => "er",
                    (2, 2) => "en",
                    (3, 0) => "em",
                    (3, 1) => "er",
                    (3, 2) => "em",
                    _ => "e",
                }
            };
            inflected = format!("{}{} {}", adjective, ending, inflected);
        }
        format!("{}{}", prefix, inflected)
    }
    fn substitute_text(&self, text: &str) -> Result<String, ExecError> {
        let mut out = String::new();
        let mut rest = text;
        while let Some(start) = rest.find('<') {
            out.push_str(&rest[..start]);
            let after = &rest[start + 1..];
            let Some(end) = after.find('>') else {
                out.push_str(&rest[start..]);
                rest = "";
                break;
            };
            let token = &after[..end];
            let parts: Vec<&str> = token.split_whitespace().collect();
            if parts.len() == 2 && is_substitution_article(parts[0]) {
                if let Some(class) = self.substitution_object(parts[1]) {
                    out.push_str(&self.format_substitution_object(&class, parts[0]));
                } else {
                    out.push_str(&format!("<{token}>"));
                }
            } else if parts.len() == 4 && is_substitution_article(parts[0]) {
                if let Some(class) = self.substitution_object(parts[1]) {
                    out.push_str(&self.format_substitution_object(&class, parts[0]));
                    out.push(' ');
                    out.push_str(if self.actor == self.player {
                        parts[2]
                    } else {
                        parts[3]
                    });
                } else {
                    out.push_str(&format!("<{token}>"));
                }
            } else if parts.len() == 2 {
                // Non-article substitutions are verb forms: the first form is used
                // when the player acts, the second when an NPC is the actor.
                out.push_str(if self.actor == self.player {
                    parts[0]
                } else {
                    parts[1]
                });
            } else {
                out.push_str(&format!("<{token}>"));
            }
            rest = &after[end + 1..];
        }
        out.push_str(rest);
        Ok(out)
    }
    fn substitution_object(&self, name: &str) -> Option<String> {
        match name {
            "this" => self.current_class.clone(),
            "player" => self.player.clone(),
            "actor" => self.actor.clone(),
            _ => self
                .current_class
                .as_ref()
                .and_then(|c| self.class_fields.get(c).and_then(|m| m.get(name)))
                .and_then(|v| match v {
                    Value::Object(Some(id)) => self
                        .classes
                        .as_ref()?
                        .classes_in_declaration_order()
                        .iter()
                        .find(|d| u64::try_from(d.declaration_order + 1).ok() == Some(*id))
                        .map(|d| d.name.clone()),
                    _ => None,
                })
                .or_else(|| {
                    self.env.get(name).ok().and_then(|v| match v {
                        Value::Object(Some(id)) => self
                            .classes
                            .as_ref()?
                            .classes_in_declaration_order()
                            .iter()
                            .find(|d| u64::try_from(d.declaration_order + 1).ok() == Some(*id))
                            .map(|d| d.name.clone()),
                        _ => None,
                    })
                }),
        }
    }
    fn format_substitution_object(&self, class: &str, article: &str) -> String {
        let bare = article.trim_start_matches(|c| c == '~' || c == '!');
        let casus = match bare.to_lowercase().as_str() {
            "den" | "einen" => 1,
            "des" | "eines" => 2,
            "dem" | "einem" | "einer" => 3,
            _ => 0,
        };
        if self.player.as_deref() == Some(class) {
            let pronoun = match casus {
                0 => "du",
                1 => "dich",
                2 | 3 => "dir",
                _ => "du",
            };
            return if article
                .chars()
                .next()
                .map(char::is_uppercase)
                .unwrap_or(false)
            {
                capitalize_first(pronoun)
            } else {
                pronoun.to_string()
            };
        }
        let mode = if article.starts_with('~') {
            0
        } else if article.starts_with('!') {
            2
        } else if article.starts_with('e') {
            2
        } else {
            1
        };
        let mut value = self.format_short_name(class, casus, mode);
        if article.starts_with('!') {
            value = match (casus, self.object_gender(class)) {
                (1, 0) => value.replacen("den ", "keinen ", 1),
                (0, 1) => value.replacen("die ", "keine ", 1),
                _ => value.replacen("das ", "kein ", 1),
            };
        }
        if article
            .chars()
            .next()
            .map(char::is_uppercase)
            .unwrap_or(false)
        {
            capitalize_first(&value)
        } else {
            value
        }
    }
    fn class_object_id(&self, name: &str) -> Result<u64, ExecError> {
        self.classes
            .as_ref()
            .and_then(|r| {
                r.classes_in_declaration_order()
                    .iter()
                    .find(|c| c.name == name)
                    .and_then(|c| u64::try_from(c.declaration_order + 1).ok())
            })
            .ok_or_else(|| ExecError::Runtime(format!("unbekanntes Weltobjekt '{name}'")))
    }
    fn object_class(&self, value: Value) -> Result<String, ExecError> {
        let id = match value {
            Value::Object(Some(id)) => id,
            _ => return Err(ExecError::Runtime("Objekt erwartet".into())),
        };
        self.classes
            .as_ref()
            .and_then(|r| {
                r.classes_in_declaration_order()
                    .iter()
                    .find(|c| u64::try_from(c.declaration_order + 1).ok() == Some(id))
                    .map(|c| c.name.clone())
            })
            .ok_or_else(|| ExecError::Runtime("unbekanntes Objekt".into()))
    }
    fn array_get(&self, array: Value, index: i32) -> Result<Value, ExecError> {
        if index < 0 {
            return Err(ExecError::Runtime(format!(
                "Arrayindex {index} außerhalb des gültigen Bereichs"
            )));
        }
        let i = index as usize;
        match array {
            Value::IntArray(v) => v.get(i).copied().map(Value::Int),
            Value::StringArray(v) => v.get(i).cloned().map(Value::String),
            Value::ObjectArray(v) => v.get(i).copied().map(Value::Object),
            _ => return Err(ExecError::Runtime("Array erwartet".into())),
        }
        .ok_or_else(|| {
            ExecError::Runtime(format!(
                "Arrayindex {index} außerhalb des gültigen Bereichs"
            ))
        })
    }
    fn array_set(
        &self,
        array: Value,
        index: i32,
        rhs: Value,
        op: Kind,
    ) -> Result<Value, ExecError> {
        if index < 0 {
            return Err(ExecError::Runtime(format!(
                "Arrayindex {index} außerhalb des gültigen Bereichs"
            )));
        }
        let i = index as usize;
        let mut result = array;
        match &mut result {
            Value::IntArray(v) => {
                let slot = v.get_mut(i).ok_or_else(|| {
                    ExecError::Runtime(format!(
                        "Arrayindex {index} außerhalb des gültigen Bereichs"
                    ))
                })?;
                let val = if op == Kind::Assign {
                    as_int(rhs)?
                } else {
                    let a = *slot;
                    let b = as_int(rhs)?;
                    compound_int(a, b, op)?
                };
                *slot = val;
            }
            Value::StringArray(v) => {
                if op != Kind::Assign {
                    return Err(ExecError::Runtime(
                        "zusammengesetzte Zuweisung für String-Array nicht unterstützt".into(),
                    ));
                }
                let slot = v.get_mut(i).ok_or_else(|| {
                    ExecError::Runtime(format!(
                        "Arrayindex {index} außerhalb des gültigen Bereichs"
                    ))
                })?;
                if let Value::String(x) = rhs {
                    *slot = x
                } else {
                    return Err(ExecError::Runtime("String-Array erwartet String".into()));
                }
            }
            Value::ObjectArray(v) => {
                if op != Kind::Assign {
                    return Err(ExecError::Runtime(
                        "zusammengesetzte Zuweisung für Objekt-Array nicht unterstützt".into(),
                    ));
                }
                let slot = v.get_mut(i).ok_or_else(|| {
                    ExecError::Runtime(format!(
                        "Arrayindex {index} außerhalb des gültigen Bereichs"
                    ))
                })?;
                if let Value::Object(x) = rhs {
                    *slot = x
                } else {
                    return Err(ExecError::Runtime("Objekt-Array erwartet Objekt".into()));
                }
            }
            _ => return Err(ExecError::Runtime("Array erwartet".into())),
        }
        Ok(result)
    }
    fn assign_array_base(&mut self, base: &Expr, new_value: Value) -> Result<(), ExecError> {
        match base {
            Expr::Identifier(n) => {
                if let Some(c) = self.current_class.clone() {
                    if let Some(slot) = self.class_fields.get_mut(&c).and_then(|m| m.get_mut(n)) {
                        *slot = new_value;
                        return Ok(());
                    }
                }
                self.env
                    .assign(n, new_value)
                    .map_err(|e| ExecError::Runtime(e.to_string()))
            }
            Expr::Member { object, name } => {
                let c = if let Expr::Identifier(n) = &**object {
                    if n != "this" && self.classes.as_ref().and_then(|r| r.get(n).ok()).is_some() {
                        n.clone()
                    } else {
                        let target = self.expression(object)?;
                        self.object_class(target)?
                    }
                } else {
                    let target = self.expression(object)?;
                    self.object_class(target)?
                };
                let slot = self
                    .class_fields
                    .get_mut(&c)
                    .and_then(|m| m.get_mut(name))
                    .ok_or_else(|| ExecError::Runtime(format!("unbekanntes Feld {c}.{name}")))?;
                *slot = new_value;
                Ok(())
            }
            _ => Err(ExecError::Unsupported(
                "Arraybasis ist keine Variable oder Objektfeld",
            )),
        }
    }
    fn initialize_classes(&mut self) -> Result<(), ExecError> {
        let names: Vec<String> = self
            .classes
            .as_ref()
            .unwrap()
            .classes_in_declaration_order()
            .iter()
            .filter(|c| !c.is_abstract)
            .map(|c| c.name.clone())
            .collect();
        for name in &names {
            let chain = self
                .classes
                .as_ref()
                .unwrap()
                .inheritance_chain(name)
                .map_err(|e| ExecError::Runtime(e.to_string()))?;
            let mut fields = HashMap::new();
            let attributes = HashSet::new();
            for def in &chain {
                for (field, ty, _, array_size) in &def.fields {
                    let scalar = RuntimeType::from_floyd_name(ty)
                        .ok_or(ExecError::Unsupported("Klassenfeldtyp"))?;
                    let rt = if array_size.is_some() {
                        match scalar {
                            RuntimeType::Int => RuntimeType::IntArray,
                            RuntimeType::String => RuntimeType::StringArray,
                            RuntimeType::Object => RuntimeType::ObjectArray,
                            _ => return Err(ExecError::Unsupported("Klassenfeld-Arraytyp")),
                        }
                    } else {
                        scalar
                    };
                    fields
                        .entry(field.clone())
                        .or_insert_with(|| Value::default_for(rt));
                }
            }
            self.class_fields.insert(name.clone(), fields);
            self.class_attributes.insert(name.clone(), attributes);
            self.class_locations.insert(name.clone(), None);
            self.class_short_names.remove(name);
            self.class_long_descriptions.remove(name);
        }
        for name in &names {
            let chain = self
                .classes
                .as_ref()
                .unwrap()
                .inheritance_chain(name)
                .map_err(|e| ExecError::Runtime(e.to_string()))?;
            self.current_class = Some(name.clone());
            let mut initialized = HashSet::new();
            for def in &chain {
                for (field, ty, init, array_size) in &def.fields {
                    if initialized.insert(field.clone()) {
                        if let Some(size) = array_size {
                            let n = as_int(self.expression(size)?)?;
                            if !(0..=100_000).contains(&n) {
                                return Err(ExecError::Runtime(format!(
                                    "Arraygröße außerhalb des gültigen Bereichs: {n}"
                                )));
                            }
                            let scalar = RuntimeType::from_floyd_name(ty)
                                .ok_or(ExecError::Unsupported("Klassenfeldtyp"))?;
                            let value = make_array(scalar, n as usize)?;
                            if let Some(slot) = self
                                .class_fields
                                .get_mut(name)
                                .and_then(|m| m.get_mut(field))
                            {
                                *slot = value;
                            }
                        }
                        if let Some(expr) = init {
                            let value = self.expression(expr)?;
                            if let Some(slot) = self
                                .class_fields
                                .get_mut(name)
                                .and_then(|m| m.get_mut(field))
                            {
                                *slot = value;
                            }
                        }
                    }
                }
                for member in &def.init_statements {
                    self.statement(member)?;
                }
            }
        }
        for name in &names {
            let chain = self
                .classes
                .as_ref()
                .unwrap()
                .inheritance_chain(name)
                .map_err(|e| ExecError::Runtime(e.to_string()))?;
            for def in chain {
                if let Some(method) = def.methods.get("init").cloned() {
                    self.call_method_node(name, &def.name, method, Vec::new())?;
                }
            }
        }
        self.current_class = None;
        Ok(())
    }
    fn call_method(
        &mut self,
        class: &str,
        name: &str,
        args: Vec<Value>,
    ) -> Result<Value, ExecError> {
        if name == "isfirst" || name == "issecond" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(format!(
                    "{name}(): keine Argumente erwartet"
                )));
            }
            let expected = if name == "isfirst" {
                self.parser_first.as_deref()
            } else {
                self.parser_second.as_deref()
            };
            return Ok(Value::Int((expected == Some(class)) as i32));
        }
        if name == "setShort" || name == "setLong" {
            if args.len() != 1 {
                return Err(ExecError::Runtime(format!(
                    "{name}(): genau ein String-Argument erwartet"
                )));
            }
            let value = match args.into_iter().next().unwrap() {
                Value::String(s) => s,
                _ => return Err(ExecError::Runtime(format!("{name}(): String erwartet"))),
            };
            if name == "setShort" {
                self.class_short_names.insert(class.to_string(), value);
            } else {
                self.class_long_descriptions
                    .insert(class.to_string(), value);
            }
            return Ok(Value::Void);
        }
        if name == "startDaemon" || name == "stopDaemon" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(format!(
                    "{name}(): keine Argumente erwartet"
                )));
            }
            if name == "startDaemon" {
                if !self.registered_daemons.contains(&class.to_string()) {
                    self.registered_daemons.push(class.to_string());
                }
            } else {
                self.registered_daemons.retain(|item| item != class);
            }
            return Ok(Value::Void);
        }
        if name == "startTimer" || name == "stopTimer" {
            if name == "stopTimer" {
                if !args.is_empty() {
                    return Err(ExecError::Runtime(
                        "stopTimer(): keine Argumente erwartet".into(),
                    ));
                }
                self.registered_timers.retain(|(item, _)| item != class);
                return Ok(Value::Void);
            }
            if args.len() != 1 {
                return Err(ExecError::Runtime(
                    "startTimer(): genau eine Zuganzahl erwartet".into(),
                ));
            }
            let moves = as_int(args[0].clone())?;
            if !self.registered_timers.iter().any(|(item, _)| item == class) {
                self.registered_timers.push((class.to_string(), moves));
            }
            return Ok(Value::Void);
        }
        if name == "objectsInside" || name == "items" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(format!(
                    "{name}(): keine Argumente erwartet"
                )));
            }
            let player = self.player.clone();
            let count = self
                .class_locations
                .iter()
                .filter(|(child, parent)| {
                    parent.as_deref() == Some(class)
                        && (name == "items"
                            || (!self
                                .class_attributes
                                .get(*child)
                                .map(|a| a.contains("hidden"))
                                .unwrap_or(false)
                                && player.as_deref() != Some(child.as_str())))
                })
                .count();
            return Ok(Value::Int(i32::try_from(count).unwrap_or(i32::MAX)));
        }
        if name == "getLong" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "getLong(): keine Argumente erwartet".into(),
                ));
            }
            return Ok(Value::String(
                self.class_long_descriptions
                    .get(class)
                    .cloned()
                    .unwrap_or_default(),
            ));
        }
        if name == "gender" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "gender(): keine Argumente erwartet".into(),
                ));
            }
            let gender = match self
                .class_short_names
                .get(class)
                .and_then(|s| s.chars().next())
            {
                None => 0,
                Some('+') => 0,
                Some('-') => 1,
                Some('$') => 3,
                Some('&') => 4,
                Some(_) => 2,
            };
            return Ok(Value::Int(gender));
        }
        if name == "getShort" {
            if args.len() != 2 {
                return Err(ExecError::Runtime(
                    "getShort(): zwei Zahlen (Kasus, Artikel) erwartet".into(),
                ));
            }
            let casus = as_int(args[0].clone())?;
            let artikel = as_int(args[1].clone())?;
            if !(0..=3).contains(&casus) || !(0..=2).contains(&artikel) {
                return Err(ExecError::Runtime(
                    "getShort(): Kasus muss 0..3 und Artikel 0..2 sein".into(),
                ));
            }
            return Ok(Value::String(self.format_short_name(class, casus, artikel)));
        }
        if name == "pnoun" {
            if args.len() != 2 {
                return Err(ExecError::Runtime(
                    "pnoun(): Kasus und Großschreibung erwartet".into(),
                ));
            }
            let casus = as_int(args[0].clone())?;
            let upper = as_int(args[1].clone())? != 0;
            if !(0..=3).contains(&casus) {
                return Err(ExecError::Runtime("pnoun(): Kasus muss 0..3 sein".into()));
            }
            let gender = self.object_gender(class);
            let row = match gender {
                0 => ["er", "ihn", "seine", "ihm"],
                1 => ["sie", "sie", "ihre", "ihr"],
                2 => ["es", "es", "seine", "ihm"],
                _ => ["sie", "sie", "ihre", "ihnen"],
            };
            let mut pronoun = row[casus as usize].to_string();
            if upper {
                if let Some(c) = pronoun.get_mut(0..1) {
                    c.make_ascii_uppercase();
                }
            }
            return Ok(Value::String(pronoun));
        }
        if name == "pluralInside" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "pluralInside(): keine Argumente erwartet".into(),
                ));
            }
            let plural = self.class_locations.iter().any(|(child, parent)| {
                parent.as_deref() == Some(class) && self.object_gender(child) == 4
            });
            return Ok(Value::Int(plural as i32));
        }
        if name == "name" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "name(): keine Argumente erwartet".into(),
                ));
            }
            return Ok(Value::Int(
                *self.object_name_indices.get(class).unwrap_or(&0),
            ));
        }
        if name == "used" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "used(): keine Argumente erwartet".into(),
                ));
            }
            return Ok(Value::Int(self.used_objects.contains(class) as i32));
        }
        if name == "location" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "location(): keine Argumente erwartet".into(),
                ));
            }
            let loc = self.class_locations.get(class).and_then(|v| v.as_ref());
            let id = loc.and_then(|n| {
                self.classes
                    .as_ref()?
                    .classes_in_declaration_order()
                    .iter()
                    .find(|c| &c.name == n)
                    .and_then(|c| u64::try_from(c.declaration_order + 1).ok())
            });
            return Ok(Value::Object(id));
        }
        if name == "room" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "room(): keine Argumente erwartet".into(),
                ));
            }
            let room = self.room_of(class);
            let id = room.as_ref().and_then(|n| {
                self.classes
                    .as_ref()?
                    .classes_in_declaration_order()
                    .iter()
                    .find(|c| &c.name == n)
                    .and_then(|c| u64::try_from(c.declaration_order + 1).ok())
            });
            return Ok(Value::Object(id));
        }
        if name == "moveto" {
            if args.len() != 1 {
                return Err(ExecError::Runtime(
                    "moveto(): genau ein Zielobjekt erwartet".into(),
                ));
            }
            let dest = match args[0].clone() {
                Value::Object(Some(id)) => self
                    .classes
                    .as_ref()
                    .and_then(|r| {
                        r.classes_in_declaration_order()
                            .iter()
                            .find(|c| u64::try_from(c.declaration_order + 1).ok() == Some(id))
                            .map(|c| c.name.clone())
                    })
                    .ok_or_else(|| ExecError::Runtime("moveto(): unbekanntes Zielobjekt".into()))?,
                Value::Object(None) => {
                    self.class_locations.insert(class.to_string(), None);
                    return Ok(Value::Void);
                }
                _ => return Err(ExecError::Runtime("moveto(): Objekt erwartet".into())),
            };
            if class == dest {
                return Err(ExecError::Runtime(
                    "moveto(): Objekt kann nicht in sich selbst verschoben werden".into(),
                ));
            }
            self.class_locations.insert(class.to_string(), Some(dest));
            return Ok(Value::Void);
        }
        if name == "in" {
            if args.len() != 1 {
                return Err(ExecError::Runtime("in(): genau ein Objekt erwartet".into()));
            }
            let target = match &args[0] {
                Value::Object(Some(id)) => self.classes.as_ref().and_then(|r| {
                    r.classes_in_declaration_order()
                        .iter()
                        .find(|c| u64::try_from(c.declaration_order + 1).ok() == Some(*id))
                        .map(|c| c.name.clone())
                }),
                _ => None,
            };
            return Ok(Value::Int(
                (self.class_locations.get(class).and_then(|v| v.as_ref()) == target.as_ref()
                    && target.is_some()) as i32,
            ));
        }
        let method = self
            .classes
            .as_ref()
            .ok_or(ExecError::Unsupported("Klassenmodell"))?
            .method(class, name)
            .map_err(|e| ExecError::Runtime(e.to_string()))?
            .cloned()
            .ok_or_else(|| ExecError::Runtime(format!("unbekannte Methode {class}.{name}")))?;
        let owner = self
            .method_owner(class, name)
            .unwrap_or_else(|| class.to_string());
        self.call_method_node(class, &owner, method, args)
    }
    fn call_method_node(
        &mut self,
        class: &str,
        owner: &str,
        method: Node,
        args: Vec<Value>,
    ) -> Result<Value, ExecError> {
        let (name, params, body) = if let Node::Function {
            name, params, body, ..
        } = method
        {
            (name, params, *body)
        } else {
            return Err(ExecError::Runtime("ungültiger Methodeneintrag".into()));
        };
        if params.len() != args.len() {
            return Err(ExecError::Runtime(format!(
                "{class}.{name}: {} Argumente erwartet, {} erhalten",
                params.len(),
                args.len()
            )));
        }
        let previous = self.current_class.replace(class.to_string());
        let previous_owner = self.current_method_owner.replace(owner.to_string());
        self.env.enter_scope();
        let result = (|| {
            for ((ty, p), v) in params.iter().zip(args) {
                let rt = RuntimeType::from_floyd_name(ty)
                    .ok_or(ExecError::Unsupported("Methodenparametertyp"))?;
                self.env
                    .declare(p, rt)
                    .map_err(|e| ExecError::Runtime(e.to_string()))?;
                self.env
                    .assign(p, v)
                    .map_err(|e| ExecError::Runtime(e.to_string()))?;
            }
            match self.statement(&body) {
                Ok(()) => Ok(Value::Void),
                Err(ExecError::Return(v)) => Ok(v),
                Err(e) => Err(e),
            }
        })();
        self.env
            .leave_scope()
            .map_err(|e| ExecError::Runtime(e.to_string()))?;
        self.current_class = previous;
        self.current_method_owner = previous_owner;
        result
    }
    fn call_function(&mut self, name: &str, args: Vec<Value>) -> Result<Value, ExecError> {
        // Serialized terminal/UI helpers. In non-interactive audit mode they degrade
        // safely; image requests are kept as ordered output events for the
        // selected frontend.
        if name == "firstWord" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "firstWord(): keine Argumente erwartet".into(),
                ));
            }
            self.input_word_index = 0;
            return Ok(Value::Void);
        }
        if name == "getWord" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "getWord(): keine Argumente erwartet".into(),
                ));
            }
            if let Some(word) = self.input_words.get(self.input_word_index).cloned() {
                self.input_word_index += 1;
                return Ok(Value::String(word));
            }
            self.input_word_index = 0;
            return Ok(Value::String(String::new()));
        }
        if name == "moves" || name == "scores" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(format!(
                    "{name}(): keine Argumente erwartet"
                )));
            }
            return Ok(Value::Int(if name == "moves" {
                self.moves
            } else {
                self.scores
            }));
        }
        if name == "addScores" {
            if args.len() != 1 {
                return Err(ExecError::Runtime(
                    "addScores(): genau ein Ganzzahlargument erwartet".into(),
                ));
            }
            let points = as_int(args[0].clone())?;
            self.scores = self.scores.saturating_add(points);
            return Ok(Value::Void);
        }
        if name == "objectsInside" {
            if args.len() != 1 {
                return Err(ExecError::Runtime(
                    "objectsInside(): genau ein Objekt-Argument erwartet".into(),
                ));
            }
            let container = self.object_class(args[0].clone())?;
            let player = self.player.clone();
            let count = self
                .class_locations
                .iter()
                .filter(|(child, parent)| {
                    parent.as_deref() == Some(container.as_str())
                        && !self
                            .class_attributes
                            .get(*child)
                            .map(|attributes| attributes.contains("hidden"))
                            .unwrap_or(false)
                        && player.as_deref() != Some(child.as_str())
                })
                .count();
            return Ok(Value::Int(i32::try_from(count).unwrap_or(i32::MAX)));
        }
        if name == "random" {
            if args.len() != 1 {
                return Err(ExecError::Runtime(
                    "random(): genau ein Ganzzahlargument erwartet".into(),
                ));
            }
            let range = as_int(args[0].clone())?;
            if range == 0 {
                return Ok(Value::Int(0));
            }
            // Small deterministic xorshift generator. The serialized contract only
            // requires a bounded pseudo-random result;
            // this preserves its public contract (0 <= result < range) without adding
            // an external crate dependency. A later seed API can make games reproducible.
            let mut x = self.random_state;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.random_state = x;
            let value = if range > 0 {
                (x % range as u64) as i32
            } else {
                -((x % (-(range as i64) as u64)) as i32)
            };
            return Ok(Value::Int(value));
        }
        if name == "getKey" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "getKey(): keine Argumente erwartet".into(),
                ));
            }
            return Ok(Value::String("n".into()));
        }
        if name == "menu" {
            if args.len() != 2 {
                return Err(ExecError::Runtime("menu(): zwei Argumente erwartet".into()));
            }
            return Ok(Value::Int(0));
        }
        if name == "showImage" {
            if args.len() != 1 {
                return Err(ExecError::Runtime(
                    "showImage(): genau einen Bildpfad oder eine Bildnummer erwartet".into(),
                ));
            }
            match &args[0] {
                Value::String(path) if !path.trim().is_empty() => {
                    self.push_image(path.clone());
                }
                Value::String(_) => {
                    return Err(ExecError::Runtime(
                        "showImage(): der Bildpfad darf nicht leer sein".into(),
                    ));
                }
                Value::Int(index) => {
                    self.output.push(OutputChunk::ImageData {
                        sidecar: self.image_sidecar.clone(),
                        index: *index,
                    });
                }
                _ => {
                    return Err(ExecError::Runtime(
                        "showImage(): String oder Ganzzahl erwartet".into(),
                    ));
                }
            }
            return Ok(Value::Void);
        }
        if name == "box" {
            if args.len() != 1 {
                return Err(ExecError::Runtime(
                    "box(): genau einen String erwartet".into(),
                ));
            }
            if let Value::String(text) = &args[0] {
                self.push_text(text);
            } else {
                return Err(ExecError::Runtime("box(): String erwartet".into()));
            }
            return Ok(Value::Void);
        }
        if name == "setTime" {
            if args.len() != 2 {
                return Err(ExecError::Runtime(
                    "setTime(): Minuten und Rate erwartet".into(),
                ));
            }
            self.clock_minute = as_int(args[0].clone())?;
            self.clock_rate = as_int(args[1].clone())?;
            return Ok(Value::Void);
        }
        if name == "time" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "time(): keine Argumente erwartet".into(),
                ));
            }
            return Ok(Value::Int(self.clock_minute));
        }
        if name == "day" {
            if !args.is_empty() {
                return Err(ExecError::Runtime("day(): keine Argumente erwartet".into()));
            }
            return Ok(Value::Int(self.clock_day));
        }
        if name == "strlen" {
            if args.len() != 1 {
                return Err(ExecError::Runtime(
                    "strlen(): genau einen String erwartet".into(),
                ));
            }
            let value = match &args[0] {
                Value::String(s) => s,
                _ => {
                    return Err(ExecError::Runtime(
                        "Argument von strlen muss vom Typ string sein".into(),
                    ))
                }
            };
            return Ok(Value::Int(
                i32::try_from(value.chars().count()).unwrap_or(i32::MAX),
            ));
        }
        if name == "strstr" || name == "strrstr" {
            if args.len() != 2 {
                return Err(ExecError::Runtime(format!(
                    "{name}(): zwei Strings erwartet"
                )));
            }
            let needle = match &args[0] {
                Value::String(s) => s,
                _ => {
                    return Err(ExecError::Runtime(format!(
                        "Erstes Argument von {name} muss string sein"
                    )))
                }
            };
            let haystack = match &args[1] {
                Value::String(s) => s,
                _ => {
                    return Err(ExecError::Runtime(format!(
                        "Zweites Argument von {name} muss string sein"
                    )))
                }
            };
            let byte_index = if name == "strstr" {
                haystack.find(needle)
            } else {
                haystack.rfind(needle)
            };
            let index = byte_index
                .map(|i| haystack[..i].chars().count() as i32)
                .unwrap_or(-1);
            return Ok(Value::Int(index));
        }
        if name == "split" {
            if args.len() != 2 {
                return Err(ExecError::Runtime("split(): zwei Strings erwartet".into()));
            }
            let source = match &args[0] {
                Value::String(s) => s,
                _ => {
                    return Err(ExecError::Runtime(
                        "Erstes Argument von split muss string sein".into(),
                    ))
                }
            };
            let delimiter = match &args[1] {
                Value::String(s) => s,
                _ => {
                    return Err(ExecError::Runtime(
                        "Zweites Argument von split muss string sein".into(),
                    ))
                }
            };
            if delimiter.is_empty() {
                return Ok(Value::StringArray(
                    source.chars().map(|c| c.to_string()).collect(),
                ));
            }
            let mut parts: Vec<String> = source.split(delimiter).map(str::to_string).collect();
            while parts.last().map(String::is_empty).unwrap_or(false) {
                parts.pop();
            }
            return Ok(Value::StringArray(parts));
        }
        if name == "sizeof" {
            if args.len() != 1 {
                return Err(ExecError::Runtime(
                    "sizeof(): genau ein Array erwartet".into(),
                ));
            }
            let length = match &args[0] {
                Value::IntArray(v) => v.len(),
                Value::StringArray(v) => v.len(),
                Value::ObjectArray(v) => v.len(),
                _ => {
                    return Err(ExecError::Runtime(
                        "Argument von sizeof muss ein Array sein".into(),
                    ))
                }
            };
            return Ok(Value::Int(i32::try_from(length).unwrap_or(i32::MAX) - 1));
        }
        if name == "serial" {
            if !args.is_empty() {
                return Err(ExecError::Runtime(
                    "serial(): keine Argumente erwartet".into(),
                ));
            }
            return Ok(Value::String("000000".into()));
        }
        let (params, body) = self
            .functions
            .iter()
            .find(|f| f.0 == name)
            .map(|f| (f.1.clone(), f.2.clone()))
            .ok_or_else(|| ExecError::Runtime(format!("unbekannte Funktion '{name}'")))?;
        if params.len() != args.len() {
            return Err(ExecError::Runtime(format!(
                "{name}: {} Argumente erwartet, {} erhalten",
                params.len(),
                args.len()
            )));
        }
        self.env.enter_scope();
        let result = (|| {
            for ((ty, p), v) in params.iter().zip(args) {
                let rt = RuntimeType::from_floyd_name(ty)
                    .ok_or(ExecError::Unsupported("Parametertyp"))?;
                self.env
                    .declare(p, rt)
                    .map_err(|e| ExecError::Runtime(e.to_string()))?;
                self.env
                    .assign(p, v)
                    .map_err(|e| ExecError::Runtime(e.to_string()))?;
            }
            match self.statement(&body) {
                Ok(()) => Ok(Value::Void),
                Err(ExecError::Return(v)) => Ok(v),
                Err(e) => Err(e),
            }
        })();
        self.env
            .leave_scope()
            .map_err(|e| ExecError::Runtime(e.to_string()))?;
        result
    }
}
fn is_substitution_article(article: &str) -> bool {
    matches!(
        article
            .trim_start_matches(|c| c == '~' || c == '!')
            .to_lowercase()
            .as_str(),
        "der"
            | "die"
            | "das"
            | "den"
            | "dem"
            | "des"
            | "ein"
            | "eine"
            | "einen"
            | "einem"
            | "einer"
            | "eines"
    )
}
fn capitalize_first(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
fn make_array(ty: RuntimeType, n: usize) -> Result<Value, ExecError> {
    Ok(match ty {
        RuntimeType::Int => Value::IntArray(vec![0; n]),
        RuntimeType::String => Value::StringArray(vec![String::new(); n]),
        RuntimeType::Object => Value::ObjectArray(vec![None; n]),
        _ => return Err(ExecError::Unsupported("Arraytyp")),
    })
}
fn compound_int(a: i32, b: i32, op: Kind) -> Result<i32, ExecError> {
    match op {
        Kind::PlusAssign => a.checked_add(b),
        Kind::MinusAssign => a.checked_sub(b),
        Kind::StarAssign => a.checked_mul(b),
        Kind::SlashAssign => a.checked_div(b),
        Kind::PercentAssign => a.checked_rem(b),
        _ => Some(b),
    }
    .ok_or_else(|| ExecError::Runtime("arithmetischer Überlauf oder Division durch null".into()))
}
fn as_int(v: Value) -> Result<i32, ExecError> {
    match v {
        Value::Int(n) => Ok(n),
        other => Err(ExecError::Runtime(format!(
            "Ganzzahl erwartet, erhalten: {other:?}"
        ))),
    }
}
fn strip_german_article(value: &str) -> &str {
    for article in [
        "der ", "die ", "das ", "den ", "dem ", "ein ", "eine ", "einen ", "einem ", "einer ",
    ] {
        if let Some(rest) = value.strip_prefix(article) {
            return rest;
        }
    }
    value
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Int(n) => *n != 0,
        Value::String(s) => !s.is_empty(),
        Value::Object(o) => o.is_some(),
        _ => false,
    }
}
fn display(v: &Value) -> String {
    match v {
        Value::Int(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Object(None) => "NULL".into(),
        Value::Object(Some(id)) => format!("<object:{id}>"),
        Value::Void => String::new(),
        _ => format!("{v:?}"),
    }
}

/// Normalize Floyd string contents before interpolation and output.
///
/// Physical line breaks in a multiline Floyd string are source formatting;
/// explicit adventure-output line breaks use '^'. Join continued source lines
/// and discard their indentation, matching Floyd's displayed descriptions.
/// Floyd 3.2 uses paired backslashes inside a string as the representation of
/// a literal double-quoted passage, so `\hilfe\` is displayed as `"hilfe"`.
/// An unpaired backslash remains unchanged.
pub(crate) fn normalize_string_literal(input: &str) -> String {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len());
    let mut chars = normalized.chars().peekable();
    let mut in_quoted_passage = false;
    while let Some(ch) = chars.next() {
        if ch == '\n' {
            out.push(' ');
            while matches!(chars.peek(), Some(' ' | '\t')) {
                chars.next();
            }
        } else if ch == '\\' {
            if in_quoted_passage {
                out.push('"');
                in_quoted_passage = false;
            } else if chars.clone().any(|next| next == '\\') {
                out.push('"');
                in_quoted_passage = true;
            } else {
                out.push(ch);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Tokenize an input line according to Floyd's input-word rules for getWord().
///
/// Spaces and the punctuation delimiters `?` and `!` separate words. Commas
/// remain visible to the serialized word iterator, while quoted passages are
/// returned as one token including their quotation marks.
fn quoted_input_text(input: &str) -> Option<String> {
    let start = input.find('"')?;
    let rest = &input[start + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn input_words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut quoted_content = String::new();

    let flush = |words: &mut Vec<String>, current: &mut String| {
        if !current.is_empty() {
            words.push(std::mem::take(current));
        }
    };

    for character in input.chars() {
        if quoted {
            if character == '"' {
                words.push(format!("\"{quoted_content}\""));
                quoted_content.clear();
                quoted = false;
            } else {
                quoted_content.push(character);
            }
            continue;
        }
        match character {
            '"' => {
                flush(&mut words, &mut current);
                quoted = true;
            }
            ',' => {
                flush(&mut words, &mut current);
                words.push(",".into());
            }
            '?' | '!' => flush(&mut words, &mut current),
            character if character.is_whitespace() => flush(&mut words, &mut current),
            character => current.push(character),
        }
    }
    if quoted {
        words.push(format!("\"{quoted_content}"));
    }
    flush(&mut words, &mut current);
    words
}

fn binary(a: Value, op: Kind, b: Value) -> Result<Value, ExecError> {
    if op == Kind::Plus {
        if matches!(&a, Value::String(_)) || matches!(&b, Value::String(_)) {
            return Ok(Value::String(format!("{}{}", display(&a), display(&b))));
        }
    }
    if matches!(op, Kind::Eq | Kind::Ne) {
        let eq = a == b;
        return Ok(Value::Int((if op == Kind::Eq { eq } else { !eq }) as i32));
    }
    let x = as_int(a)?;
    let y = as_int(b)?;
    let n = match op {
        Kind::Plus => x.checked_add(y),
        Kind::Minus => x.checked_sub(y),
        Kind::Star => x.checked_mul(y),
        Kind::Slash => x.checked_div(y),
        Kind::Percent => x.checked_rem(y),
        Kind::Lt => return Ok(Value::Int((x < y) as i32)),
        Kind::Le => return Ok(Value::Int((x <= y) as i32)),
        Kind::Gt => return Ok(Value::Int((x > y) as i32)),
        Kind::Ge => return Ok(Value::Int((x >= y) as i32)),
        Kind::BitAnd => Some(x & y),
        Kind::BitOr => Some(x | y),
        Kind::BitXor => Some(x ^ y),
        Kind::Shl => x.checked_shl(y as u32),
        Kind::Shr => x.checked_shr(y as u32),
        _ => return Err(ExecError::Unsupported("binärer Operator")),
    };
    n.map(Value::Int).ok_or_else(|| {
        ExecError::Runtime("arithmetischer Überlauf oder Division durch null".into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer::lex, parser::parse};
    fn execute(src: &str) -> Result<String, ExecError> {
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        Interpreter::new().run(&program)
    }
    fn expand_scripted_input(script: &str) -> String {
        let mut expanded = String::new();
        for line in script.lines() {
            let trimmed = line.trim();
            if let Some(repetition) = trimmed.strip_prefix("@repeat ") {
                let (command, count) = repetition
                    .rsplit_once(' ')
                    .expect("@repeat requires a command and a count");
                let count = count
                    .parse::<usize>()
                    .expect("@repeat count must be a non-negative integer");
                for _ in 0..count {
                    expanded.push_str(command);
                    expanded.push('\n');
                }
            } else {
                expanded.push_str(line);
                expanded.push('\n');
            }
        }
        expanded
    }
    #[test]
    fn serialized_game_clock_settime_time_and_day_are_available() {
        let src = r#"void main(){setTime(420,1);write(time(),"/",day());}"#;
        assert_eq!(execute(src).unwrap(), "420/0");
    }
    #[test]
    fn object_can_register_and_unregister_a_daemon() {
        let src = r#"class watcher { void init(){startDaemon();} void daemon(){} } void main(){write("ok");}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut game = Interpreter::new();
        game.initialize_program(&program).unwrap();
        assert_eq!(game.registered_daemons, vec!["watcher".to_string()]);
        game.call_method("watcher", "stopDaemon", Vec::new())
            .unwrap();
        assert!(game.registered_daemons.is_empty());
    }
    #[test]
    fn registered_daemon_runs_after_a_valid_interactive_action() {
        let src = r#"verb("warte",91,1); class player { int onAction(int a){return(1);} } class watcher { void init(){startDaemon();} void daemon(){write("Daemon!");} } void main(){setPlayer(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"warte\n:q\n".to_vec());
        let mut output = Vec::new();
        let read = Interpreter::new().run_interactive(&program, &mut input, &mut output, false);
        assert!(read.is_ok());
        assert!(String::from_utf8(output).unwrap().contains("Daemon!"));
    }
    #[test]
    fn before_action_receives_the_action_number() {
        let src = r#"
            verb("warte", 91, 1);
            class player {
                int onAction(int a) { return(1); }
            }
            class watcher {
                void beforeAction(int a) {
                    write(a);
                }
            }
            void main() { setPlayer(player); }
        "#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"warte\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert!(String::from_utf8(output).unwrap().contains("91"));
    }
    #[test]
    fn name_returns_the_matched_short_name_index() {
        let src = r#"
            verb("untersuche #noun", 92, 0);
            class player {
                int onAction(int a) { return(0); }
            }
            class item {
                setShort("-Tüte,-Erdnuesse");
                int onAction(int a) {
                    if (a == 92) {
                        write(name());
                        return(1);
                    }
                    return(0);
                }
            }
            void main() {
                setPlayer(player);
                item.moveto(player);
            }
        "#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"untersuche erdnuesse\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert!(String::from_utf8(output).unwrap().contains("1"));
    }
    #[test]
    fn scope_is_a_regular_floyd_method_with_object_parameter() {
        let src = r#"
            class hero {
                int scope(object x) { return(x == this); }
            }
            class item {}
            void main() { write(hero.scope(hero), hero.scope(item)); }
        "#;
        assert_eq!(execute(src).unwrap(), "10");
    }
    #[test]
    fn get_word_and_first_word_follow_the_current_input_line() {
        let src = r#"
            verb("sprich #topic", 93, 0);
            class player {
                int onAction(int a) {
                    write(getWord(), "|", getWord());
                    firstWord();
                    write("|", getWord());
                    return(1);
                }
            }
            void main() { setPlayer(player); }
        "#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"sprich hallo welt\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert!(String::from_utf8(output)
            .unwrap()
            .contains("sprich|hallo|sprich"));
    }
    #[test]
    fn scores_and_moves_follow_serialized_turn_order() {
        let src = r#"
            verb("warte", 94, 0);
            class player {
                int onAction(int a) {
                    write(moves(), scores());
                    addScores(1);
                    return(1);
                }
            }
            void main() { setPlayer(player); }
        "#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"warte\nwarte\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("00"), "{output}");
        assert!(output.contains("11"), "{output}");
    }
    #[test]
    fn used_marks_objects_resolved_by_an_input_command() {
        let src = r#"
            verb("untersuche #noun", 95, 0);
            class player {
                int onAction(int a) { return(0); }
            }
            class item {
                int onAction(int a) {
                    write(used());
                    return(1);
                }
            }
            void main() {
                setPlayer(player);
                item.moveto(player);
            }
        "#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"untersuche item\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert!(String::from_utf8(output).unwrap().contains("1"));
    }
    #[test]
    fn set_noun_and_pronouns_resolve_the_remembered_object() {
        let src = r#"
            verb("untersuche #noun", 96, 0);
            class player {
                int onAction(int a) { return(0); }
            }
            class item {
                setShort("+Gegenstand");
                int onAction(int a) {
                    write("Item.^");
                    return(1);
                }
            }
            void main() {
                setPlayer(player);
                item.moveto(player);
                setNoun(item);
            }
        "#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"untersuche ihn\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert!(String::from_utf8(output).unwrap().contains("Item."));
    }
    #[test]
    fn nebelmond_original_scripted_smoke_transcript() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut preprocessor = crate::preprocessor::Preprocessor::new();
        preprocessor.add_include_dir(root.join("stdlib/current"));
        let expanded = preprocessor
            .process_file(root.join("examples/original/nebelmond.floyd"))
            .expect("nebelmond must preprocess");
        let tokens = crate::lexer::lex(&expanded.source).expect("nebelmond must lex");
        let program = crate::parser::parse(&tokens).expect("nebelmond must parse");
        let input = expand_scripted_input(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interactive/nebelmond.smoke.in"
        )));
        let mut input = std::io::Cursor::new(input.into_bytes());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .expect("nebelmond smoke transcript must run");
        let output = String::from_utf8(output).expect("interpreter output must be UTF-8");
        for expected in include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interactive/nebelmond.smoke.expect"
        ))
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        {
            assert!(
                output.contains(expected),
                "nebelmond output is missing {expected:?}\noutput:\n{output}"
            );
        }
    }
    #[test]
    fn nebelmond_original_scripted_full_transcript() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut preprocessor = crate::preprocessor::Preprocessor::new();
        preprocessor.add_include_dir(root.join("stdlib/current"));
        let expanded = preprocessor
            .process_file(root.join("examples/original/nebelmond.floyd"))
            .expect("nebelmond must preprocess");
        let tokens = crate::lexer::lex(&expanded.source).expect("nebelmond must lex");
        let program = crate::parser::parse(&tokens).expect("nebelmond must parse");
        let input = expand_scripted_input(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interactive/nebelmond.full.in"
        )));
        let mut input = std::io::Cursor::new(input.into_bytes());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .expect("nebelmond full transcript must run");
        let output = String::from_utf8(output).expect("interpreter output must be UTF-8");
        for expected in include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interactive/nebelmond.full.expect"
        ))
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        {
            assert!(
                output.contains(expected),
                "nebelmond full output is missing {expected:?}\noutput:\n{output}"
            );
        }
    }
    #[test]
    fn jashpur_original_scripted_full_transcript() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut preprocessor = crate::preprocessor::Preprocessor::new();
        preprocessor.add_include_dir(root.join("stdlib/current"));
        let expanded = preprocessor
            .process_file(root.join("examples/original/jashpur.floyd"))
            .expect("jashpur must preprocess");
        let tokens = crate::lexer::lex(&expanded.source).expect("jashpur must lex");
        let program = crate::parser::parse(&tokens).expect("jashpur must parse");
        let input = expand_scripted_input(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interactive/jashpur.full.in"
        )));
        let mut input = std::io::Cursor::new(input.into_bytes());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .expect("jashpur full transcript must run");
        let output = String::from_utf8(output).expect("interpreter output must be UTF-8");
        for expected in include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interactive/jashpur.full.expect"
        ))
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        {
            assert!(
                output.contains(expected),
                "jashpur full output is missing {expected:?}\noutput:\n{output}"
            );
        }
    }
    #[test]
    fn download_original_scripted_full_transcript() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut preprocessor = crate::preprocessor::Preprocessor::new();
        preprocessor.add_include_dir(root.join("stdlib/current"));
        let expanded = preprocessor
            .process_file(root.join("examples/original/download.floyd"))
            .expect("download must preprocess");
        let tokens = crate::lexer::lex(&expanded.source).expect("download must lex");
        let program = crate::parser::parse(&tokens).expect("download must parse");
        let input = expand_scripted_input(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interactive/download.full.in"
        )));
        let mut input = std::io::Cursor::new(input.into_bytes());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .expect("download full transcript must run");
        let output = String::from_utf8(output).expect("interpreter output must be UTF-8");
        for expected in include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interactive/download.full.expect"
        ))
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        {
            assert!(
                output.contains(expected),
                "download full output is missing {expected:?}\noutput:\n{output}"
            );
        }
    }
    #[test]
    fn cloak_original_scripted_full_transcript() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut preprocessor = crate::preprocessor::Preprocessor::new();
        preprocessor.add_include_dir(root.join("stdlib/current"));
        let expanded = preprocessor
            .process_file(root.join("examples/original/cloak.floyd"))
            .expect("cloak must preprocess");
        let tokens = crate::lexer::lex(&expanded.source).expect("cloak must lex");
        let program = crate::parser::parse(&tokens).expect("cloak must parse");
        let input = expand_scripted_input(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interactive/cloak.full.in"
        )));
        let mut input = std::io::Cursor::new(input.into_bytes());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .expect("cloak full transcript must run");
        let output = String::from_utf8(output).expect("interpreter output must be UTF-8");
        for expected in include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interactive/cloak.full.expect"
        ))
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        {
            assert!(
                output.contains(expected),
                "cloak full output is missing {expected:?}\noutput:\n{output}"
            );
        }
    }
    #[test]
    fn zwenkauer_forst_optional_scripted_full_transcript() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut preprocessor = crate::preprocessor::Preprocessor::new();
        preprocessor.add_include_dir(root.join("stdlib/current"));
        let expanded = preprocessor
            .process_file(root.join("examples/zwenkauer_forst.floyd"))
            .expect("Zwenkauer Forst must preprocess");
        let tokens = crate::lexer::lex(&expanded.source).expect("Zwenkauer Forst must lex");
        let program = crate::parser::parse(&tokens).expect("Zwenkauer Forst must parse");

        let input_path = root.join("tests/interactive/zwenkauer_forst.full.in");
        let expect_path = root.join("tests/interactive/zwenkauer_forst.full.expect");
        let input = std::fs::read_to_string(&input_path);
        let expected = std::fs::read_to_string(&expect_path);
        match (input, expected) {
            (Err(_), Err(_)) => return,
            (Ok(_), Err(error)) => panic!(
                "{} exists but {} could not be read: {error}",
                input_path.display(),
                expect_path.display()
            ),
            (Err(error), Ok(_)) => panic!(
                "{} exists but {} could not be read: {error}",
                expect_path.display(),
                input_path.display()
            ),
            (Ok(input), Ok(expected)) => {
                let input = expand_scripted_input(&input);
                let mut input = std::io::Cursor::new(input.into_bytes());
                let mut output = Vec::new();
                Interpreter::new()
                    .run_interactive(&program, &mut input, &mut output, false)
                    .expect("Zwenkauer Forst full transcript must run");
                let output = String::from_utf8(output).expect("interpreter output must be UTF-8");
                for expected in expected
                    .lines()
                    .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
                {
                    assert!(
                        output.contains(expected),
                        "Zwenkauer Forst output is missing {expected:?}\noutput:\n{output}"
                    );
                }
            }
        }
    }
    #[test]
    fn timer_fires_timeout_after_the_requested_number_of_valid_turns() {
        let src = r#"verb("warte",91,1); class player { int onAction(int a){return(1);} } class bomb { int fired=0; void init(){startTimer(2);} void timeout(){fired=1;} } void main(){setPlayer(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut game = Interpreter::new();
        game.initialize_program(&program).unwrap();
        assert_eq!(game.registered_timers, vec![("bomb".to_string(), 2)]);
        game.run_daemons_and_timers().unwrap();
        assert_eq!(game.registered_timers[0].1, 1);
        game.run_daemons_and_timers().unwrap();
        assert!(game.registered_timers.is_empty());
        assert_eq!(
            game.class_fields.get("bomb").and_then(|f| f.get("fired")),
            Some(&Value::Int(1))
        );
    }
    #[test]
    fn serialized_random_returns_values_in_requested_range() {
        let src = r#"void main(){int a;int b;int c;a=random(5);b=random(1);c=random(0);write((a>=0)&&(a<5),b,c);}"#;
        assert_eq!(execute(src).unwrap(), "100");
    }
    #[test]
    fn serialized_menu_key_box_and_image_helpers_are_safe_in_audit_mode() {
        let src =
            r#"void main(){box("Hinweis^");showImage(1);getKey();write(menu(1,"Menü^A^B"));}"#;
        assert_eq!(execute(src).unwrap(), "Hinweis\n0");
    }
    #[test]
    fn show_image_path_is_kept_between_text_output_events() {
        let src = r#"void main(){write("vor");showImage("bild.png");write("nach");}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut game = Interpreter::new();
        game.initialize_program(&program).unwrap();
        assert!(matches!(
            &game.output[..],
            [
                OutputChunk::Text(before),
                OutputChunk::Image(path),
                OutputChunk::Text(after)
            ] if before == "vor" && path == &PathBuf::from("bild.png") && after == "nach"
        ));
    }
    #[test]
    fn serialized_list_initializers_create_typed_arrays() {
        let src = r#"void main(){int n[3]=(5,3,6);string s[2]=("eins","zwei");write(n[1],s[0]);}"#;
        assert_eq!(execute(src).unwrap(), "3eins");
    }
    #[test]
    fn serialized_player_global_can_be_assigned_and_used_as_receiver() {
        let src = r#"class person { int age=3; int getAge(){return(age);} } void main(){player=person;write(player.getAge());}"#;
        assert_eq!(execute(src).unwrap(), "3");
    }
    #[test]
    fn serialized_title_and_status_line_format_are_available() {
        let src = r#"void main(){title="Abenteuer";StatusLineFormat(3);write(title);}"#;
        assert_eq!(execute(src).unwrap(), "Abenteuer");
    }
    #[test]
    fn verb_accepts_serialized_two_argument_form() {
        let src = r#"verb("schau",12);void main(){write("ok");}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut game = Interpreter::new();
        game.initialize_program(&program).unwrap();
        assert_eq!(game.verbs.len(), 1);
        assert_eq!(game.verbs[0].action, 12);
        assert!(!game.verbs[0].meta);
    }
    #[test]
    fn postfix_increment_and_decrement_support_object_fields_and_locals() {
        let src = r#"class auto { int counter=1; } void main(){int i=1;auto.counter++;auto.counter--;i++;i--;write(auto.counter, i);}"#;
        assert_eq!(execute(src).unwrap(), "11");
    }
    #[test]
    fn string_plus_integer_converts_integer_to_text() {
        assert_eq!(
            execute("void main(){write(\"blau\"+1);} ").unwrap(),
            "blau1"
        );
    }
    #[test]
    fn serial_returns_default_six_digit_game_serial() {
        assert_eq!(execute("void main(){write(serial());}").unwrap(), "000000");
    }
    #[test]
    fn serialized_string_functions_use_original_argument_order_and_zero_based_positions() {
        let src = r#"void main(){string s="vier"; string sa[]; write(strlen(s),"/",strstr("ie",s),"/",strrstr("na","Ananas")); sa=split("Das sind vier Wörter"," "); write("/",sizeof(sa),"/",sa[2]);}"#;
        assert_eq!(execute(src).unwrap(), "4/1/3/3/vier");
    }
    #[test]
    fn q_command_precedes_a_broad_noun_verb_pattern() {
        let src = r##"verb("#noun",44,0); class player { int onAction(int a){write("Verbaktion.");return(1);} } void main(){setPlayer(player);}"##;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"q\ne\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("W = weiterspielen, N = neues Spiel, E = Ende"));
        assert!(!text.contains("Verbaktion."));
    }

    #[test]
    fn question_mark_short_name_is_not_part_of_player_alias() {
        let src = r#"verb("u #noun",42,0); class player { int onAction(int a){return(0);} } class safe { setShort("+Safe?"); int onAction(int a){if(a==42){write("Safe erkannt.");return(1);}return(0);} } void main(){setPlayer(player);safe.moveto(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"u safe\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert!(String::from_utf8(output).unwrap().contains("Safe erkannt."));
    }

    #[test]
    fn question_mark_short_name_prevents_accusative_declension() {
        let src = "class safe{setShort(\"+Safe?\");} void main(){write(safe.getShort(1,1));}";
        assert_eq!(execute(src).unwrap(), "den Safe");
    }

    #[test]
    fn dynamic_array_declaration_parses() {
        let tokens = lex("void main(){string parts[];}").unwrap();
        assert!(parse(&tokens).is_ok());
    }
    #[test]
    fn room_function_returns_the_players_top_level_room() {
        let src="class room {} class hall {} class box {} class player {} void main(){room.moveto(hall);box.moveto(room);player.moveto(box);setPlayer(player);write(room()==hall);}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn set_player_accepts_world_object_named_player() {
        let src="class room {} class hall {} class player {} void main(){room.moveto(hall);player.moveto(room);setPlayer(player);write(room()==hall);}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn substr_uses_zero_based_position_and_length() {
        let src = "void main(){write(substr(\"abcdef\",2,3),substr(\"äöüx\",1,2));}";
        assert_eq!(execute(src).unwrap(), "cdeöü");
    }
    #[test]
    fn room_method_returns_top_level_room_for_any_object() {
        let src="class room {} class box {} class key {} void main(){box.moveto(room);key.moveto(box);write(key.room()==room);}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn room_method_returns_null_for_detached_object() {
        let src = "class key {} void main(){write(key.room()==NULL);}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn interactive_metaverb_dispatches_to_player_on_action() {
        let src = r#"verb("hilfe|help",815,1); class spieler { int onAction(int action){if(action==815){write("Hilfe!^");return(1);}return(0);} } void main(){setPlayer(spieler);write("Start^");}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"help\n:quit\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert_eq!(String::from_utf8(output).unwrap(), "Start\n> Hilfe!\n> ");
    }
    #[test]
    fn directional_verb_calls_current_room_goto() {
        let src = r#"verb("w",6,0); class room { object destination; void goto(int direction, object traveller){if(direction==6){traveller.moveto(destination);write("Weiter!^");}} } class clearing {} class player {} void main(){room.destination=clearing;player.moveto(room);setPlayer(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"w\n:quit\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert_eq!(String::from_utf8(output).unwrap(), "> Weiter!\n> ");
    }
    #[test]
    fn explicit_object_has_reads_receiver_attributes() {
        let src="class item { with(hidden); } class room { int visible(){return(item.has(hidden));} } void main(){write(room.visible());}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn explicit_object_with_changes_receiver_attributes() {
        let src="class item { with(hidden); } class room { void reveal(){item.with(~hidden);} int visible(){return(item.has(hidden));} } void main(){room.reveal();write(room.visible());}";
        assert_eq!(execute(src).unwrap(), "0");
    }
    #[test]
    fn string_plus_assign_concatenates_text() {
        assert_eq!(execute(r#"void main(){string desc="Du stehst hier."; desc += "\nWeiter geht es."; write(desc);}"#).unwrap(),r#"Du stehst hier.\nWeiter geht es."#);
    }
    #[test]
    fn room_description_can_append_conditional_text() {
        let src="class room { string description(){string desc=\"Du stehst auf dem Parkplatz.\"; if (item.has(hidden)) { desc += \"^Auf dem Asphalt liegt ein eTrex.\"; } return(desc);} } class item { with(hidden); } void main(){write(room.description());}";
        assert_eq!(
            execute(src).unwrap(),
            "Du stehst auf dem Parkplatz.\nAuf dem Asphalt liegt ein eTrex."
        );
    }
    #[test]
    fn runs_main_with_integer_arithmetic_and_write() {
        assert_eq!(
            execute("void main(){ int x=2; x=x+3*4; write(\"Wert: \",x,\"^\"); }").unwrap(),
            "Wert: 14\n"
        );
    }
    #[test]
    fn runs_if_else_and_while() {
        assert_eq!(execute("void main(){ int x=0; while(x<3){x++;} if(x==3){write(\"ok\");}else{write(\"no\");} }").unwrap(),"ok");
    }
    #[test]
    fn calls_user_functions_with_parameters() {
        assert_eq!(
            execute("int verdopple(int x){return(x*2);} void main(){write(verdopple(6));}")
                .unwrap(),
            "12"
        );
    }
    #[test]
    fn initializes_class_fields_and_runs_methods() {
        assert_eq!(execute("class base { int n=2; void init(){n=n+3;} int get(){return(n);} } class clock:base { int hour=7; int read(){return(hour+get());} } void main(){write(clock.read());}").unwrap(),"12");
    }
    #[test]
    fn inherited_method_uses_derived_class_fields() {
        assert_eq!(execute("class base { int n=4; int read(){return(n);} } class child:base { int n=9; } void main(){write(child.read());}").unwrap(),"4");
    }
    #[test]
    fn super_calls_direct_base_method_on_same_world_object() {
        assert_eq!(execute("class base { string description(){return(\"Basis\");} } class child:base { string description(){return(super.description()+\" erweitert\");} } void main(){write(child.description());}").unwrap(),"Basis erweitert");
    }
    #[test]
    fn nested_super_calls_follow_the_declaring_class() {
        let src="class base { string value(){return(\"A\");} } class middle:base { string value(){return(super.value()+\"B\");} } class leaf:middle { string value(){return(super.value()+\"C\");} } void main(){write(leaf.value());}";
        assert_eq!(execute(src).unwrap(), "ABC");
    }
    #[test]
    fn unqualified_items_is_available_inside_world_methods() {
        let src="class room {} class box { int contents(){return(items());} } class coin {} void main(){box.moveto(room);coin.moveto(box);write(box.contents());}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn assigns_to_named_world_object_fields() {
        let src="class room { int count=1; } void main(){room.count=4; room.count+=3; write(room.count);}";
        assert_eq!(execute(src).unwrap(), "7");
    }
    #[test]
    fn this_references_current_world_object() {
        let src="class actor { int count=2; int read(){this.count=9; return(this.count);} } void main(){write(actor.read());}";
        assert_eq!(execute(src).unwrap(), "9");
    }
    #[test]
    fn registers_verb_patterns_in_source_order() {
        let src = "verb(\"nimm #noun\",10,0); verb(\"inventar\",20,1); void main(){}";
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut interpreter = Interpreter::new();
        for item in &program.items {
            if let Node::Expression(e) = item {
                interpreter.expression(e).unwrap();
            }
        }
        assert_eq!(interpreter.verbs.len(), 2);
        assert_eq!(interpreter.verbs[0].pattern, "nimm #noun");
        assert_eq!(interpreter.verbs[0].action, 10);
        assert!(!interpreter.verbs[0].meta);
        assert_eq!(interpreter.verbs[1].declaration_order, 1);
        assert!(interpreter.verbs[1].meta);
    }
    #[test]
    fn class_with_sets_and_inherits_attributes() {
        let src="class base { with(living, hidden); } class child:base { with(!hidden, open); int is_living(){return(has(living));} int is_hidden(){return(has(hidden));} } void main(){write(child.is_living(), child.is_hidden());}";
        assert_eq!(execute(src).unwrap(), "10");
    }
    #[test]
    fn class_with_bitnot_removes_attribute() {
        let src="class door { with(open, locked); with(~locked); int state(){return(has(open)*10+has(locked));} } void main(){write(door.state());}";
        assert_eq!(execute(src).unwrap(), "10");
    }
    #[test]
    fn toggle_changes_class_attribute() {
        let src="class door { with(open); int state(){toggle(open); return(has(open));} } void main(){write(door.state(),door.state());}";
        assert_eq!(execute(src).unwrap(), "01");
    }
    #[test]
    fn stores_class_short_and_long_descriptions() {
        let src="class room { setShort(\"Zimmer\"); setLong(\"Ein Raum.^\"); string description(){return(getLong());} } void main(){write(room.description());}";
        assert_eq!(execute(src).unwrap(), "Ein Raum.\n");
    }

    #[test]
    fn explicit_object_set_short_updates_that_object() {
        let src = r#"
            class room { void rename() { item.setShort("+Becher"); } }
            class item { setShort("+Glas"); }
            void main() { room.rename(); write(item.getShort(0, 0)); }
        "#;
        assert_eq!(execute(src).unwrap(), "Becher");
    }
    #[test]
    fn get_short_is_available_as_world_object_method() {
        let src = "class lion { setShort(\"+Loewe\"); } void main(){write(lion.getShort(0,1));}";
        assert_eq!(execute(src).unwrap(), "der Loewe");
    }
    #[test]
    fn unqualified_get_short_uses_current_world_object() {
        let src="class lion { setShort(\"+Loewe\"); string label(){ return getShort(0,0); } } void main(){write(lion.label());}";
        assert_eq!(execute(src).unwrap(), "Loewe");
    }
    #[test]
    fn unqualified_get_long_uses_current_world_object() {
        let src="class room { setLong(\"Ein Raum.\"); string description(){ return getLong(); } } void main(){write(room.description());}";
        assert_eq!(execute(src).unwrap(), "Ein Raum.");
    }
    #[test]
    fn moveto_updates_world_object_location() {
        let src="class room {} class key { void place(){moveto(room);} int is_here(){return(in(room));} } void main(){key.place();write(key.is_here());}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn moveto_can_be_called_on_explicit_object_reference() {
        let src =
            "class room {} class key {} void main(){key.moveto(room);write(key.location()==room);}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn explicit_object_moveto_null_detaches() {
        let src="class room {} class key {} void main(){key.moveto(room);key.moveto(NULL);write(key.location()==NULL);}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn location_returns_parent_and_moveto_null_detaches() {
        let src="class room {} class actor { void place(){moveto(room);} void detach(){moveto(NULL);} int has_room(){return(location()==room);} int detached(){return(location()==NULL);} } void main(){actor.place();write(actor.has_room());actor.detach();write(actor.detached());}";
        assert_eq!(execute(src).unwrap(), "11");
    }
    #[test]
    fn objects_inside_counts_visible_direct_contents_and_excludes_player() {
        let src="class room {} class key { with(hidden); } class coin {} class spieler {} void main(){key.moveto(room);coin.moveto(room);spieler.moveto(room);setPlayer(spieler);write(room.objectsInside(), room.items());}";
        assert_eq!(execute(src).unwrap(), "13");
    }
    #[test]
    fn objects_inside_is_zero_for_empty_room() {
        let src = "class room {} void main(){write(room.objectsInside());}";
        assert_eq!(execute(src).unwrap(), "0");
    }
    #[test]
    fn fetch_iterates_named_objects_and_filters_by_condition() {
        let src="class room {} class key { setShort(\"Schluessel\"); } class coin { setShort(\"Muenze\"); } void main(){object x; int n=0; key.moveto(room); coin.moveto(room); fetch(x,x.in(room),1){n++; write(count);} write(\":\",n,\":\",count);}";
        assert_eq!(execute(src).unwrap(), "22:2:2");
    }
    #[test]
    fn fetch_count_includes_only_objects_matching_condition() {
        let src="class room {} class key { setShort(\"Schluessel\"); } class coin { setShort(\"Muenze\"); with(hidden); } void main(){object x; int n=0; key.moveto(room); coin.moveto(room); fetch(x,x.in(room) && !x.has(hidden),1){n++; write(count);} write(\":\",n,\":\",count);} ";
        assert_eq!(execute(src).unwrap(), "1:1:1");
    }
    #[test]
    fn fetch_with_no_matching_objects_has_zero_count() {
        let src="class room {} class key { setShort(\"Schluessel\"); with(hidden); } void main(){object x; int n=0; key.moveto(room); fetch(x,x.in(room) && !x.has(hidden),1){n++;} write(n,\":\",count);} ";
        assert_eq!(execute(src).unwrap(), "0:0");
    }
    #[test]
    fn rejects_non_string_short_description() {
        let e = execute("class room { setShort(12); } void main(){}").unwrap_err();
        assert!(e.to_string().contains("String erwartet"));
    }
    #[test]
    fn rejects_uppercase_verb_patterns() {
        let e = execute("void main(){verb(\"Nimm #noun\",1,0);}").unwrap_err();
        assert!(e.to_string().contains("Großbuchstaben"));
    }
    #[test]
    fn rejects_invalid_verb_arguments() {
        let e = execute("void main(){verb(\"warte\",1,2);}").unwrap_err();
        assert!(e.to_string().contains("istMetaverb"));
    }
    #[test]
    fn reads_and_writes_typed_local_arrays() {
        let src="void main(){int nums[3]; nums[1]=7; nums[1]+=5; string words[2]; words[0]=\"hallo\"; write(nums[1],words[0]);}";
        assert_eq!(execute(src).unwrap(), "12hallo");
    }
    #[test]
    fn reads_and_writes_object_arrays_on_world_classes() {
        let src="class room { object exits[2]; void set(){exits[0]=key;} int has_key(){return(exits[0]==key);} } class key {} void main(){room.set();write(room.has_key());}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn multiline_string_joins_source_lines_and_removes_indentation() {
        let src = "void main(){write(\"Ein Satz\n\t\tgeht weiter.^Neue Zeile\");}";
        assert_eq!(execute(src).unwrap(), "Ein Satz geht weiter.\nNeue Zeile");
    }
    #[test]
    fn replaces_backslashes_with_quotes_in_string_output() {
        let src = r#"
            void main() {
                write("Falls du Hilfe brauchst, tippe \hilfe\.");
            }
        "#;
        assert_eq!(
            execute(src).unwrap(),
            "Falls du Hilfe brauchst, tippe \"hilfe\"."
        );
    }
    #[test]
    fn writes_array_elements_through_another_world_object() {
        let src="class room { object exits[2]; } class actor { void set(){room.exits[1]=room;} } void main(){actor.set();write(room.exits[1]==room);}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn set_player_sets_player_and_actor_globals() {
        let src="class spieler { int is_player(){return(player==this && actor==this);} } void main(){setPlayer(spieler);write(spieler.is_player());}";
        assert_eq!(execute(src).unwrap(), "1");
    }
    #[test]
    fn switch_matches_and_falls_through_until_break() {
        let src = r#"void main(){int x=2; switch(x){case(1);write("a");case(2);write("b");case(3);write("c");break;default;write("d");}}"#;
        assert_eq!(execute(src).unwrap(), "bc");
    }
    #[test]
    fn switch_runs_default_when_no_case_matches() {
        let src = r#"void main(){int x=9; switch(x){case(1);write("a");default;write("d");}}"#;
        assert_eq!(execute(src).unwrap(), "d");
    }
    #[test]
    fn switch_supports_string_cases() {
        let src = r#"void main(){string x="rot"; switch(x){case("blau");write("b");case("rot");write("r");break;}}"#;
        assert_eq!(execute(src).unwrap(), "r");
    }
    #[test]
    fn gender_returns_serialized_shortname_gender_codes() {
        let src="class masc { setShort(\"+Mann\"); } class fem { setShort(\"-Frau\"); } class neut { setShort(\"Buch\"); } class name { setShort(\"$Ringo\"); } class plural { setShort(\"&Leute\"); } void main(){write(masc.gender(),fem.gender(),neut.gender(),name.gender(),plural.gender());}";
        assert_eq!(execute(src).unwrap(), "01234");
    }
    #[test]
    fn gender_defaults_to_masculine_without_shortname() {
        assert_eq!(
            execute("class item {} void main(){write(item.gender());}").unwrap(),
            "0"
        );
    }
    #[test]
    fn get_short_applies_german_case_and_article() {
        let src="class lion { setShort(\"+Loewe\"); } void main(){write(lion.getShort(0,1),\"|\",lion.getShort(1,2),\"|\",lion.getShort(3,1));}";
        assert_eq!(execute(src).unwrap(), "der Loewe|einen Loewen|dem Loewe");
    }
    #[test]
    fn accusative_does_not_add_n_to_masculine_er_nouns() {
        let src = r#"class ship { setShort("+Späher"); } void main(){write(ship.getShort(1,1));}"#;
        assert_eq!(execute(src).unwrap(), "den Späher");
    }
    #[test]
    fn accusative_does_not_add_n_to_masculine_ling_nouns() {
        let src="class schnaps { setShort(\"+klein* Feigling\"); } void main(){write(schnaps.getShort(1,2));}";
        assert_eq!(execute(src).unwrap(), "einen kleinen Feigling");
    }
    #[test]
    fn neuter_accusative_keeps_adjective_ending_e() {
        let src =
            "class etrex { setShort(\"fremd* eTrex\"); } void main(){write(etrex.getShort(1,1));}";
        assert_eq!(execute(src).unwrap(), "das fremde eTrex");
    }
    #[test]
    fn halt_stops_current_action_without_runtime_error() {
        let src = r#"verb("scherz",99,0); class start {} class player { int onAction(int a){if(a==99){write("Vor halt.^");halt(1);write("Nach halt.^");return(1);}return(0);} } void main(){setPlayer(player);player.moveto(start);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"scherz\n:quit\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert_eq!(String::from_utf8(output).unwrap(), "> Vor halt.\n> ");
    }
    #[test]
    fn halt_three_suppresses_events_for_one_turn_only() {
        let src = r#"
            verb("pause", 98, 0);
            verb("weiter", 99, 0);

            class start {}

            class player {
                int onAction(int a) {
                    if (a == 98) {
                        write("Vor halt.^");
                        halt(3);
                        write("Nach halt.^");
                    }
                    return(1);
                }
            }

            class watcher {
                void init() {
                    startDaemon();
                }

                void daemon() {
                    write("Daemon.^");
                }
            }

            void main() {
                setPlayer(player);
                player.moveto(start);
            }
        "#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"pause\nweiter\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(!output.contains("Nach halt."));
        assert_eq!(output.matches("Daemon.").count(), 1);
    }
    #[test]
    fn halt_two_stops_second_noun_dispatch_but_not_first() {
        let src = r#"
            verb("nutze #single mit #single", 97, 0);

            class player {
                int onAction(int a) { return(0); }
            }

            class eins {
                setShort("-Eins");
                int onAction(int a) {
                    if (a == 97) {
                        write("Eins.^");
                        halt(2);
                        return(1);
                    }
                    return(0);
                }
            }

            class zwei {
                setShort("-Zwei");
                int onAction(int a) {
                    if (a == 97) {
                        write("Zwei.^");
                        return(1);
                    }
                    return(0);
                }
            }

            void main() {
                setPlayer(player);
                eins.moveto(player);
                zwei.moveto(player);
            }
        "#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"nutze eins mit zwei\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("Eins."));
        assert!(!output.contains("Zwei."));
    }
    #[test]
    fn halt_rejects_modes_outside_the_serialized_range() {
        let error = execute("void main(){halt(0);}").unwrap_err();
        assert!(error
            .to_string()
            .contains("Parameter muss 1, 2 oder 3 sein"));
    }
    #[test]
    fn string_placeholders_substitute_object_names_with_inflection() {
        let src="class item { setShort(\"fremd* eTrex\"); } void main(){object x; x=item; write(\"Weiterhin siehst du hier <einen x>.\");}";
        assert_eq!(
            execute(src).unwrap(),
            "Weiterhin siehst du hier ein fremdes eTrex."
        );
    }
    #[test]
    fn pnoun_uses_object_gender_and_case() {
        let src="class woman { setShort(\"-Frau\"); } void main(){write(woman.pnoun(0,1),\"/\",woman.pnoun(1,0));}";
        assert_eq!(execute(src).unwrap(), "Sie/sie");
    }
    #[test]
    fn reports_unsupported_world_features_instead_of_guessing() {
        let e = execute("class item {} void main(){item.unsupportedWorldFeature();}").unwrap_err();
        assert!(e.to_string().contains("unbekannte Methode"));
    }
    #[test]
    fn taking_object_moves_it_to_player_and_uses_serialized_substitutions() {
        let src = r#"verb("nimm|nehme #noun",11,0); class room {} class player {} class gps { setShort("+eTrex"); with(takeable); int onAction(int action){if(action==11){if(location()!=actor){moveto(actor);write("<Der actor> <trägst trägt> jetzt <den this>.^");}return(1);}return(0);} int carried(){return(location()==player);} } void main(){gps.moveto(room);player.moveto(room);setPlayer(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"nimm eTrex\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            "> Du trägst jetzt den eTrex.\n> "
        );
    }
    #[test]
    fn ctrl_c_requests_q_without_a_separate_confirmation() {
        let mut line = "unfinished command".to_owned();
        let mut output = Vec::new();
        assert_eq!(request_quit(&mut line, &mut output).unwrap(), 2);
        assert_eq!(line, "q");
        assert!(!String::from_utf8(output).unwrap().contains("j = ja"));
    }

    #[test]
    fn common_end_menu_accepts_all_three_choices_and_retries_invalid_input() {
        for (input, expected) in [
            ("w\n", GameEndChoice::Continue),
            ("n\n", GameEndChoice::Restart),
            ("e\n", GameEndChoice::Exit),
            ("?\nw\n", GameEndChoice::Continue),
            ("", GameEndChoice::Exit),
        ] {
            let mut input = std::io::Cursor::new(input.as_bytes());
            let mut output = Vec::new();
            assert_eq!(
                read_game_end_choice(&mut input, &mut output, false).unwrap(),
                expected
            );
            assert!(String::from_utf8(output)
                .unwrap()
                .contains("W = weiterspielen, N = neues Spiel, E = Ende"));
        }
    }

    #[test]
    fn quit_shows_end_choice_and_new_game_reinitializes_adventure() {
        let src = r#"verb("ende",99,0); class player { int onAction(int a){if(a==99){write("*** Ende! ***^");quit;}return(0);} } void main(){write("Start^");setPlayer(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"ende\nn\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        let out = String::from_utf8(output).unwrap();
        assert!(out.contains("*** Ende! ***"), "{out}");
        assert!(
            out.contains("W = weiterspielen, N = neues Spiel, E = Ende"),
            "{out}"
        );
        assert_eq!(out.matches("Start").count(), 2, "{out}");
    }

    #[test]
    fn q_is_a_builtin_game_end_command_without_verb_registration() {
        let src = r#"class player { int onAction(int a){return(0);} } void main(){setPlayer(player);write("Start^");}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"q\ne\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        let out = String::from_utf8(output).unwrap();
        assert!(
            out.contains("W = weiterspielen, N = neues Spiel, E = Ende"),
            "{out}"
        );
    }

    #[test]
    fn quit_and_ende_choices_exit_after_game_end() {
        let src = r#"verb("ende",99,0); class player { int onAction(int a){if(a==99){write("*** Ende! ***^");quit;}return(0);} } void main(){setPlayer(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        for choice in ["e"] {
            let mut input = std::io::Cursor::new(format!("ende\n{choice}\n").into_bytes());
            let mut output = Vec::new();
            Interpreter::new()
                .run_interactive(&program, &mut input, &mut output, false)
                .unwrap();
            let out = String::from_utf8(output).unwrap();
            assert!(
                out.contains("*** Ende! ***"),
                "Ende-Ausgabe fehlt bei {choice}: {out}"
            );
            assert!(
                !out.contains("Bitte W, N oder E eingeben"),
                "Beenden-Auswahl wurde abgelehnt: {choice}: {out}"
            );
        }
    }

    #[test]
    fn command_parser_resolves_each_gender_marked_shortname_alias() {
        let src = r#"verb("untersuche|u #noun",42,0); class player { int onAction(int a){return(0);} } class nuts { setShort("-Tüte Erdnüsse,-Erdnüsse,-Nüsse,-Peanuts"); int onAction(int a){if(a==42){write("Nüsse erkannt.^");return(1);}return(0);} } void main(){setPlayer(player);nuts.moveto(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        for noun in [
            "Tüte Erdnüsse",
            "Tüte mit Erdnüssen",
            "Erdnüsse",
            "Nüsse",
            "Peanuts",
        ] {
            let input_text = format!("u {noun}\n:q\n");
            let mut input = std::io::Cursor::new(input_text.into_bytes());
            let mut output = Vec::new();
            Interpreter::new()
                .run_interactive(&program, &mut input, &mut output, false)
                .unwrap();
            assert!(
                String::from_utf8(output)
                    .unwrap()
                    .contains("Nüsse erkannt."),
                "Alias nicht erkannt: {noun}"
            );
        }
    }

    #[test]
    fn open_with_held_object_keeps_mit_as_verb_preposition() {
        let src = r#"verb("öffne #noun mit #held",28,0); class player { int onAction(int a){return(0);} } class shed { setShort("+Bauwagen"); int onAction(int a){if(a==28){write("Geöffnet.^");return(1);}return(0);} } class crowbar { setShort("+Brecheisen"); int onAction(int a){if(a==28){write("Das Brecheisen kann nicht aufgeschlossen werden.^");return(1);}return(0);} } void main(){setPlayer(player);shed.moveto(player);crowbar.moveto(player);} "#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input =
            std::io::Cursor::new("öffne Bauwagen mit Brecheisen\n:q\n".as_bytes().to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        let out = String::from_utf8(output).unwrap();
        assert!(out.contains("Geöffnet."));
        assert!(
            !out.contains("Das Brecheisen kann nicht aufgeschlossen werden."),
            "Werkzeug wurde fälschlich als zweites Ziel behandelt: {out}"
        );
    }

    #[test]
    fn give_command_accepts_preposition_an_between_objects() {
        let src = r#"verb("gib|gebe #noun an #noun",23,0); class player { int onAction(int a){return(0);} } class nuts { setShort("-Tüte Erdnüsse,-Erdnüsse,-Nüsse"); } class squirrel { setShort("+Eichhörnchen"); int onAction(int a){if(a==23 && nuts.isfirst()){write("Nüsse übergeben.^");return(1);}return(0);} } void main(){setPlayer(player);nuts.moveto(player);squirrel.moveto(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(
            "gib tüte mit erdnüssen an eichhörnchen\n:q\n"
                .as_bytes()
                .to_vec(),
        );
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert!(String::from_utf8(output)
            .unwrap()
            .contains("Nüsse übergeben."));
    }

    #[test]
    fn parser_object_position_is_available_through_isfirst_and_issecond() {
        let src = r#"verb("gib #single an #single",55,0); class player { int onAction(int a){return(0);} } class key { int onAction(int a){if(a==55){write(key.isfirst());return(1);}return(0);} } class person { int onAction(int a){if(a==55){write(person.issecond());return(1);}return(0);} } void main(){setPlayer(player);key.moveto(player);person.moveto(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"gib key an person\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        let out = String::from_utf8(output).unwrap();
        assert!(out.contains("1"), "{out}");
    }

    #[test]
    fn command_parser_resolves_noun_and_dispatches_action_to_object() {
        let src = r#"verb("untersuche|u #noun",42,0); class player { int onAction(int a){return(0);} } class key { setShort("+Schlüssel,Schluessel"); int onAction(int a){if(a==42){write("Der Schlüssel.^");return(1);}return(0);} } void main(){setPlayer(player);key.moveto(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new("u Schlüssel\n:q\n".as_bytes().to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        let out = String::from_utf8(output).unwrap();
        assert!(out.contains("Der Schlüssel."), "{out}");
    }
    #[test]
    fn command_parser_matches_alternatives_and_multiword_object_names() {
        let src = r#"verb("nimm|nehme #noun",7,0); class player { int onAction(int a){return(0);} } class iron_bar { setShort("Brecheisen,Eisen"); int onAction(int a){if(a==7){write("Aufgehoben.^");return(1);}return(0);} } void main(){setPlayer(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new(b"nehme Brecheisen\n:q\n".to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert!(String::from_utf8(output).unwrap().contains("Aufgehoben."));
    }

    #[test]
    fn command_parser_resolves_noun_after_shortname_adjective() {
        let src = r#"verb("untersuche|u #noun",42,0); class player { int onAction(int a){return(0);} } class gps { setShort("heißgeliebt* Oregon,GPS"); int onAction(int a){if(a==42){write("GPS erkannt.^");return(1);}return(0);} } void main(){setPlayer(player);}"#;
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        let mut input = std::io::Cursor::new("u Oregon\n:q\n".as_bytes().to_vec());
        let mut output = Vec::new();
        Interpreter::new()
            .run_interactive(&program, &mut input, &mut output, false)
            .unwrap();
        assert!(String::from_utf8(output).unwrap().contains("GPS erkannt."));
    }
}
