//! Preprocessor for the serialized Floyd source format.
//! Supports #include, #define, #ifdef, #ifndef, #else and #endif.
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

/// Read a Floyd source file using the encodings used by original Floyd tools.
///
/// The loader accepts UTF-8, UTF-16 (with or without a byte-order mark), and
/// finally falls back to ISO-8859-1 for old single-byte source files.
///
/// # Errors
///
/// Returns an I/O error when the file cannot be read or contains invalid
/// UTF-16 data.
pub fn read_floyd_source(path: impl AsRef<Path>) -> std::io::Result<String> {
    let bytes = fs::read(path)?;
    // Older Windows builds occasionally saved source as UTF-16LE (with or
    // without a BOM). Detect that before the single-byte ISO-8859-1 fallback.
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let mut units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        // A few serialized files end with a lone low byte (typically the final
        // ASCII brace) because the final UTF-16LE NUL byte was omitted.
        if bytes[2..].len() % 2 == 1 {
            units.push(bytes[bytes.len() - 1] as u16);
        }
        return String::from_utf16(&units)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error));
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let mut units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        if bytes[2..].len() % 2 == 1 {
            units.push((bytes[bytes.len() - 1] as u16) << 8);
        }
        return String::from_utf16(&units)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error));
    }
    let nul_count = bytes.iter().filter(|byte| **byte == 0).count();
    if bytes.len() > 8 && nul_count * 4 > bytes.len() {
        let little_endian = bytes.iter().step_by(2).filter(|byte| **byte == 0).count()
            < bytes
                .iter()
                .skip(1)
                .step_by(2)
                .filter(|byte| **byte == 0)
                .count();
        let mut units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| {
                if little_endian {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        if bytes.len() % 2 == 1 {
            let last = *bytes.last().unwrap() as u16;
            units.push(if little_endian { last } else { last << 8 });
        }
        return String::from_utf16(&units)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error));
    }
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => error.into_bytes().into_iter().map(char::from).collect(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreprocessError {
    /// Source file in which the preprocessing error occurred.
    pub file: PathBuf,
    /// One-based source line associated with the error.
    pub line: usize,
    /// Human-readable diagnostic message.
    pub message: String,
}
impl std::fmt::Display for PreprocessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.file.display(), self.line, self.message)
    }
}
impl std::error::Error for PreprocessError {}

#[derive(Debug, Clone)]
pub struct Preprocessed {
    /// Source text after includes, conditionals, and object-like macros were expanded.
    pub source: String,
    /// Files visited while expanding the source, including the root file.
    pub files: Vec<PathBuf>,
}

#[derive(Default)]
pub struct Preprocessor {
    defines: HashMap<String, String>,
    include_dirs: Vec<PathBuf>,
    active_stack: Vec<PathBuf>,
    files: Vec<PathBuf>,
}
impl Preprocessor {
    /// Create an empty preprocessor with no predefined macros or include paths.
    pub fn new() -> Self {
        Self::default()
    }

    /// Define an object-like preprocessor macro.
    ///
    /// `name` is replaced by `value` outside quoted strings and comments.
    pub fn define(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.defines.insert(name.into(), value.into());
    }

    /// Add a directory searched for angle-bracket `#include` directives.
    pub fn add_include_dir(&mut self, dir: impl Into<PathBuf>) {
        self.include_dirs.push(dir.into());
    }

    /// Preprocess one Floyd source file and all of its transitive includes.
    ///
    /// The preprocessor keeps the source file list for diagnostics and audit
    /// tooling. Include cycles are rejected instead of being expanded forever.
    pub fn process_file(mut self, path: impl AsRef<Path>) -> Result<Preprocessed, PreprocessError> {
        let path = path.as_ref();
        let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let source = read_floyd_source(path).map_err(|e| PreprocessError {
            file: path.to_path_buf(),
            line: 1,
            message: format!("Datei kann nicht gelesen werden: {e}"),
        })?;
        let output = self.process_source(&canonical, &source)?;
        Ok(Preprocessed {
            source: output,
            files: self.files,
        })
    }

    fn process_source(&mut self, file: &Path, source: &str) -> Result<String, PreprocessError> {
        if self.active_stack.iter().any(|p| p == file) {
            let mut chain_parts = self
                .active_stack
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>();
            chain_parts.push(file.display().to_string());
            let chain = chain_parts.join(" -> ");
            return Err(PreprocessError {
                file: file.to_path_buf(),
                line: 1,
                message: format!("Include-Zyklus erkannt: {chain}"),
            });
        }
        self.active_stack.push(file.to_path_buf());
        if !self.files.contains(&file.to_path_buf()) {
            self.files.push(file.to_path_buf());
        }
        let mut output = String::new();
        let mut conditions: Vec<Conditional> = Vec::new();
        for (index, line) in source.lines().enumerate() {
            let line_no = index + 1;
            let trimmed = line.trim();
            let active = conditions.last().map(|c| c.active).unwrap_or(true);
            if let Some(rest) = trimmed.strip_prefix('#') {
                let mut parts = rest.splitn(2, char::is_whitespace);
                let directive = parts.next().unwrap_or("");
                let arg = parts.next().unwrap_or("").trim();
                match directive {
                    "ifdef" | "ifndef" => {
                        let name = first_word(arg);
                        if name.is_empty() {
                            return self.fail(
                                file,
                                line_no,
                                format!("#{directive} erwartet einen Namen"),
                            );
                        }
                        let test = self.defines.contains_key(name);
                        let cond = if directive == "ifdef" { test } else { !test };
                        conditions.push(Conditional {
                            parent_active: active,
                            condition: cond,
                            active: active && cond,
                            else_seen: false,
                        });
                    }
                    "else" => {
                        let Some(c) = conditions.last_mut() else {
                            return self.fail(
                                file,
                                line_no,
                                "#else ohne passendes #ifdef/#ifndef".into(),
                            );
                        };
                        if c.else_seen {
                            return self.fail(file, line_no, "doppeltes #else".into());
                        }
                        c.else_seen = true;
                        c.active = c.parent_active && !c.condition;
                    }
                    "endif" => {
                        if conditions.pop().is_none() {
                            return self.fail(
                                file,
                                line_no,
                                "#endif ohne passendes #ifdef/#ifndef".into(),
                            );
                        }
                    }
                    "define" if active => {
                        let name = first_word(arg);
                        if name.is_empty() {
                            return self.fail(file, line_no, "#define erwartet einen Namen".into());
                        }
                        let value = strip_directive_comment(arg[name.len()..].trim());
                        self.defines.insert(
                            name.to_string(),
                            if value.is_empty() {
                                "1".into()
                            } else {
                                value.into()
                            },
                        );
                    }
                    "include" if active => {
                        let Some(include_name) = parse_include(arg) else {
                            return self.fail(
                                file,
                                line_no,
                                "erwartet #include <datei> oder #include \"datei\"".into(),
                            );
                        };
                        let Some(include_path) = self.resolve_include(file, include_name) else {
                            return self.fail(
                                file,
                                line_no,
                                format!("Include-Datei '{include_name}' nicht gefunden"),
                            );
                        };
                        let canonical =
                            fs::canonicalize(&include_path).unwrap_or(include_path.clone());
                        let included =
                            read_floyd_source(&include_path).map_err(|e| PreprocessError {
                                file: include_path.clone(),
                                line: 1,
                                message: format!("Include-Datei kann nicht gelesen werden: {e}"),
                            })?;
                        let expanded = self.process_source(&canonical, &included)?;
                        output.push_str(&expanded);
                        if !expanded.ends_with('\n') {
                            output.push('\n');
                        }
                    }
                    "define" | "include" => {} // directive in inactive conditional branch
                    "" => {}
                    other => {
                        return self.fail(
                            file,
                            line_no,
                            format!("unbekannte Präprozessor-Direktive #{other}"),
                        )
                    }
                }
                output.push('\n');
            } else if active {
                output.push_str(&expand_macros(line, &self.defines));
                output.push('\n');
            } else {
                output.push('\n');
            }
        }
        if !conditions.is_empty() {
            self.active_stack.pop();
            return self.fail(
                file,
                source.lines().count().max(1),
                "nicht abgeschlossener #ifdef/#ifndef-Block (fehlendes #endif)".into(),
            );
        }
        self.active_stack.pop();
        Ok(output)
    }

    fn resolve_include(&self, current: &Path, name: &str) -> Option<PathBuf> {
        let relative = current.parent().unwrap_or(Path::new(".")).join(name);
        if relative.is_file() {
            return Some(relative);
        }
        for dir in &self.include_dirs {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }
    fn fail<T>(&self, file: &Path, line: usize, message: String) -> Result<T, PreprocessError> {
        Err(PreprocessError {
            file: file.to_path_buf(),
            line,
            message,
        })
    }
}
#[derive(Debug)]
struct Conditional {
    parent_active: bool,
    condition: bool,
    active: bool,
    else_seen: bool,
}
fn first_word(s: &str) -> &str {
    s.split_whitespace().next().unwrap_or("")
}
fn strip_directive_comment(s: &str) -> &str {
    let line = s.find("//").unwrap_or(s.len());
    let block = s.find("/*").unwrap_or(s.len());
    &s[..line.min(block)]
}
fn parse_include(s: &str) -> Option<&str> {
    if let Some(rest) = s.strip_prefix('<') {
        return rest.split_once('>').map(|(name, _)| name.trim());
    }
    if let Some(rest) = s.strip_prefix('"') {
        return rest.split_once('"').map(|(name, _)| name);
    }
    None
}

// Expand object-like macros only outside quoted strings and comments.
fn expand_macros(line: &str, defines: &HashMap<String, String>) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut quote = false;
    let mut escaped = false;
    while i < chars.len() {
        let c = chars[i];
        if quote {
            out.push(c);
            i += 1;
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quote = false;
            }
            continue;
        }
        if c == '"' {
            quote = true;
            out.push(c);
            i += 1;
            continue;
        }
        if c == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            out.extend(chars[i..].iter().copied());
            break;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            out.push_str(defines.get(&word).map(String::as_str).unwrap_or(&word));
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expands_defines_and_conditionals() {
        let dir = std::env::temp_dir().join(format!("floyd-pre-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("main.floyd");
        fs::write(&file, "#define VALUE 42\n#ifdef VALUE\nint x = VALUE;\n#else\nint y;\n#endif\nstring s = \"VALUE\";\n").unwrap();
        let result = Preprocessor::new().process_file(&file).unwrap();
        assert!(result.source.contains("int x = 42;"));
        assert!(!result.source.contains("int y;"));
        assert!(result.source.contains("\"VALUE\""));
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn includes_relative_files() {
        let dir = std::env::temp_dir().join(format!("floyd-inc-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("lib.floyd"), "int lib;\n").unwrap();
        fs::write(
            dir.join("main.floyd"),
            "#include <lib.floyd>\nvoid main() {}\n",
        )
        .unwrap();
        let result = Preprocessor::new()
            .process_file(dir.join("main.floyd"))
            .unwrap();
        assert!(result.source.contains("int lib;"));
        assert_eq!(result.files.len(), 2);
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn detects_include_cycles() {
        let dir = std::env::temp_dir().join(format!("floyd-cycle-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.floyd"), "#include <b.floyd>\n").unwrap();
        fs::write(dir.join("b.floyd"), "#include <a.floyd>\n").unwrap();
        assert!(Preprocessor::new()
            .process_file(dir.join("a.floyd"))
            .unwrap_err()
            .message
            .contains("Zyklus"));
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn reads_odd_length_utf16le_with_truncated_final_zero_byte() {
        let dir = std::env::temp_dir().join(format!("floyd-utf16-odd-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("verbtest.floyd");
        let mut bytes = "void main(){}"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        bytes.pop(); // truncated final UTF-16LE high/zero byte
        fs::write(&file, bytes).unwrap();
        assert_eq!(read_floyd_source(&file).unwrap(), "void main(){}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_iso_8859_1_source_and_includes() {
        let dir = std::env::temp_dir().join(format!("floyd-latin1-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let include = dir.join("text.floyd");
        let main = dir.join("main.floyd");
        fs::write(&include, b"string titel = \"Gr\xfc\xdfe\";\n").unwrap();
        fs::write(
            &main,
            b"#include \"text.floyd\"\nvoid main(){ write(titel); }\n",
        )
        .unwrap();
        let result = Preprocessor::new().process_file(&main).unwrap();
        assert!(result.source.contains("Grüße"));
        let _ = fs::remove_dir_all(dir);
    }
}
