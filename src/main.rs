mod bytecode;
mod bytecode_tags;
pub mod floyd_runtime;
mod interpreter;
mod lexer;
mod object_model;
mod parser;
pub mod preprocessor;
mod program;
mod runtime;
mod serialized_crypto;
mod serialized_format;
mod terminal;

use std::{
    env, fs,
    io::{self, IsTerminal, Write},
    process,
};

/// Print the command-line interface supported by the development interpreter.
fn usage() {
    eprintln!("Floyd Next — Rust interpreter (development build)\n\nUsage:\n  floyd lex <file.floyd>\n  floyd preprocess <file.floyd>\n  floyd check <file.floyd>\n  floyd parse <file.floyd>\n  floyd run <file.floyd> [--images=auto|never|iterm|sixel]\n  floyd audit <directory>\n  floyd inspect <file.floydc|file.floyds>\n  floyd analyze <file.floydc|file.floyds>\n  floyd dump-code <file.floydc|file.floyds>\n  floyd tags [category]\n  floyd tag <three-letter-code>\n  floyd decode <file.floydc|file.floyds> [output.txt]\n  floyd version");
}

/// Read a source file and terminate with a user-facing diagnostic on failure.
///
/// Encoding detection itself lives in the reusable preprocessor module.
fn read_source(path: &str) -> String {
    match preprocessor::read_floyd_source(path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{}: {}", path, e);
            process::exit(1);
        }
    }
}

/// Command-line entry point.
///
/// The CLI exposes the individual source pipeline stages as well as execution,
/// compatibility auditing, and inspection of serialized serialized models.
fn main() {
    let args: Vec<String> = env::args().collect();
    let serialized_run = args.get(1).map(String::as_str) == Some("run")
        && args
            .get(2)
            .map(|path| path.to_ascii_lowercase().ends_with(".floydc"))
            .unwrap_or(false);
    let selected_command = if serialized_run {
        Some("serialized-run")
    } else {
        args.get(1).map(String::as_str)
    };
    match selected_command {
        // Serialized `.floydc` and `.floyds` files are encrypted serialized models.
        // They must be decoded before their headers or metadata can be read.
        Some("inspect")
        | Some("decode")
        | Some("analyze")
        | Some("dump-code")
        | Some("serialized-run") => {
            let command = if serialized_run {
                "serialized-run"
            } else {
                args[1].as_str()
            };
            let Some(path) = args.get(2) else {
                usage();
                process::exit(2);
            };
            let encrypted = match fs::read(path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    eprintln!("{}: {}", path, error);
                    process::exit(1);
                }
            };
            let decoded = match serialized_crypto::decode(&encrypted) {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("{}: {}", path, error);
                    process::exit(1);
                }
            };
            if command == "decode" {
                let output = args
                    .get(3)
                    .cloned()
                    .unwrap_or_else(|| format!("{path}.decoded.txt"));
                if let Err(error) = fs::write(&output, decoded.as_bytes()) {
                    eprintln!("{}: {}", output, error);
                    process::exit(1);
                }
                println!(
                    "Entschlüsselt: {} ({} Bytes, {} Zeilen)",
                    output,
                    decoded.len(),
                    decoded.lines().count()
                );
            } else if command == "serialized-run" {
                let program = match program::ProgramModel::parse(&decoded) {
                    Ok(program) => program,
                    Err(error) => {
                        eprintln!(
                            "{}: Serialized-Floyd-Programm konnte nicht dekodiert werden: {}",
                            path, error
                        );
                        process::exit(1);
                    }
                };
                let mut executor = program.executor();
                let mut ticks = 0usize;
                let mut expect_path = None;
                let mut options = args.iter().skip(3).cloned().collect::<Vec<_>>();
                let scripted_input = options.iter().any(|option| option.starts_with("--input="));
                if let Some(input_path) = options
                    .iter()
                    .find_map(|option| option.strip_prefix("--input="))
                {
                    let input = fs::read_to_string(input_path).unwrap_or_else(|error| {
                        eprintln!("{}: {}", input_path, error);
                        process::exit(1);
                    });
                    options.extend(
                        input
                            .lines()
                            .map(str::trim)
                            .filter(|line| !line.is_empty() && !line.starts_with('#'))
                            .map(|line| format!("--{line}")),
                    );
                }
                for option in &options {
                    if option.starts_with("--input=") {
                        continue;
                    } else if let Some(words) = option.strip_prefix("--words=") {
                        executor.set_input_words(
                            words
                                .split(',')
                                .filter(|word| !word.is_empty())
                                .map(str::to_owned)
                                .collect(),
                        );
                    } else if let Some(key) = option.strip_prefix("--key=") {
                        executor.set_key(key);
                    } else if let Some(menu) = option.strip_prefix("--menu=") {
                        let selection = menu.parse::<i32>().unwrap_or_else(|_| {
                            eprintln!("ungültige Menüauswahl: {menu}");
                            process::exit(2);
                        });
                        executor.set_menu_selection(Some(selection));
                    } else if let Some(value) = option.strip_prefix("--ticks=") {
                        ticks = value.parse::<usize>().unwrap_or_else(|_| {
                            eprintln!("ungültige Tick-Anzahl: {value}");
                            process::exit(2);
                        });
                    } else if let Some(path) = option.strip_prefix("--expect=") {
                        expect_path = Some(path.to_owned());
                    } else {
                        eprintln!("unbekannte run-Option: {option}");
                        process::exit(2);
                    }
                }
                match program.start(&mut executor) {
                    Ok(result) => {
                        if !scripted_input && expect_path.is_none() {
                            let ansi = io::stdout().is_terminal();
                            let output = interpreter::normalize_string_literal(&executor.output);
                            print!("{}", terminal::render(&output, ansi));
                            io::stdout().flush().ok();
                            let stdin = io::stdin();
                            let mut input = stdin.lock();
                            let mut output = io::stdout();
                            let mut history = Vec::new();
                            let mut line = String::new();
                            let use_terminal_editor =
                                io::stdin().is_terminal() && io::stdout().is_terminal();
                            let mut show_end_menu = false;
                            loop {
                                let read = if show_end_menu {
                                    show_end_menu = false;
                                    line.clear();
                                    line.push('q');
                                    2
                                } else {
                                    interpreter::read_interactive_line(
                                        &mut input,
                                        &mut output,
                                        &mut history,
                                        &mut line,
                                        use_terminal_editor,
                                    )
                                    .unwrap_or_else(|error| {
                                        eprintln!("stdin: {error}");
                                        process::exit(1);
                                    })
                                };
                                if read == 0 || read == usize::MAX {
                                    break;
                                }
                                if matches!(
                                    line.trim().to_ascii_lowercase().as_str(),
                                    "q" | "quit" | "ende"
                                ) {
                                    match interpreter::read_game_end_choice(
                                        &mut input,
                                        &mut output,
                                        use_terminal_editor,
                                    )
                                    .unwrap_or(interpreter::GameEndChoice::Exit)
                                    {
                                        interpreter::GameEndChoice::Exit => {
                                            output.flush().ok();
                                            break;
                                        }
                                        interpreter::GameEndChoice::Restart => {
                                            executor = program.executor();
                                            if let Err(error) = program.start(&mut executor) {
                                                eprintln!(
                                                        "Neues Spiel konnte nicht gestartet werden: {error}"
                                                    );
                                                process::exit(1);
                                            }
                                            let restarted = interpreter::normalize_string_literal(
                                                &executor.output,
                                            );
                                            write!(
                                                output,
                                                "{}",
                                                terminal::render(&restarted, ansi)
                                            )
                                            .ok();
                                            output.flush().ok();
                                        }
                                        interpreter::GameEndChoice::Continue => {}
                                    }
                                    continue;
                                }
                                let words = line
                                    .split_whitespace()
                                    .map(str::to_owned)
                                    .collect::<Vec<_>>();
                                if words.is_empty() {
                                    continue;
                                }
                                executor.set_input_words(words);
                                let mut before = executor.output.len();
                                let action = match program.resolve_action(&line, &mut executor) {
                                    Ok(action) => Some(action),
                                    Err(error) => {
                                        writeln!(
                                            output,
                                            "{}",
                                            terminal::render(&error.to_string(), ansi)
                                        )
                                        .ok();
                                        output.flush().ok();
                                        continue;
                                    }
                                };
                                let mut answer_result = if let Some(action) = action {
                                    executor.begin_action_replay();
                                    executor.dispatch_action(action)
                                } else {
                                    Err(floyd_runtime::FloydRuntimeError::Runtime(
                                        "unbekanntes Verb".into(),
                                    ))
                                };
                                let mut replay_output = String::new();
                                let mut cancelled_menu = false;
                                let mut root_menu_entries: Option<Vec<String>> = None;
                                while let Err(floyd_runtime::FloydRuntimeError::MenuRequest {
                                    entries,
                                }) = &answer_result
                                {
                                    let is_root_menu = root_menu_entries
                                        .as_ref()
                                        .map(|root| root == entries)
                                        .unwrap_or(true);
                                    if root_menu_entries.is_none() {
                                        root_menu_entries = Some(entries.clone());
                                    }
                                    if executor.output.len() > before {
                                        let raw = executor.output[before..].to_owned();
                                        replay_output.push_str(&raw);
                                        let rendered = interpreter::normalize_string_literal(&raw);
                                        write!(output, "{}", terminal::render(&rendered, ansi))
                                            .ok();
                                        output.flush().ok();
                                        before = executor.output.len();
                                        if rendered.contains("[LEERTASTE]") {
                                            interpreter::read_space_pause(
                                                &mut input,
                                                &mut output,
                                                use_terminal_editor,
                                            )
                                            .unwrap_or_else(|error| {
                                                eprintln!("Tasteneingabe fehlgeschlagen: {error}");
                                                process::exit(1);
                                            });
                                        }
                                    }
                                    let entries = entries.clone();
                                    if !use_terminal_editor {
                                        writeln!(output, "(ESC = zurück  ENTER = Auswahl)").ok();
                                        for (index, entry) in entries.iter().enumerate() {
                                            writeln!(output, " {}  {}", index + 1, entry).ok();
                                        }
                                    }
                                    let selection = interpreter::read_menu_selection(
                                        &mut input,
                                        &mut output,
                                        &entries,
                                        use_terminal_editor,
                                    )
                                    .unwrap_or(None);
                                    let cancelled = selection.is_none();
                                    cancelled_menu |= cancelled;
                                    let selected_value =
                                        selection.map(|value| value as i32 + 1).unwrap_or(0);
                                    executor.record_menu_selection(selected_value);
                                    executor.set_menu_selection(None);
                                    if let Some(action) = action {
                                        executor.output.truncate(before);
                                        executor.begin_action_replay();
                                        answer_result = executor.dispatch_action(action);
                                        let generated = executor.output[before..].to_owned();
                                        if generated.starts_with(&replay_output) {
                                            executor.output.truncate(before);
                                            executor
                                                .output
                                                .push_str(&generated[replay_output.len()..]);
                                        }
                                        if cancelled && !is_root_menu && root_menu_entries.is_some()
                                        {
                                            executor.output.truncate(before);
                                            executor.reset_menu_replay(0);
                                            answer_result = Err(
                                                floyd_runtime::FloydRuntimeError::MenuRequest {
                                                    entries: root_menu_entries
                                                        .clone()
                                                        .unwrap_or_default(),
                                                },
                                            );
                                            cancelled_menu = false;
                                            continue;
                                        }
                                    } else {
                                        break;
                                    }
                                }
                                if cancelled_menu && answer_result.is_ok() {
                                    executor.output.truncate(before);
                                    if let Err(error) = executor.redraw_current_room() {
                                        eprintln!("Ortsausgabe fehlgeschlagen: {error}");
                                    }
                                }
                                executor.clear_action_replay();
                                show_end_menu = matches!(
                                    answer_result,
                                    Err(floyd_runtime::FloydRuntimeError::Quit)
                                );
                                if let Err(error) = answer_result {
                                    if !matches!(
                                        error,
                                        floyd_runtime::FloydRuntimeError::Halt(_)
                                            | floyd_runtime::FloydRuntimeError::Quit
                                    ) {
                                        let message = format!("{}\n", error);
                                        write!(output, "{}", terminal::render(&message, ansi)).ok();
                                    }
                                }
                                if !show_end_menu {
                                    match executor.run_daemons_and_timers() {
                                        Ok(()) => {}
                                        Err(floyd_runtime::FloydRuntimeError::Quit) => {
                                            show_end_menu = true
                                        }
                                        Err(error) => {
                                            eprintln!(
                                                "Serialized-Tick brach kontrolliert ab: {error}"
                                            );
                                            process::exit(1);
                                        }
                                    }
                                }
                                let rendered = interpreter::normalize_string_literal(
                                    &executor.output[before..],
                                );
                                write!(output, "{}", terminal::render(&rendered, ansi)).ok();
                                output.flush().ok();
                            }
                            return;
                        }
                        for _ in 0..ticks {
                            if let Err(error) = executor.run_daemons_and_timers() {
                                eprintln!("Serialized-Tick brach kontrolliert ab: {error}");
                                process::exit(1);
                            }
                        }
                        println!("Serialized main() beendet: {result:?}");
                        println!("Ticks ausgeführt: {ticks}");
                        println!("Ausgabe: {}", executor.output);
                        println!("Frontend-Ereignisse: {:?}", executor.output_events);
                        if let Some(expect_path) = expect_path {
                            let actual = format!(
                                "result: {result:?}\nticks: {ticks}\noutput: {}\nevents: {:?}\n",
                                executor.output, executor.output_events
                            );
                            let expected =
                                fs::read_to_string(&expect_path).unwrap_or_else(|error| {
                                    eprintln!("{}: {}", expect_path, error);
                                    process::exit(1);
                                });
                            if actual != expected {
                                eprintln!("Transcript stimmt nicht überein: {expect_path}");
                                eprintln!("Erwartet:\n{expected}");
                                eprintln!("Tatsächlich:\n{actual}");
                                process::exit(1);
                            }
                            println!("Transcript erfolgreich geprüft: {expect_path}");
                        }
                    }
                    Err(error) => {
                        eprintln!("Serialized-Spielstart brach kontrolliert ab: {error}");
                        eprintln!("Registrierte Funktionen: {:?}", executor.function_names());
                        eprintln!("Ausgabe bis dahin: {}", executor.output);
                        eprintln!("Frontend-Ereignisse: {:?}", executor.output_events);
                        process::exit(1);
                    }
                }
            } else if command == "dump-code" {
                let program = match program::ProgramModel::parse(&decoded) {
                    Ok(program) => program,
                    Err(error) => {
                        eprintln!(
                            "{}: Serialized-Floyd-Programm konnte nicht dekodiert werden: {}",
                            path, error
                        );
                        process::exit(1);
                    }
                };
                let _runtime_bridge = program.executor();
                println!("Serialized-Codekörper: {path}");
                for (class_index, class) in program.classes.iter().enumerate() {
                    println!(
                        "Klasse {}: {} ({} Funktionen)",
                        class_index,
                        class.name,
                        class.functions.len()
                    );
                    println!("  Beschreibung: {}", class.content);
                    for (function_index, function) in class.functions.iter().enumerate() {
                        println!(
                            "  Funktion {}: {} ({} Statements)",
                            function_index, function.name, function.statement_count
                        );
                    }
                }
                println!(
                    "Globale Funktionen im Codekörper: {}",
                    program.global_functions.len()
                );
                for (function_index, function) in program.global_functions.iter().enumerate() {
                    println!(
                        "  Globale Funktion {}: {} ({} Statements)",
                        function_index, function.name, function.statement_count
                    );
                }
                let resolved = program.resolved_references();
                println!(
                    "Referenzen: {} aufgelöst, {} ohne Metadaten",
                    resolved
                        .iter()
                        .filter(|reference| reference.name.is_some())
                        .count(),
                    resolved
                        .iter()
                        .filter(|reference| reference.name.is_none())
                        .count()
                );
                for reference in resolved.iter().take(12) {
                    println!(
                        "  {}{} -> {}",
                        reference.kind,
                        reference.id,
                        reference.name.as_deref().unwrap_or("<unbekannt>")
                    );
                }
                println!("Cursorposition: {}", program.body_cursor_position);
                println!(
                    "Strukturell dekodierte Klassen: {} / {}",
                    program.classes.len(),
                    program.metadata.classes.len()
                );
            } else if command == "analyze" {
                let model = match program::ProgramMetadata::parse(&decoded) {
                    Ok(model) => model,
                    Err(error) => {
                        eprintln!(
                            "{}: Metadaten des Serialized-Floyd-Modells konnten nicht gelesen werden: {}",
                            path, error
                        );
                        process::exit(1);
                    }
                };
                println!("Serialized-Floyd-Modell: {path}");
                println!(
                    "Dateityp: {} | Serienfeld: {} | Format: {}",
                    model.header.kind.as_str(),
                    model.header.serial,
                    model.header.format_version
                );
                println!("Globale Variablen: {}", model.global_variable_count());
                for (i, group) in model.global_variable_groups.iter().enumerate() {
                    if !group.is_empty() {
                        println!("  Gruppe {i}: {}", group.join(", "));
                    }
                }
                println!("Verben: {}", model.verbs.len());
                println!("Klassen: {}", model.classes.len());
                for class in &model.classes {
                    let vars = program::ProgramMetadata::class_variable_count(class);
                    println!(
                        "  {} — {} Variablen, {} Funktionen",
                        class.class.name,
                        vars,
                        class.functions.len()
                    );
                }
                println!("Globale Funktionen: {}", model.global_functions.len());
                for function in &model.global_functions {
                    println!("  {} (Typ {})", function.name, function.kind);
                }
                println!(
                    "Beginn der kompilierten Klassen-/Funktionsinhalte: Zeile {}",
                    model.body_start_line
                );
                println!(
                    "Noch nicht dekodierte Inhaltszeilen: {}",
                    model.remaining_lines
                );
            } else {
                let header = match serialized_format::SerializedHeader::parse(&decoded) {
                    Ok(header) => header,
                    Err(error) => {
                        eprintln!(
                            "{}: ungültige Serialized-Floyd-Serialisierung: {}",
                            path, error
                        );
                        process::exit(1);
                    }
                };
                println!("Serialized-Floyd-Datei: {path}");
                println!("Formatkennung: {}", header.format_version);
                println!("Datums-/Versionsfeld: {}", header.serial);
                println!("Dateityp: {}", header.kind.as_str());
                println!("Codezeilen laut Datei: {}", header.lines_of_code);
                println!(
                    "Entschlüsselte Größe: {} Bytes / {} Zeilen",
                    decoded.len(),
                    header.total_lines
                );
                println!(
                    "Klassen-/Objektverzeichnis: {} Einträge",
                    header.declared_class_count
                );
                for class in header.classes.iter().take(30) {
                    let kind = if class.is_abstract {
                        "abstrakt"
                    } else {
                        "konkret"
                    };
                    let base = header.base_name(class).unwrap_or("—");
                    println!(
                        "  [{:>3}] {:<24} Basis: {:<20} {}",
                        class.index, class.name, base, kind
                    );
                }
                if header.classes.len() > 30 {
                    println!("  ... ({} weitere)", header.classes.len() - 30);
                }
                println!("Hinweis: Das ist ein serialisiertes Spielmodell, kein normaler Floyd-Quelltext.");
            }
        }
        // List the serialized serialized Floyd code-element registry.
        Some("tags") => {
            let category = args.get(2).map(String::as_str);
            let entries = bytecode_tags::CODE_TAGS
                .iter()
                .filter(|entry| category.map(|c| c == entry.category).unwrap_or(true));
            println!(
                "Serialized-Floyd-Codeelement-Register: {} bekannte Tags",
                bytecode_tags::CODE_TAGS.len()
            );
            if let Some(category) = category {
                println!("Kategorie: {category}");
            }
            for entry in entries {
                println!("{}  {:<18} {}", entry.tag, entry.class_name, entry.category);
            }
        }
        // Resolve one three-letter serialized code-element tag.
        Some("tag") => {
            let Some(code) = args.get(2) else {
                usage();
                process::exit(2);
            };
            match bytecode_tags::find_tag(code) {
                Some(entry) => {
                    println!("{}  {}  ({})", entry.tag, entry.class_name, entry.category)
                }
                None => {
                    eprintln!("Unbekannter Serialized-Floyd-CodeTag: {code}");
                    process::exit(1);
                }
            }
        }
        Some("version") => println!("Floyd Next {}", env!("CARGO_PKG_VERSION")),
        // Audit is a batch diagnostic; files without main() are reported as
        // fragments instead of being treated as failed games.
        Some("audit") => {
            let Some(directory) = args.get(2) else {
                usage();
                process::exit(2);
            };
            let root = std::path::Path::new(directory);
            if !root.is_dir() {
                eprintln!("{}: kein Verzeichnis", root.display());
                process::exit(2);
            }
            // Walk recursively because adventure projects may keep source
            // fragments in subdirectories.
            fn collect(
                dir: &std::path::Path,
                files: &mut Vec<std::path::PathBuf>,
            ) -> std::io::Result<()> {
                for entry in fs::read_dir(dir)? {
                    let path = entry?.path();
                    if path.is_dir() {
                        collect(&path, files)?;
                    } else if path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("floyd"))
                        .unwrap_or(false)
                    {
                        files.push(path);
                    }
                }
                Ok(())
            }
            let mut files = Vec::new();
            if let Err(error) = collect(root, &mut files) {
                eprintln!("{}: {}", root.display(), error);
                process::exit(1);
            }
            files.sort();
            let mut preprocessed = 0usize;
            let mut lexed = 0usize;
            let mut parsed = 0usize;
            let mut started = 0usize;
            let mut start_failed = 0usize;
            let mut expected_start_failed = 0usize;
            let mut no_main = 0usize;
            // This original example is incomplete in the same way in the
            // The original fixture refers to the undefined variable
            // `spieler` (and subsequently to other missing objects). Keep the
            // diagnostic visible, but do not let this known fixture obscure
            // regressions in the compatibility audit.
            let expected_runtime_failures = [(
                "einrad.floyd",
                "incomplete original example (undefined variables/classes)",
            )];
            println!("Floyd compatibility audit: {} files", files.len());
            for path in &files {
                let mut pp = preprocessor::Preprocessor::new();
                if let Some(parent) = path.parent() {
                    pp.add_include_dir(parent);
                }
                pp.add_include_dir(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("stdlib/current"),
                );
                let label = path.strip_prefix(root).unwrap_or(path).display();
                match pp.process_file(path) {
                    Err(error) => println!("ERROR    {label} — preprocessor: {error}"),
                    Ok(expanded) => {
                        preprocessed += 1;
                        match lexer::lex(&expanded.source) {
                            Err(error) => println!("ERROR    {label} — lexer: {error}"),
                            Ok(tokens) => {
                                lexed += 1;
                                match parser::parse(&tokens) {
                                    Err(error) => println!(
                                        "ERROR    {label} — parser: {}:{}: {}",
                                        error.line, error.column, error.message
                                    ),
                                    Ok(program) => {
                                        parsed += 1;
                                        let has_main = program.items.iter().any(|item| matches!(item, parser::Node::Function { name, .. } if name == "main"));
                                        if has_main {
                                            match interpreter::Interpreter::new().run(&program) {
                                                Ok(output) => {
                                                    started += 1;
                                                    println!("START OK {label} — {} syntax elements, {} output characters", program.items.len(), output.chars().count());
                                                }
                                                Err(interpreter::ExecError::Quit) => {
                                                    started += 1;
                                                    println!("START ENDED {label} — game exits normally during startup");
                                                }
                                                Err(error) => {
                                                    if let Some((_, reason)) =
                                                        expected_runtime_failures.iter().find(
                                                            |(expected, _)| {
                                                                *expected == label.to_string()
                                                            },
                                                        )
                                                    {
                                                        expected_start_failed += 1;
                                                        println!(
                                            "START EXPECTED ERROR {label} — {reason}: {error}"
                                        );
                                                    } else {
                                                        start_failed += 1;
                                                        println!("START ERROR {label} — runtime: {error}");
                                                    }
                                                }
                                            }
                                        } else {
                                            no_main += 1;
                                            println!("OK      {label} — {} syntax elements, no main() (fragment/test file)", program.items.len());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            println!("\nResult: {preprocessed}/{} preprocessed, {lexed}/{} lexically valid, {parsed}/{} parsed.", files.len(), files.len(), files.len());
            println!(
                "Startup check: {started} successful/ended normally, {start_failed} unexpected runtime errors, {expected_start_failed} expected runtime errors, {no_main} fragments without main()."
            );
            if parsed != files.len() || start_failed > 0 {
                process::exit(1);
            }
        }
        // These commands expose non-executing source pipeline stages.
        Some("lex") => {
            let Some(path) = args.get(2) else {
                usage();
                process::exit(2);
            };
            match lexer::lex(&read_source(path)) {
                Ok(tokens) => {
                    for token in tokens {
                        println!(
                            "{:>4}:{:<3} {:<16} {:?}",
                            token.line,
                            token.column,
                            token.kind.name(),
                            token.lexeme
                        );
                    }
                }
                Err(e) => {
                    eprintln!("{}", e);
                    process::exit(1);
                }
            }
        }
        // Interactive source execution. Terminal-specific behavior is selected
        // here while the interpreter remains reusable by tests and other UIs.
        Some("run") => {
            let Some(path) = args.get(2) else {
                usage();
                process::exit(2);
            };
            let image_mode = args
                .get(3)
                .map(|value| value.strip_prefix("--images=").unwrap_or(value))
                .map(terminal::ImageMode::from_cli);
            let image_mode = match image_mode {
                Some(Some(mode)) => mode,
                Some(None) => {
                    eprintln!("Unbekannter Bildmodus. Erlaubt sind: auto, never, iterm, sixel");
                    process::exit(2);
                }
                None => terminal::ImageMode::Auto,
            };
            if path.to_ascii_lowercase().ends_with(".floydc")
                || path.to_ascii_lowercase().ends_with(".floyds")
            {
                eprintln!("{path}: serialisierte Serialized-Floyd-Datei; direkte Ausführung wird noch nicht unterstützt.");
                process::exit(2);
            }
            let mut pp = preprocessor::Preprocessor::new();
            if let Some(parent) = std::path::Path::new(path).parent() {
                pp.add_include_dir(parent);
            }
            pp.add_include_dir(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("stdlib/current"),
            );
            let expanded = match pp.process_file(path) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("{}", e);
                    process::exit(1);
                }
            };
            let tokens = match lexer::lex(&expanded.source) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("{}", e);
                    process::exit(1);
                }
            };
            let program = match parser::parse(&tokens) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("{}", e);
                    process::exit(1);
                }
            };
            use std::io::IsTerminal;
            println!("Floyd Next {}", env!("CARGO_PKG_VERSION"));
            let stdin = std::io::stdin();
            let stdout = std::io::stdout();
            let mut input = stdin.lock();
            let mut output = stdout.lock();
            match interpreter::Interpreter::new()
                .with_image_mode(image_mode)
                .with_image_root(
                    std::path::Path::new(path)
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new(".")),
                )
                .with_image_sidecar(std::path::Path::new(path).with_extension("images"))
                .run_interactive_terminal(
                    &program,
                    &mut input,
                    &mut output,
                    std::io::stdout().is_terminal(),
                ) {
                Ok(()) => {}
                Err(e) => {
                    eprintln!("Laufzeitfehler: {e}");
                    process::exit(1);
                }
            }
        }
        Some("preprocess") | Some("check") | Some("parse") => {
            let command = args[1].as_str();
            let Some(path) = args.get(2) else {
                usage();
                process::exit(2);
            };
            if path.to_ascii_lowercase().ends_with(".floydc")
                || path.to_ascii_lowercase().ends_with(".floyds")
            {
                eprintln!("{path}: verschlüsselte Serialized-Floyd-Spiel-/Speicherdatei. Bitte `floyd inspect {path}`, `floyd analyze {path}` oder `floyd decode {path}` verwenden; das ist kein Quelltext für `check`.");
                process::exit(2);
            }
            let mut pp = preprocessor::Preprocessor::new();
            if let Some(parent) = std::path::Path::new(path).parent() {
                pp.add_include_dir(parent);
            }
            pp.add_include_dir(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("stdlib/current"),
            );
            let result = match pp.process_file(path) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("{}", e);
                    process::exit(1);
                }
            };
            if command == "preprocess" {
                print!("{}", result.source);
            } else {
                match lexer::lex(&result.source) {
                    Ok(tokens) => {
                        if command == "parse" || command == "check" {
                            match parser::parse(&tokens) {
                            Ok(program) => println!("OK: Präprozessor, Lexer und Parser erfolgreich ({} Dateien, {} Tokens, {} Syntaxelemente).", result.files.len(), tokens.len().saturating_sub(1), program.items.len()),
                            Err(e) => { eprintln!("Parser: {}", e); process::exit(1); }
                        }
                        }
                    }
                    Err(e) => {
                        eprintln!("Lexer: {}", e);
                        process::exit(1);
                    }
                }
            }
        }
        _ => usage(),
    }
}

#[cfg(test)]
mod integration_tests {
    use super::*;

    #[test]
    fn bundled_zwenkauer_adventure_preprocesses_lexes_and_parses() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let source = root.join("examples/zwenkauer_forst.floyd");
        let mut pp = preprocessor::Preprocessor::new();
        pp.add_include_dir(root.join("stdlib/current"));
        let expanded = pp
            .process_file(&source)
            .expect("Zwenkauer includes must resolve");
        assert_eq!(
            expanded.files.len(),
            9,
            "adventure plus eight standard includes"
        );
        let tokens = lexer::lex(&expanded.source).expect("bundled adventure must lex");
        let ast = parser::parse(&tokens).expect("bundled adventure must parse");
        assert!(!ast.items.is_empty());
    }
}
