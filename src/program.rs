//! Structured reader for the metadata portion of the serialized serialized model.
//!
//! The reader follows the ordering used by the original Game.restore(): global
//! variables, verbs, class declarations (variables and function headers), and
//! global function headers. Serialized statement bodies and runtime object state
//! are deliberately left opaque until their tagged element formats are mapped.

use crate::bytecode::{
    ClassBody, CodeCursor, CodeNode, FunctionBody, ReferenceTables, ResolvedReference,
};
use crate::floyd_runtime::{FloydRuntime, FloydRuntimeError};
use crate::serialized_format::{
    parse_class_record, ClassRecord, SerializedFileKind, SerializedHeader,
};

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
pub struct ProgramMetadata {
    pub header: SerializedHeader,
    pub global_variable_groups: [Vec<String>; 6],
    pub verbs: Vec<VerbHeader>,
    pub classes: Vec<ClassMetadata>,
    pub global_functions: Vec<FunctionHeader>,
    pub body_start_line: usize,
    pub remaining_lines: usize,
}

#[derive(Debug)]
pub struct ProgramModel {
    pub metadata: ProgramMetadata,
    pub classes: Vec<ClassBody>,
    pub global_functions: Vec<FunctionBody>,
    global_initializers: Vec<CodeNode>,
    pub references: ReferenceTables,
    pub body_cursor_position: usize,
}

impl ProgramModel {
    pub fn resolve_action(
        &self,
        input: &str,
        runtime: &mut FloydRuntime<'_>,
    ) -> Result<i32, FloydRuntimeError> {
        resolve_input_action(&self.metadata.verbs, input, runtime)
    }

    /// Create an executor sharing this program's resolved reference tables.
    pub fn executor(&self) -> FloydRuntime<'_> {
        let mut executor = FloydRuntime::new(&self.references);
        executor
            .declare_groups(&self.metadata.global_variable_groups)
            .expect("globale Serialized-Variablenmetadaten müssen konsistent sein");
        executor.set_class_bases(
            self.metadata
                .classes
                .iter()
                .map(|class| class.class.base_index)
                .collect(),
        );
        executor.install_class_objects(&self.references.classes);
        executor.install_class_descriptions(&self.classes);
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
                executor.set_method_function_id(class_id as i32, &function.name, function_id);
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
        let classes = self
            .metadata
            .classes
            .iter()
            .map(|class| &class.variable_groups)
            .collect::<Vec<_>>();
        let functions = self
            .classes
            .iter()
            .flat_map(|class| class.functions.iter())
            .chain(self.global_functions.iter())
            .map(|function| &function.variable_groups)
            .collect::<Vec<_>>();
        executor
            .configure_variable_storage(&self.metadata.global_variable_groups, &classes, &functions)
            .expect("serialisierte Speicherbelegung muss konsistent sein");
        executor
    }

    /// Start a game on a fresh executor, including any configured input.
    pub fn start(
        &self,
        executor: &mut FloydRuntime<'_>,
    ) -> Result<crate::runtime::Value, FloydRuntimeError> {
        executor.execute(&self.global_initializers)?;
        executor.initialize_world_objects(
            self.metadata
                .classes
                .iter()
                .filter(|class| !class.class.is_abstract)
                .map(|class| class.class.index),
        )?;
        executor.execute_named_function("main", Vec::new())
    }

    /// Parse the complete decoded `.floydc` code body, not only its metadata.
    pub fn parse(text: &str) -> Result<Self, String> {
        let metadata = ProgramMetadata::parse(text)?;
        let body: String = text
            .split_inclusive('\n')
            .skip(metadata.body_start_line.saturating_sub(1))
            .collect();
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
        let global_initializers = if metadata.header.kind == SerializedFileKind::Game {
            cursor.read_statement_list().map_err(|error| {
                format!("globale Initialisierung konnte nicht dekodiert werden: {error}")
            })?
        } else {
            Vec::new()
        };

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
            global_initializers,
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
        result.extend(self.references.resolve_nodes(&self.global_initializers));
        result
    }
}

/// Match the complete command shape, not just its first word. Noun slots
/// consume one or more words; resolving their objects remains a separate step.
#[cfg(test)]
fn verb_pattern_matches(pattern: &[&str], words: &[&str]) -> bool {
    !verb_pattern_captures(pattern, words).is_empty()
}

fn verb_pattern_captures(pattern: &[&str], words: &[&str]) -> Vec<Vec<(String, String)>> {
    let Some((token, tail)) = pattern.split_first() else {
        return if words.is_empty() {
            vec![vec![]]
        } else {
            vec![]
        };
    };
    if *token == "#number" {
        if !words
            .first()
            .is_some_and(|word| word.parse::<i32>().is_ok())
        {
            return vec![];
        }
        return verb_pattern_captures(tail, &words[1..])
            .into_iter()
            .map(|mut captures| {
                captures.insert(0, (token.to_string(), words[0].to_owned()));
                captures
            })
            .collect();
    }
    if token.starts_with('#') {
        let mut results = Vec::new();
        for end in 1..=words.len() {
            for mut captures in verb_pattern_captures(tail, &words[end..]) {
                captures.insert(0, (token.to_string(), words[..end].join(" ")));
                results.push(captures);
            }
        }
        return results;
    }
    if words
        .first()
        .is_some_and(|word| token.split('|').any(|alternative| alternative == *word))
    {
        verb_pattern_captures(tail, &words[1..])
    } else {
        vec![]
    }
}

fn resolve_input_action(
    verbs: &[VerbHeader],
    input: &str,
    runtime: &mut FloydRuntime<'_>,
) -> Result<i32, FloydRuntimeError> {
    runtime.clear_parser_nouns();
    let input = input.to_lowercase();
    let words = input.split_whitespace().collect::<Vec<_>>();
    let mut error = None;
    for verb in verbs {
        let pattern = verb
            .pattern
            .split('"')
            .next()
            .unwrap_or(&verb.pattern)
            .to_lowercase();
        let tokens = pattern.split_whitespace().collect::<Vec<_>>();
        if tokens.first().is_some_and(|token| token.starts_with('#')) {
            continue;
        }
        for captures in verb_pattern_captures(&tokens, &words) {
            let result = (|| {
                let mut nouns = Vec::new();
                for (slot, phrase) in &captures {
                    if slot == "#number" {
                        continue;
                    }
                    if !matches!(
                        slot.as_str(),
                        "#noun" | "#single" | "#held" | "#reachable" | "#oos"
                    ) {
                        return Err(FloydRuntimeError::Unsupported(format!(
                            "Parserplatz {slot}"
                        )));
                    }
                    nouns.push(runtime.resolve_noun_phrase(phrase, slot)?);
                }
                if nouns.len() > 2 {
                    return Err(FloydRuntimeError::Unsupported(
                        "mehr als zwei Nomenplätze".into(),
                    ));
                }
                Ok(nouns)
            })();
            match result {
                Ok(nouns) => {
                    runtime.set_parser_nouns(&nouns);
                    for (slot, phrase) in captures {
                        if slot == "#number" && runtime.environment.get("number").is_ok() {
                            runtime.environment.assign(
                                "number",
                                crate::runtime::Value::Int(
                                    phrase.parse().expect("number was validated"),
                                ),
                            )?;
                        }
                    }
                    return Ok(verb.function_id);
                }
                Err(failure) => error = Some(failure),
            }
        }
    }
    Err(error.unwrap_or_else(|| {
        FloydRuntimeError::Runtime("unbekanntes Verb oder unvollständiger Befehl".into())
    }))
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

impl ProgramMetadata {
    /// Parse class, function, and verb metadata from a decoded serialized model.
    pub fn parse(text: &str) -> Result<Self, String> {
        let header = SerializedHeader::parse(text)?;
        let is_save = header.kind == SerializedFileKind::Save;
        let is_game = header.kind == SerializedFileKind::Game;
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

    /// Count variables declared directly by one serialized class.
    pub fn class_variable_count(class: &ClassMetadata) -> usize {
        class.variable_groups.iter().map(Vec::len).sum()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn compiled_start_runs_global_then_concrete_initializer_chains_then_main() {
        let data = concat!(
            "1\n000000\ngame\n0\n3\n",
            "0\n1\n0\n0\n0\n0\ntrace\n0\n",
            "Base:-1!A\n1\n0\n0\n0\n0\n0\ncounter\n2\n@init:-1\ninit:-1\n",
            "First:0!N\n1\n0\n0\n0\n0\n0\n#\n2\n@init:-1\ninit:-1\n",
            "Second:0!N\n1\n0\n0\n0\n0\n0\n#\n1\n@init:-1\n",
            "1\nmain:-1\n",
            "Base:\n\n2\n",
            "@init:\n0\n0\n1\n0\n0\n0\nthis\n0\n2\n",
            "AADVRFV0\"ADDSVL base@\"VRFV2\"\nASSDYV1\"0\"IVL1\"\n",
            "init:\n0\n0\n1\n0\n0\n0\nthis\n0\n2\n",
            "AADVRFV0\"ADDSVL base-init@\"VRFV3\"\nAADDYV1\"1\"IVL2\"\n",
            "First:\n\n2\n",
            "@init:\n0\n0\n1\n0\n0\n0\nthis\n0\n1\nAADVRFV0\"SVL first-internal\"\n",
            "init:\n0\n0\n1\n0\n0\n0\nthis\n0\n1\nAADVRFV0\"SVL first-init\"\n",
            "Second:\n\n1\n",
            "@init:\n0\n0\n1\n0\n0\n0\nthis\n0\n1\nAADVRFV0\"SVL second-internal\"\n",
            "1\nmain:\n0\n0\n0\n0\n0\n0\n0\n3\n",
            "WRIVRFV0\"\nWRIDOTOVL1\"VRFNcounter\"\nWRIDOTOVL2\"VRFNcounter\"\n",
            "1\nASSVRFV0\"SVLglobal\"\n",
        );
        let program = ProgramModel::parse(data).unwrap();
        for _ in 0..2 {
            let mut runtime = program.executor();
            program.start(&mut runtime).unwrap();
            assert_eq!(
                runtime.output,
                concat!(
                    "global base@First first-internal base@Second second-internal",
                    " base-init@First first-init base-init@Second33",
                )
            );
        }

        let truncated = data.strip_suffix("ASSVRFV0\"SVLglobal\"\n").unwrap();
        assert!(ProgramModel::parse(truncated)
            .unwrap_err()
            .contains("globale Initialisierung"));
    }

    fn noun_test_runtime() -> FloydRuntime<'static> {
        use crate::floyd_runtime::WorldObject;
        let references = Box::leak(Box::new(ReferenceTables {
            variables: vec![],
            classes: vec![],
            functions: vec![],
        }));
        let mut runtime = FloydRuntime::new(references);
        runtime.world.objects = vec![
            WorldObject::default(),
            WorldObject {
                short_name: "Spieler".into(),
                location: Some(0),
                ..WorldObject::default()
            },
            WorldObject {
                short_name: "-rot* Lampe".into(),
                name_pattern: "-rot* Lampe,Leuchte".into(),
                gender: 1,
                location: Some(0),
                ..WorldObject::default()
            },
            WorldObject {
                short_name: "-Person".into(),
                name_pattern: "-Person,+Besucher".into(),
                gender: 1,
                location: Some(0),
                ..WorldObject::default()
            },
            WorldObject::default(),
            WorldObject {
                short_name: "Schlüssel".into(),
                location: Some(4),
                ..WorldObject::default()
            },
        ];
        runtime.world.player = Some(1);
        runtime
    }

    fn noun_test_verbs() -> Vec<VerbHeader> {
        [
            ("nimm #noun", 1),
            ("rede mit #noun", 2),
            ("gib #noun an #noun", 3),
            ("x #noun", 4),
            ("zeige #held", 5),
        ]
        .into_iter()
        .map(|(pattern, function_id)| VerbHeader {
            pattern: pattern.into(),
            function_id,
            flags: 0,
        })
        .collect()
    }

    #[test]
    fn noun_slots_keep_aliases_and_their_indexes_without_changing_primary_names() {
        let mut runtime = noun_test_runtime();
        let verbs = noun_test_verbs();
        for (command, object, index) in [
            ("rede mit Person", 3, 0),
            ("rede mit Besucher", 3, 1),
            ("rede mit dem Besucher", 3, 1),
            ("x Leuchte", 2, 1),
            ("x die rote Lampe", 2, 0),
        ] {
            assert!(
                resolve_input_action(&verbs, command, &mut runtime).is_ok(),
                "{command}"
            );
            assert_eq!(runtime.parser_first, Some(object));
            assert_eq!(runtime.parser_second, None);
            assert_eq!(runtime.world.objects[object as usize].name_index, index);
            assert!(runtime.world.objects[object as usize].used);
        }
        assert_eq!(runtime.world.objects[3].short_name, "-Person");
        assert_eq!(runtime.world.objects[3].gender, 1);
        assert_eq!(
            resolve_input_action(&verbs, "gib Leuchte an Besucher", &mut runtime).unwrap(),
            3
        );
        assert_eq!(
            (runtime.parser_first, runtime.parser_second),
            (Some(2), Some(3))
        );
        assert_eq!(runtime.world.objects[2].name_index, 1);
        assert_eq!(runtime.world.objects[3].name_index, 1);
    }

    #[test]
    fn invalid_or_remote_nouns_reject_the_whole_command_without_partial_binding() {
        let mut runtime = noun_test_runtime();
        let verbs = noun_test_verbs();
        for command in [
            "nimm Lape",
            "gib Lampe an unbekannt",
            "gib Schlüssel an Besucher",
            "rede mit unbekannte Person",
            "zeige Leuchte",
        ] {
            let locations = runtime
                .world
                .objects
                .iter()
                .map(|object| object.location)
                .collect::<Vec<_>>();
            assert!(
                resolve_input_action(&verbs, command, &mut runtime).is_err(),
                "{command}"
            );
            assert_eq!(runtime.parser_first, None, "{command}");
            assert_eq!(runtime.parser_second, None, "{command}");
            assert!(runtime.world.objects.iter().all(|object| !object.used));
            assert_eq!(
                runtime
                    .world
                    .objects
                    .iter()
                    .map(|object| object.location)
                    .collect::<Vec<_>>(),
                locations
            );
        }
        runtime.world.objects[2].location = Some(1);
        assert_eq!(
            resolve_input_action(&verbs, "zeige Leuchte", &mut runtime).unwrap(),
            5
        );
    }

    #[test]
    fn ambiguous_noun_does_not_silently_select_the_first_object() {
        let mut runtime = noun_test_runtime();
        let duplicate = runtime.world.objects[2].clone();
        runtime.world.objects.push(duplicate);
        let result = resolve_input_action(&noun_test_verbs(), "nimm Lampe", &mut runtime);
        assert!(result.unwrap_err().to_string().contains("mehrdeutig"));
        assert_eq!(runtime.parser_first, None);
    }

    #[test]
    fn noun_resolution_can_choose_later_more_specific_verb_pattern() {
        let mut runtime = noun_test_runtime();
        let verbs = vec![
            VerbHeader {
                pattern: "rede #noun".into(),
                function_id: 1,
                flags: 0,
            },
            VerbHeader {
                pattern: "rede mit #noun".into(),
                function_id: 2,
                flags: 0,
            },
        ];
        assert_eq!(
            resolve_input_action(&verbs, "rede mit Besucher", &mut runtime).unwrap(),
            2
        );
        assert_eq!(runtime.parser_first, Some(3));
    }

    #[test]
    fn verb_shapes_distinguish_look_from_examine_and_match_token_alternatives() {
        use super::verb_pattern_matches as matches;
        assert!(matches(&["x|u"], &["x"]));
        assert!(!matches(&["x|u"], &["x", "lamp"]));
        assert!(matches(&["x|u", "#noun"], &["u", "red", "lamp"]));
        assert!(!matches(&["x|u", "#noun"], &["x"]));
        assert!(matches(
            &["öffne", "#noun", "mit", "#single"],
            &["öffne", "tür", "mit", "schlüssel"]
        ));
        assert!(!matches(
            &["öffne", "#noun", "mit", "#single"],
            &["öffne", "tür"]
        ));
        assert!(matches(
            &["nimm", "#number", "#noun"],
            &["nimm", "2", "lampen"]
        ));
        assert!(!matches(
            &["nimm", "#number", "#noun"],
            &["nimm", "alle", "lampen"]
        ));
        assert!(!matches(&["n|norden"], &[]));
    }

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
        let model = ProgramMetadata::parse(data).unwrap();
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
        let model = ProgramMetadata::parse(data).unwrap();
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
        assert!(ProgramMetadata::parse(data).is_err());
    }
}
