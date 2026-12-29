//! Structured reader for the metadata portion of the legacy serialized model.
//!
//! The reader follows the ordering used by the original Game.restore(): global
//! variables, verbs, class declarations (variables and function headers), and
//! global function headers. Compiled statement bodies and runtime object state
//! are deliberately left opaque until their tagged element formats are mapped.

use crate::legacy_code::{ClassBody, CodeCursor, FunctionBody, ReferenceTables, ResolvedReference};
use crate::legacy_format::{parse_class_record, ClassRecord, LegacyFileKind, LegacyHeader};
use crate::legacy_runtime::LegacyExecutor;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionHeader {
    pub name: String,
    pub kind: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerbHeader {
    pub pattern: String,
    pub function_id: i32,
    pub flags: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassMetadata {
    pub class: ClassRecord,
    pub variable_groups: [Vec<String>; 6],
    pub functions: Vec<FunctionHeader>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyModelMetadata {
    pub header: LegacyHeader,
    pub global_variable_groups: [Vec<String>; 6],
    pub verbs: Vec<VerbHeader>,
    pub classes: Vec<ClassMetadata>,
    pub global_functions: Vec<FunctionHeader>,
    pub body_start_line: usize,
    pub remaining_lines: usize,
}

#[derive(Debug)]
pub struct LegacyProgram {
    pub metadata: LegacyModelMetadata,
    pub classes: Vec<ClassBody>,
    pub global_functions: Vec<FunctionBody>,
    pub references: ReferenceTables,
    pub body_cursor_position: usize,
}

impl LegacyProgram {
    /// Create an executor sharing this program's resolved reference tables.
    pub fn executor(&self) -> LegacyExecutor<'_> {
        let mut executor = LegacyExecutor::new(&self.references);
        executor
            .declare_groups(&self.metadata.global_variable_groups)
            .expect("globale Legacy-Variablenmetadaten müssen konsistent sein");
        executor.set_class_bases(
            self.metadata
                .classes
                .iter()
                .map(|class| class.class.base_index)
                .collect(),
        );
        executor.install_class_objects(&self.references.classes);
        let mut function_id = 0;
        for (class_id, class) in self.classes.iter().enumerate() {
            for function in &class.functions {
                executor.register_method(
                    class_id as i32,
                    function.name.clone(),
                    function.statements.clone(),
                    function.parameter_ids.clone(),
                    function.variable_groups.clone(),
                );
                executor.register_function_with_id_and_groups(
                    function_id,
                    function.name.clone(),
                    function.statements.clone(),
                    function.parameter_ids.clone(),
                    function.variable_groups.clone(),
                );
                function_id += 1;
            }
        }
        for function in &self.global_functions {
            executor.register_function_with_id_and_groups(
                function_id,
                function.name.clone(),
                function.statements.clone(),
                function.parameter_ids.clone(),
                function.variable_groups.clone(),
            );
            function_id += 1;
        }
        executor
    }

    /// Execute the decoded global `main()` function.
    ///
    /// The returned executor retains output, world state and runtime variables
    /// so callers can inspect or continue the legacy execution.
    #[allow(dead_code)]
    pub fn run_main(
        &self,
    ) -> Result<LegacyExecutor<'_>, crate::legacy_runtime::LegacyRuntimeError> {
        let mut executor = self.executor();
        executor.execute_named_function("main", Vec::new())?;
        Ok(executor)
    }

    /// Parse the complete decoded `.floydc` code body, not only its metadata.
    pub fn parse(text: &str) -> Result<Self, String> {
        let metadata = LegacyModelMetadata::parse(text)?;
        let body = text
            .lines()
            .skip(metadata.body_start_line.saturating_sub(1))
            .collect::<Vec<_>>()
            .join("\n");
        let mut cursor = CodeCursor::new(&body);
        let mut classes = Vec::with_capacity(metadata.classes.len());
        for expected in &metadata.classes {
            let class = cursor.read_class_body().map_err(|error| {
                format!(
                    "Klasse {:?} konnte strukturell nicht dekodiert werden: {error}",
                    expected.class.name
                )
            })?;
            if class.name != expected.class.name {
                return Err(format!(
                    "Klassenkörper {:?}, erwartet {:?}",
                    class.name, expected.class.name
                ));
            }
            classes.push(class);
        }
        let global_count = cursor
            .read_line()?
            .parse::<usize>()
            .map_err(|error| format!("ungültige Anzahl globaler Funktionen: {error}"))?;
        if global_count != metadata.global_functions.len() {
            return Err(format!(
                "globale Funktionsanzahl {global_count}, Metadaten nennen {}",
                metadata.global_functions.len()
            ));
        }
        let mut global_functions = Vec::with_capacity(global_count);
        for _ in 0..global_count {
            global_functions.push(cursor.read_function_body()?);
        }

        let mut variables = Vec::new();
        let mut add_variables = |groups: &[Vec<String>]| {
            for group in groups {
                variables.extend(group.iter().filter(|name| !name.starts_with('#')).cloned());
            }
        };
        add_variables(&metadata.global_variable_groups);
        for class in &metadata.classes {
            add_variables(&class.variable_groups);
        }
        for class in &classes {
            for function in &class.functions {
                add_variables(&function.variable_groups);
            }
        }
        for function in &global_functions {
            add_variables(&function.variable_groups);
        }
        let references = ReferenceTables {
            variables,
            classes: metadata
                .classes
                .iter()
                .map(|class| class.class.name.clone())
                .collect(),
            functions: metadata
                .classes
                .iter()
                .flat_map(|class| class.functions.iter().map(|function| function.name.clone()))
                .chain(
                    metadata
                        .global_functions
                        .iter()
                        .map(|function| function.name.clone()),
                )
                .collect(),
        };
        Ok(Self {
            metadata,
            classes,
            global_functions,
            references,
            body_cursor_position: cursor.position(),
        })
    }

    pub fn resolved_references(&self) -> Vec<ResolvedReference> {
        let mut result = Vec::new();
        for class in &self.classes {
            for function in &class.functions {
                for id in &function.parameter_ids {
                    result.push(ResolvedReference {
                        kind: 'V',
                        id: *id,
                        name: self.references.variables.get(*id as usize).cloned(),
                    });
                }
                result.extend(self.references.resolve_nodes(&function.statements));
            }
        }
        for function in &self.global_functions {
            for id in &function.parameter_ids {
                result.push(ResolvedReference {
                    kind: 'V',
                    id: *id,
                    name: self.references.variables.get(*id as usize).cloned(),
                });
            }
            result.extend(self.references.resolve_nodes(&function.statements));
        }
        result
    }
}

struct Cursor<'a> {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    _source: &'a str,
}

impl<'a> Cursor<'a> {
    fn new(source: &'a str, line: usize) -> Self {
        Self {
            chars: source.chars().collect(),
            pos: 0,
            line,
            _source: source,
        }
    }

    fn read_char(&mut self) -> Result<char, String> {
        let ch = *self
            .chars
            .get(self.pos)
            .ok_or_else(|| "unerwartetes Dateiende".to_string())?;
        self.pos += 1;
        if ch == '\n' {
            self.line += 1;
        }
        Ok(ch)
    }

    fn read_line(&mut self) -> Result<String, String> {
        if self.pos >= self.chars.len() {
            return Err("unerwartetes Dateiende beim Lesen einer Zeile".into());
        }
        let mut out = String::new();
        loop {
            let ch = self.read_char()?;
            if ch == '\n' {
                break;
            }
            if ch != '\r' {
                out.push(ch);
            }
            if self.pos >= self.chars.len() {
                break;
            }
        }
        Ok(out)
    }

    // Read a quoted string field through its terminating quote.
    fn read_quoted_string(&mut self) -> Result<String, String> {
        let mut out = String::new();
        loop {
            let ch = self.read_char()?;
            if ch == '"' {
                return Ok(out);
            }
            out.push(ch);
        }
    }

    // Read a signed decimal field terminated by a quote.
    fn read_number(&mut self) -> Result<i32, String> {
        let mut text = String::new();
        loop {
            let ch = self.read_char()?;
            if ch == '"' {
                break;
            }
            text.push(ch);
            if text.len() > 32 {
                return Err("Zahlenfeld ist unplausibel lang".into());
            }
        }
        text.parse::<i32>()
            .map_err(|_| format!("ungültiges serialisiertes Zahlenfeld: {text:?}"))
    }

    fn line_number(&self) -> usize {
        self.line
    }
}

fn parse_count(line: String, what: &str) -> Result<usize, String> {
    let value = line
        .trim()
        .parse::<usize>()
        .map_err(|_| format!("ungültige Anzahl für {what}: {line:?}"))?;
    if value > 1_000_000 {
        return Err(format!("unplausibel große Anzahl für {what}: {value}"));
    }
    Ok(value)
}

fn read_var_map(
    cursor: &mut Cursor<'_>,
    has_runtime_values: bool,
) -> Result<[Vec<String>; 6], String> {
    let mut counts = [0usize; 6];
    for (i, count) in counts.iter_mut().enumerate() {
        *count = parse_count(cursor.read_line()?, &format!("Variablengruppe {i}"))?;
    }

    if has_runtime_values {
        // VarData.restore(): scalar values, followed by three array families.
        for _ in 0..counts[0] {
            cursor.read_number()?;
        }
        cursor.read_line()?;
        for _ in 0..counts[1] {
            cursor.read_quoted_string()?;
        }
        cursor.read_line()?;
        for _ in 0..counts[2] {
            cursor.read_number()?;
        }
        cursor.read_line()?;
        for _ in 0..counts[3] {
            let len = cursor.read_number()?;
            if len < 0 || len as usize > 1_000_000 {
                return Err(format!("ungültige Integer-Arraylänge: {len}"));
            }
            for _ in 0..len {
                cursor.read_number()?;
            }
            cursor.read_line()?;
        }
        for _ in 0..counts[4] {
            let len = cursor.read_number()?;
            if len < 0 || len as usize > 1_000_000 {
                return Err(format!("ungültige String-Arraylänge: {len}"));
            }
            for _ in 0..len {
                cursor.read_quoted_string()?;
            }
            cursor.read_line()?;
        }
        for _ in 0..counts[5] {
            let len = cursor.read_number()?;
            if len < 0 || len as usize > 1_000_000 {
                return Err(format!("ungültige Objekt-Arraylänge: {len}"));
            }
            for _ in 0..len {
                cursor.read_number()?;
            }
            cursor.read_line()?;
        }
    }

    let mut groups: [Vec<String>; 6] = std::array::from_fn(|_| Vec::new());
    for group in 0..6 {
        for _ in 0..counts[group] {
            groups[group].push(cursor.read_line()?);
        }
    }
    Ok(groups)
}

fn read_function_hull(cursor: &mut Cursor<'_>, what: &str) -> Result<Vec<FunctionHeader>, String> {
    let count = parse_count(cursor.read_line()?, what)?;
    let mut functions = Vec::with_capacity(count);
    for _ in 0..count {
        let line = cursor.read_line()?;
        let (name, kind) = line
            .rsplit_once(':')
            .ok_or_else(|| format!("ungültiger Funktionskopf: {line:?}"))?;
        let kind = kind
            .parse::<i32>()
            .map_err(|_| format!("ungültiger Funktionstyp in {line:?}"))?;
        functions.push(FunctionHeader {
            name: name.to_owned(),
            kind,
        });
    }
    Ok(functions)
}

impl LegacyModelMetadata {
    /// Parse class, function, and verb metadata from a decoded legacy model.
    pub fn parse(text: &str) -> Result<Self, String> {
        let header = LegacyHeader::parse(text)?;
        let is_save = header.kind == LegacyFileKind::Save;
        let is_game = header.kind == LegacyFileKind::Game;
        if !is_game && !is_save {
            return Err(format!(
                "nicht unterstützter JavaFloyd-Dateityp: {}",
                header.kind.as_str()
            ));
        }
        let mut cursor = Cursor::new(text, 1);
        for _ in 0..5 {
            cursor.read_line()?;
        }

        let global_variable_groups = read_var_map(&mut cursor, is_save)?;
        let verb_count = parse_count(cursor.read_line()?, "Verben")?;
        let mut verbs = Vec::with_capacity(verb_count);
        for _ in 0..verb_count {
            let pattern = cursor.read_quoted_string()?;
            let function_id = cursor.read_number()?;
            let flags = cursor.read_number()?;
            cursor.read_line()?;
            verbs.push(VerbHeader {
                pattern,
                function_id,
                flags,
            });
        }

        let mut classes = Vec::with_capacity(header.classes.len());
        for expected in &header.classes {
            let declaration = cursor.read_line()?;
            let actual = parse_class_record(
                &declaration,
                classes.len(),
                cursor.line_number().saturating_sub(1),
            )
            .ok_or_else(|| {
                format!(
                    "erwartete Klassendeklaration für {:?}, gefunden: {declaration:?}",
                    expected.name
                )
            })?;
            if actual.name != expected.name
                || actual.base_index != expected.base_index
                || actual.is_abstract != expected.is_abstract
            {
                return Err(format!(
                    "Klassenverzeichnis weicht bei Index {} ab: {:?} statt {:?}",
                    expected.index, actual, expected
                ));
            }
            let variable_groups = read_var_map(&mut cursor, is_save && !actual.is_abstract)?;
            let functions = read_function_hull(
                &mut cursor,
                &format!("Funktionen der Klasse {}", actual.name),
            )?;
            classes.push(ClassMetadata {
                class: actual,
                variable_groups,
                functions,
            });
        }

        let global_functions = read_function_hull(&mut cursor, "globale Funktionen")?;
        let body_start_line = cursor.line_number();
        let remaining_lines = text
            .lines()
            .count()
            .saturating_sub(body_start_line.saturating_sub(1));

        Ok(Self {
            header,
            global_variable_groups,
            verbs,
            classes,
            global_functions,
            body_start_line,
            remaining_lines,
        })
    }

    /// Count all global variables represented by the metadata groups.
    pub fn global_variable_count(&self) -> usize {
        self.global_variable_groups.iter().map(Vec::len).sum()
    }

    /// Count variables declared directly by one legacy class.
    pub fn class_variable_count(class: &ClassMetadata) -> usize {
        class.variable_groups.iter().map(Vec::len).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_game_metadata_sections() {
        let data = concat!(
            "1\n20200101\ngame\n10\n1\n",
            "1\n0\n0\n0\n0\n0\n",
            "global_value\n",
            "1\nhello\"0\"1\"\n",
            "root:-1!A\n",
            "0\n0\n0\n0\n0\n0\n",
            "0\n",
            "0\n",
            ""
        );
        let model = LegacyModelMetadata::parse(data).unwrap();
        assert_eq!(
            model.global_variable_groups[0],
            vec!["global_value".to_string()]
        );
        assert_eq!(model.verbs[0].pattern, "hello");
        assert_eq!(model.classes[0].class.name, "root");
        assert_eq!(model.global_functions.len(), 0);
    }

    #[test]
    fn skips_saved_global_runtime_values_before_variable_names() {
        let data = concat!(
            "1\n20200101\nsave\n10\n1\n",
            "1\n1\n1\n0\n0\n0\n",
            "5\"\nabc\"\n-1\"\n",
            "int_var\nstring_var\nobject_var\n",
            "0\n",
            "root:-1!N\n",
            "0\n0\n0\n0\n0\n0\n",
            "\n\n\n",
            "0\n",
            "0\n"
        );
        let model = LegacyModelMetadata::parse(data).unwrap();
        assert_eq!(model.global_variable_groups[0], vec!["int_var".to_string()]);
        assert_eq!(
            model.global_variable_groups[1],
            vec!["string_var".to_string()]
        );
        assert_eq!(
            model.global_variable_groups[2],
            vec!["object_var".to_string()]
        );
    }

    #[test]
    fn rejects_truncated_class_metadata() {
        let data = "1\n20200101\ngame\n10\n1\n0\n0\n0\n0\n0\n0\n0\nroot:-1!N\n";
        assert!(LegacyModelMetadata::parse(data).is_err());
    }
}
