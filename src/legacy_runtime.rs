//! Small, deterministic execution bridge for decoded legacy code nodes.
//!
//! This intentionally covers only value-oriented Floyd code first. World
//! objects and JavaFloyd system functions are rejected explicitly until their
//! corresponding runtime services are connected.

use crate::{
    legacy_code::{CodeNode, ReferenceTables},
    runtime::{Environment, RuntimeError, RuntimeType, Value},
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LegacyRuntimeError {
    Runtime(String),
    Unsupported(String),
    Return(Value),
    Break,
    Halt(i32),
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LegacyOutputEvent {
    Box(String),
    Image(i32),
    Color {
        foreground_status: String,
        background_status: String,
        foreground_text: String,
        background_text: String,
    },
}

impl std::fmt::Display for LegacyRuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Runtime(error) => write!(f, "{error}"),
            Self::Unsupported(element) => {
                write!(f, "Legacy-Codeelement nicht ausführbar: {element}")
            }
            Self::Return(_) => write!(f, "unerwartetes return"),
            Self::Break => write!(f, "break außerhalb einer Schleife"),
            Self::Halt(mode) => write!(f, "halt({mode})"),
            Self::Quit => write!(f, "Spielende"),
        }
    }
}

impl std::error::Error for LegacyRuntimeError {}

impl From<RuntimeError> for LegacyRuntimeError {
    fn from(error: RuntimeError) -> Self {
        Self::Runtime(error.to_string())
    }
}

#[derive(Debug)]
pub struct LegacyExecutor<'a> {
    pub environment: Environment,
    pub references: &'a ReferenceTables,
    pub output: String,
    pub output_events: Vec<LegacyOutputEvent>,
    pub world: LegacyWorld,
    pub input_words: Vec<String>,
    pub input_word_index: usize,
    pub key: String,
    pub menu_selection: Option<i32>,
    pub moves: i32,
    pub scores: i32,
    pub clock_time: i32,
    pub clock_day: i32,
    pub clock_rate: i32,
    pub status_line_format: i32,
    random_state: u64,
    pub parser_first: Option<u64>,
    pub parser_second: Option<u64>,
    fetch_count: i32,
    current_object: Option<u64>,
    functions: HashMap<String, FunctionEntry>,
    functions_by_id: HashMap<i32, FunctionEntry>,
    methods: HashMap<(i32, String), FunctionEntry>,
    class_bases: Vec<i32>,
    timers: Vec<LegacyTimer>,
    daemons: Vec<u64>,
}

#[derive(Debug, Clone)]
struct FunctionEntry {
    statements: Vec<CodeNode>,
    parameter_ids: Vec<i32>,
    variable_groups: [Vec<String>; 6],
}

#[derive(Debug, Clone, Default)]
pub struct LegacyWorld {
    pub objects: Vec<LegacyObject>,
    pub player: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct LegacyObject {
    pub class_id: Option<i32>,
    pub attributes: HashSet<String>,
    pub location: Option<u64>,
    pub used: bool,
    pub short_name: String,
    pub long_description: String,
    pub gender: i32,
    pub name_index: i32,
    pub visible: bool,
}

impl Default for LegacyObject {
    fn default() -> Self {
        Self {
            class_id: None,
            attributes: HashSet::new(),
            location: None,
            used: false,
            short_name: String::new(),
            long_description: String::new(),
            gender: 0,
            name_index: 0,
            visible: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyTimer {
    pub object_id: u64,
    pub remaining: i32,
}

impl<'a> LegacyExecutor<'a> {
    pub fn new(references: &'a ReferenceTables) -> Self {
        Self {
            environment: Environment::new(),
            references,
            output: String::new(),
            output_events: Vec::new(),
            world: LegacyWorld::default(),
            input_words: Vec::new(),
            input_word_index: 0,
            key: String::new(),
            menu_selection: None,
            moves: 0,
            scores: 0,
            clock_time: 0,
            clock_day: 0,
            clock_rate: 0,
            status_line_format: 0,
            random_state: 0x4d595df4d0f33173,
            parser_first: None,
            parser_second: None,
            fetch_count: 0,
            current_object: None,
            functions: HashMap::new(),
            functions_by_id: HashMap::new(),
            methods: HashMap::new(),
            class_bases: Vec::new(),
            timers: Vec::new(),
            daemons: Vec::new(),
        }
    }

    pub fn declare_variable(&mut self, id: i32, ty: RuntimeType) -> Result<(), LegacyRuntimeError> {
        let name = self.variable_name(id)?;
        self.environment.declare(name, ty)?;
        Ok(())
    }

    pub fn set_input_words(&mut self, words: Vec<String>) {
        self.input_words = words;
        self.input_word_index = 0;
    }

    pub fn set_key(&mut self, key: impl Into<String>) {
        self.key = key.into();
    }

    pub fn set_menu_selection(&mut self, selection: Option<i32>) {
        self.menu_selection = selection;
    }

    pub fn set_moves(&mut self, moves: i32) {
        self.moves = moves;
    }

    pub fn set_scores(&mut self, scores: i32) {
        self.scores = scores;
    }

    pub fn set_time(&mut self, time: i32, rate: i32) {
        self.clock_time = time;
        self.clock_rate = rate;
    }

    pub fn set_status_line_format(&mut self, format: i32) {
        self.status_line_format = format;
    }

    pub fn set_random_seed(&mut self, seed: u64) {
        self.random_state = seed;
    }

    pub fn set_parser_objects(&mut self, first: Option<u64>, second: Option<u64>) {
        self.parser_first = first;
        self.parser_second = second;
    }

    pub fn mark_used(&mut self, object_id: u64) -> Result<(), LegacyRuntimeError> {
        let object = self
            .world
            .objects
            .get_mut(object_id as usize)
            .ok_or_else(|| {
                LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
            })?;
        object.used = true;
        Ok(())
    }

    pub fn set_current_object(&mut self, object_id: Option<u64>) {
        self.current_object = object_id;
    }

    pub fn register_timer(
        &mut self,
        object_id: u64,
        start: bool,
        moves: i32,
    ) -> Result<(), LegacyRuntimeError> {
        self.require_object(object_id)?;
        self.timers.retain(|timer| timer.object_id != object_id);
        if start {
            if moves < 0 {
                return Err(LegacyRuntimeError::Runtime(
                    "Timerdauer darf nicht negativ sein".into(),
                ));
            }
            self.timers.push(LegacyTimer {
                object_id,
                remaining: moves,
            });
        }
        Ok(())
    }

    pub fn register_daemon(
        &mut self,
        object_id: u64,
        start: bool,
    ) -> Result<(), LegacyRuntimeError> {
        self.require_object(object_id)?;
        self.daemons.retain(|registered| *registered != object_id);
        if start {
            self.daemons.push(object_id);
        }
        Ok(())
    }

    pub fn run_daemons_and_timers(&mut self) -> Result<(), LegacyRuntimeError> {
        let daemons = self.daemons.clone();
        for object_id in daemons {
            self.invoke_world_callback(object_id, "daemon")?;
        }

        let mut expired = Vec::new();
        for timer in &mut self.timers {
            if timer.remaining > 0 {
                timer.remaining -= 1;
            }
            if timer.remaining == 0 {
                expired.push(timer.object_id);
            }
        }
        self.timers.retain(|timer| timer.remaining != 0);
        for object_id in expired {
            self.invoke_world_callback(object_id, "timeout")?;
        }
        Ok(())
    }

    fn require_object(&self, object_id: u64) -> Result<(), LegacyRuntimeError> {
        if self.world.objects.get(object_id as usize).is_some() {
            Ok(())
        } else {
            Err(LegacyRuntimeError::Runtime(format!(
                "unbekanntes Objekt {object_id}"
            )))
        }
    }

    fn invoke_world_callback(
        &mut self,
        object_id: u64,
        method: &str,
    ) -> Result<(), LegacyRuntimeError> {
        let class_id = self
            .world
            .objects
            .get(object_id as usize)
            .ok_or_else(|| LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}")))?
            .class_id;
        if let Some(class_id) = class_id {
            self.call_method(class_id, method, Vec::new(), Some(object_id))?;
        }
        Ok(())
    }

    /// Declare one serialized six-family variable map.
    pub fn declare_groups(&mut self, groups: &[Vec<String>; 6]) -> Result<(), LegacyRuntimeError> {
        let types = [
            RuntimeType::Int,
            RuntimeType::String,
            RuntimeType::Object,
            RuntimeType::IntArray,
            RuntimeType::StringArray,
            RuntimeType::ObjectArray,
        ];
        for (group, ty) in groups.iter().zip(types) {
            for name in group {
                if !name.starts_with('#') {
                    self.environment.declare(name, ty)?;
                }
            }
        }
        Ok(())
    }

    pub fn execute(&mut self, statements: &[CodeNode]) -> Result<(), LegacyRuntimeError> {
        for statement in statements {
            match self.execute_node(statement)? {
                Control::Continue => {}
                Control::Return(value) => return Err(LegacyRuntimeError::Return(value)),
                Control::Break => return Err(LegacyRuntimeError::Break),
            }
        }
        Ok(())
    }

    /// Execute a decoded function body and return its optional Floyd result.
    pub fn execute_function(
        &mut self,
        statements: &[CodeNode],
    ) -> Result<Option<Value>, LegacyRuntimeError> {
        match self.execute(statements) {
            Ok(()) => Ok(None),
            Err(LegacyRuntimeError::Return(value)) => Ok(Some(value)),
            Err(error) => Err(error),
        }
    }

    pub fn execute_named_function(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, LegacyRuntimeError> {
        self.call_function(name, arguments)
    }

    pub fn register_function(&mut self, name: impl Into<String>, statements: Vec<CodeNode>) {
        self.functions.insert(
            name.into(),
            FunctionEntry {
                statements,
                parameter_ids: Vec::new(),
                variable_groups: std::array::from_fn(|_| Vec::new()),
            },
        );
    }

    pub fn register_function_with_id(
        &mut self,
        id: i32,
        name: impl Into<String>,
        statements: Vec<CodeNode>,
        parameter_ids: Vec<i32>,
    ) {
        self.register_function_with_id_and_groups(
            id,
            name,
            statements,
            parameter_ids,
            std::array::from_fn(|_| Vec::new()),
        );
    }

    pub fn register_function_with_id_and_groups(
        &mut self,
        id: i32,
        name: impl Into<String>,
        statements: Vec<CodeNode>,
        parameter_ids: Vec<i32>,
        variable_groups: [Vec<String>; 6],
    ) {
        let entry = FunctionEntry {
            statements,
            parameter_ids,
            variable_groups,
        };
        self.functions_by_id.insert(id, entry.clone());
        self.functions.insert(name.into(), entry);
    }

    pub fn register_method(
        &mut self,
        class_id: i32,
        name: impl Into<String>,
        statements: Vec<CodeNode>,
        parameter_ids: Vec<i32>,
        variable_groups: [Vec<String>; 6],
    ) {
        self.methods.insert(
            (class_id, name.into()),
            FunctionEntry {
                statements,
                parameter_ids,
                variable_groups,
            },
        );
    }

    pub fn set_class_bases(&mut self, class_bases: Vec<i32>) {
        self.class_bases = class_bases;
    }

    /// Install one stable world handle for every serialized class.
    pub fn install_class_objects(&mut self, class_names: &[String]) {
        self.world.objects.clear();
        self.world.objects.reserve(class_names.len());
        for (class_id, name) in class_names.iter().enumerate() {
            self.world.objects.push(LegacyObject {
                class_id: Some(class_id as i32),
                short_name: name.clone(),
                long_description: name.clone(),
                ..LegacyObject::default()
            });
        }
        self.world.player = class_names
            .iter()
            .position(|name| name.eq_ignore_ascii_case("player"))
            .map(|id| id as u64);
    }

    fn call_entry(
        &mut self,
        entry: FunctionEntry,
        arguments: Vec<Value>,
        receiver: Option<u64>,
    ) -> Result<Value, LegacyRuntimeError> {
        if entry.parameter_ids.len() != arguments.len() {
            return Err(LegacyRuntimeError::Runtime(format!(
                "falsche Parameteranzahl: erwartet {}, erhalten {}",
                entry.parameter_ids.len(),
                arguments.len()
            )));
        }
        let previous_object = self.current_object;
        self.current_object = receiver.or(previous_object);
        self.environment.enter_scope();
        self.declare_groups(&entry.variable_groups)?;
        for (id, value) in entry.parameter_ids.iter().zip(arguments) {
            let name = self.variable_name(*id)?;
            self.environment.assign(&name, value)?;
        }
        let result = self.execute_function(&entry.statements);
        self.environment.leave_scope()?;
        self.current_object = previous_object;
        Ok(result?.unwrap_or(Value::Void))
    }

    fn call_function(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, LegacyRuntimeError> {
        let entry =
            self.functions.get(name).cloned().ok_or_else(|| {
                LegacyRuntimeError::Runtime(format!("unbekannte Funktion {name}"))
            })?;
        self.call_entry(entry, arguments, None)
    }

    fn call_function_id(
        &mut self,
        id: i32,
        arguments: Vec<Value>,
    ) -> Result<Value, LegacyRuntimeError> {
        let entry = self
            .functions_by_id
            .get(&id)
            .cloned()
            .ok_or_else(|| LegacyRuntimeError::Runtime(format!("unbekannte Funktion F{id}")))?;
        self.call_entry(entry, arguments, self.current_object)
    }

    fn call_builtin_or_function(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, LegacyRuntimeError> {
        match name {
            "sizeof" if arguments.len() == 1 => match &arguments[0] {
                Value::IntArray(values) => Ok(Value::Int(values.len() as i32)),
                Value::StringArray(values) => Ok(Value::Int(values.len() as i32)),
                Value::ObjectArray(values) => Ok(Value::Int(values.len() as i32)),
                _ => Err(LegacyRuntimeError::Runtime(
                    "sizeof() benötigt ein Array".into(),
                )),
            },
            "random" if arguments.len() == 1 => {
                let Value::Int(range) = arguments[0] else {
                    return Err(LegacyRuntimeError::Runtime("random() benötigt int".into()));
                };
                if range <= 0 {
                    return Err(LegacyRuntimeError::Runtime(
                        "random() benötigt einen positiven Bereich".into(),
                    ));
                }
                // A local LCG keeps legacy execution reproducible when seeded.
                self.random_state = self
                    .random_state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1);
                Ok(Value::Int(
                    ((self.random_state >> 32) % range as u64) as i32,
                ))
            }
            "strLen" | "strlen" if arguments.len() == 1 => {
                let Value::String(value) = &arguments[0] else {
                    return Err(LegacyRuntimeError::Runtime(
                        "strLen() benötigt einen String".into(),
                    ));
                };
                Ok(Value::Int(value.chars().count() as i32))
            }
            "strstr" | "strrstr" if arguments.len() == 2 => {
                let Value::String(needle) = &arguments[0] else {
                    return Err(LegacyRuntimeError::Runtime(format!(
                        "{name}() benötigt zwei Strings"
                    )));
                };
                let Value::String(haystack) = &arguments[1] else {
                    return Err(LegacyRuntimeError::Runtime(format!(
                        "{name}() benötigt zwei Strings"
                    )));
                };
                let position = if name == "strstr" {
                    haystack.find(needle)
                } else {
                    haystack.rfind(needle)
                }
                .map(|index| haystack[..index].chars().count() as i32)
                .unwrap_or(-1);
                Ok(Value::Int(position))
            }
            "split" if arguments.len() == 2 => {
                let (Value::String(source), Value::String(delimiter)) =
                    (&arguments[0], &arguments[1])
                else {
                    return Err(LegacyRuntimeError::Runtime(
                        "split() erwartet zwei Strings".into(),
                    ));
                };
                let parts = if delimiter.is_empty() {
                    source
                        .chars()
                        .map(|character| character.to_string())
                        .collect()
                } else {
                    let mut parts: Vec<String> =
                        source.split(delimiter).map(str::to_owned).collect();
                    while parts.last().is_some_and(String::is_empty) {
                        parts.pop();
                    }
                    parts
                };
                Ok(Value::StringArray(parts))
            }
            "substr" if arguments.len() == 3 => {
                let (Value::String(value), Value::Int(position), Value::Int(length)) =
                    (&arguments[0], &arguments[1], &arguments[2])
                else {
                    return Err(LegacyRuntimeError::Runtime(
                        "substr() erwartet string, int, int".into(),
                    ));
                };
                let start = usize::try_from(*position).map_err(|_| {
                    LegacyRuntimeError::Runtime("substr() benötigt eine positive Position".into())
                })?;
                let length = usize::try_from(*length).map_err(|_| {
                    LegacyRuntimeError::Runtime("substr() benötigt eine positive Länge".into())
                })?;
                let result: String = value.chars().skip(start).take(length).collect();
                Ok(Value::String(result))
            }
            _ => self.call_function(name, arguments),
        }
    }

    fn call_method(
        &mut self,
        class_id: i32,
        name: &str,
        arguments: Vec<Value>,
        receiver: Option<u64>,
    ) -> Result<Value, LegacyRuntimeError> {
        let mut current = class_id;
        let mut visited = HashSet::new();
        let entry = loop {
            if !visited.insert(current) {
                return Err(LegacyRuntimeError::Runtime(format!(
                    "Zyklus in Klassenvererbung bei C{current}"
                )));
            }
            if let Some(entry) = self.methods.get(&(current, name.to_owned())).cloned() {
                break entry;
            }
            let Some(base) = self.class_bases.get(current as usize).copied() else {
                return Err(LegacyRuntimeError::Runtime(format!(
                    "unbekannte Methode {name}() der Klasse C{class_id}"
                )));
            };
            if base < 0 {
                return Err(LegacyRuntimeError::Runtime(format!(
                    "unbekannte Methode {name}() der Klasse C{class_id}"
                )));
            }
            current = base;
        };
        self.call_entry(entry, arguments, receiver)
    }

    fn variable_name(&self, id: i32) -> Result<String, LegacyRuntimeError> {
        self.references
            .resolve('V', id)
            .ok_or_else(|| LegacyRuntimeError::Runtime(format!("unbekannte Legacy-Variable V{id}")))
    }

    fn read_variable(&mut self, node: &CodeNode) -> Result<Value, LegacyRuntimeError> {
        match node {
            CodeNode::VariableRef(value) => {
                let id = Self::parse_variable_id(value)?;
                Ok(self.environment.get(&self.variable_name(id)?)?.clone())
            }
            CodeNode::DynamicVariable { variable_id, .. } => {
                let name = self.variable_name(*variable_id)?;
                Ok(self.environment.get(&name)?.clone())
            }
            CodeNode::IndexedVariable {
                position,
                index,
                variable,
            }
            | CodeNode::DynamicIndexedVariable {
                position,
                index,
                variable,
                ..
            } => {
                let id = Self::parse_variable_id(variable)?;
                let index = self.index_value(*position, index.as_deref())?;
                let name = self.variable_name(id)?;
                let value = self.environment.get(&name)?.clone();
                match value {
                    Value::IntArray(values) => values.get(index).copied().map(Value::Int),
                    Value::StringArray(values) => values.get(index).cloned().map(Value::String),
                    Value::ObjectArray(values) => values.get(index).cloned().map(Value::Object),
                    _ => None,
                }
                .ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("ungültiger Arrayzugriff {name}[{index}]"))
                })
            }
            _ => Err(LegacyRuntimeError::Runtime(
                "linke Seite ist keine einfache Variable".into(),
            )),
        }
    }

    fn assign(&mut self, target: &CodeNode, value: Value) -> Result<(), LegacyRuntimeError> {
        let id = match target {
            CodeNode::VariableRef(variable) => Self::parse_variable_id(variable)?,
            CodeNode::DynamicVariable { variable_id, .. } => *variable_id,
            CodeNode::IndexedVariable {
                position,
                index,
                variable,
            }
            | CodeNode::DynamicIndexedVariable {
                position,
                index,
                variable,
                ..
            } => {
                let id = Self::parse_variable_id(variable)?;
                let array_index = self.index_value(*position, index.as_deref())?;
                let name = self.variable_name(id)?;
                let mut array = self.environment.get(&name)?.clone();
                match (&mut array, value) {
                    (Value::IntArray(values), Value::Int(value)) => {
                        *values.get_mut(array_index).ok_or_else(|| {
                            LegacyRuntimeError::Runtime(format!(
                                "ungültiger Arrayzugriff {name}[{array_index}]"
                            ))
                        })? = value;
                    }
                    (Value::StringArray(values), Value::String(value)) => {
                        *values.get_mut(array_index).ok_or_else(|| {
                            LegacyRuntimeError::Runtime(format!(
                                "ungültiger Arrayzugriff {name}[{array_index}]"
                            ))
                        })? = value;
                    }
                    (Value::ObjectArray(values), Value::Object(value)) => {
                        *values.get_mut(array_index).ok_or_else(|| {
                            LegacyRuntimeError::Runtime(format!(
                                "ungültiger Arrayzugriff {name}[{array_index}]"
                            ))
                        })? = value;
                    }
                    _ => {
                        return Err(LegacyRuntimeError::Runtime(
                            "Arrayzuweisung hat einen inkompatiblen Typ".into(),
                        ))
                    }
                }
                return Ok(self.environment.assign(&name, array)?);
            }
            _ => {
                return Err(LegacyRuntimeError::Unsupported(
                    "Zuweisung auf komplexe Variable".into(),
                ))
            }
        };
        let name = self.variable_name(id)?;
        self.environment.assign(&name, value)?;
        Ok(())
    }

    fn parse_variable_id(value: &str) -> Result<i32, LegacyRuntimeError> {
        value
            .strip_prefix("variable ")
            .and_then(|value| value.parse::<i32>().ok())
            .ok_or_else(|| LegacyRuntimeError::Runtime(format!("ungültige Variable {value:?}")))
    }

    fn index_value(
        &mut self,
        position: i32,
        index: Option<&CodeNode>,
    ) -> Result<usize, LegacyRuntimeError> {
        let index = match index {
            Some(index) => self.eval(index)?,
            None => Value::Int(position),
        };
        let Value::Int(index) = index else {
            return Err(LegacyRuntimeError::Runtime(
                "Arrayindex ist nicht int".into(),
            ));
        };
        usize::try_from(index)
            .map_err(|_| LegacyRuntimeError::Runtime(format!("negativer Arrayindex {index}")))
    }

    fn eval(&mut self, node: &CodeNode) -> Result<Value, LegacyRuntimeError> {
        match node {
            CodeNode::Integer(value) => Ok(Value::Int(*value)),
            CodeNode::String(value) => Ok(Value::String(value.clone())),
            CodeNode::IntArray(values) => Ok(Value::IntArray(values.clone())),
            CodeNode::StringArray(values) => Ok(Value::StringArray(values.clone())),
            CodeNode::ObjectArray(values) => Ok(Value::ObjectArray(
                values
                    .iter()
                    .map(|value| (*value >= 0).then_some(*value as u64))
                    .collect(),
            )),
            CodeNode::Builtin { name, arguments } => {
                if name == "time" {
                    return Ok(Value::Int(self.clock_time));
                }
                if name == "day" {
                    return Ok(Value::Int(self.clock_day));
                }
                let values = arguments
                    .iter()
                    .map(|argument| self.eval(argument))
                    .collect::<Result<Vec<_>, _>>()?;
                self.call_builtin_or_function(name, values)
            }
            CodeNode::Object(id) => Ok(Value::Object((*id >= 0).then_some(*id as u64))),
            CodeNode::Super { base_class_id, .. } => {
                Ok(Value::Object(self.current_object.or_else(|| {
                    (*base_class_id >= 0).then_some(*base_class_id as u64)
                })))
            }
            CodeNode::VariableRef(_) => self.read_variable(node),
            CodeNode::DynamicVariable { .. } => self.read_variable(node),
            CodeNode::IndexedVariable { .. } | CodeNode::DynamicIndexedVariable { .. } => {
                self.read_variable(node)
            }
            CodeNode::InternalFunction { tag, .. }
                if matches!(tag.as_str(), "LOC" | "ROO" | "GLG" | "GSH" | "GEN" | "NAM") =>
            {
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("{tag}() ohne aktuellen Empfänger"))
                })?;
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                match tag.as_str() {
                    "LOC" | "ROO" => Ok(Value::Object(object.location)),
                    "GLG" => Ok(Value::String(object.long_description.clone())),
                    "GSH" => Ok(Value::String(object.short_name.clone())),
                    "GEN" => Ok(Value::Int(object.gender)),
                    "NAM" => Ok(Value::Int(object.name_index)),
                    _ => unreachable!(),
                }
            }
            CodeNode::Has { attribute, .. } => {
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("has() ohne aktuellen Empfänger".into())
                })?;
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                Ok(Value::Int(object.attributes.contains(attribute) as i32))
            }
            CodeNode::In { container, .. } => {
                let Value::Object(container) = self.eval(container)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "in() benötigt ein Containerobjekt".into(),
                    ));
                };
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("in() ohne aktuellen Empfänger".into())
                })?;
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                Ok(Value::Int((object.location == container) as i32))
            }
            CodeNode::ItemsCount { only_visible, .. } => {
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("items() ohne aktuellen Empfänger".into())
                })?;
                Ok(Value::Int(
                    self.world
                        .objects
                        .iter()
                        .enumerate()
                        .filter(|(id, object)| {
                            object.location == Some(object_id)
                                && self.world.player != Some(*id as u64)
                                && (!*only_visible || object.visible)
                        })
                        .count() as i32,
                ))
            }
            CodeNode::With {
                add_attributes,
                remove_attributes,
                ..
            } => {
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("with() ohne aktuellen Empfänger".into())
                })?;
                let object = self
                    .world
                    .objects
                    .get_mut(object_id as usize)
                    .ok_or_else(|| {
                        LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                    })?;
                for attribute in add_attributes {
                    object.attributes.insert(attribute.clone());
                }
                for attribute in remove_attributes {
                    object.attributes.remove(attribute);
                }
                Ok(Value::Void)
            }
            CodeNode::FirstWord => {
                self.input_word_index = 0;
                Ok(Value::Void)
            }
            CodeNode::GetWord => {
                let word = self
                    .input_words
                    .get(self.input_word_index)
                    .cloned()
                    .unwrap_or_default();
                if self.input_word_index < self.input_words.len() {
                    self.input_word_index += 1;
                }
                Ok(Value::String(word))
            }
            CodeNode::GetKey => Ok(Value::String(self.key.clone())),
            CodeNode::Box(expression) => {
                let value = self.eval(expression)?;
                let text = match value {
                    Value::Int(value) => value.to_string(),
                    Value::String(value) => value,
                    Value::Object(value) => format_value(&Value::Object(value)),
                    _ => {
                        return Err(LegacyRuntimeError::Runtime(
                            "box() akzeptiert nur int, string oder object".into(),
                        ))
                    }
                };
                self.output_events.push(LegacyOutputEvent::Box(text));
                Ok(Value::Void)
            }
            CodeNode::ShowImage(expression) => {
                let Value::Int(image) = self.eval(expression)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "showImage() benötigt int".into(),
                    ));
                };
                self.output_events.push(LegacyOutputEvent::Image(image));
                Ok(Value::Void)
            }
            CodeNode::SetColor(colors) => {
                let mut values = Vec::with_capacity(4);
                for color in colors {
                    let Value::String(color) = self.eval(color)? else {
                        return Err(LegacyRuntimeError::Runtime(
                            "setColor() benötigt vier Strings".into(),
                        ));
                    };
                    values.push(color);
                }
                let [foreground_status, background_status, foreground_text, background_text] =
                    values
                        .try_into()
                        .expect("genau vier Farben wurden evaluiert");
                self.output_events.push(LegacyOutputEvent::Color {
                    foreground_status,
                    background_status,
                    foreground_text,
                    background_text,
                });
                Ok(Value::Void)
            }
            CodeNode::AddScores(expression) => {
                let Value::Int(value) = self.eval(expression)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "addScores() benötigt int".into(),
                    ));
                };
                self.scores = self.scores.saturating_add(value);
                Ok(Value::Void)
            }
            CodeNode::SetTime { time, rate } => {
                let Value::Int(time) = self.eval(time)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "setTime() benötigt eine int-Zeit".into(),
                    ));
                };
                let Value::Int(rate) = self.eval(rate)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "setTime() benötigt eine int-Rate".into(),
                    ));
                };
                self.set_time(time, rate);
                Ok(Value::Void)
            }
            CodeNode::StatusLineFormat(expression) => {
                let Value::Int(format) = self.eval(expression)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "statusLineFormat() benötigt int".into(),
                    ));
                };
                self.status_line_format = format;
                Ok(Value::Void)
            }
            CodeNode::Moves => Ok(Value::Int(self.moves)),
            CodeNode::Scores => Ok(Value::Int(self.scores)),
            CodeNode::PluralInside => {
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("pluralInside() ohne aktuellen Empfänger".into())
                })?;
                let plural = self
                    .world
                    .objects
                    .iter()
                    .any(|object| object.location == Some(object_id) && object.gender == 4);
                Ok(Value::Int(plural as i32))
            }
            CodeNode::SystemCall { tag, argument, .. } if tag == "SLG" || tag == "SSH" => {
                let Value::String(value) = self.eval(argument)? else {
                    return Err(LegacyRuntimeError::Runtime(format!(
                        "{tag} benötigt einen String"
                    )));
                };
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("{tag} ohne aktuellen Empfänger"))
                })?;
                let object = self
                    .world
                    .objects
                    .get_mut(object_id as usize)
                    .ok_or_else(|| {
                        LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                    })?;
                if tag == "SLG" {
                    object.long_description = value;
                } else {
                    object.short_name = value;
                }
                Ok(Value::Void)
            }
            CodeNode::RegisterTimer {
                start, expression, ..
            } => {
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("Timer ohne aktuellen Empfänger".into())
                })?;
                let moves = if *start {
                    let Some(expression) = expression else {
                        return Err(LegacyRuntimeError::Runtime(
                            "startTimer() benötigt eine Zuganzahl".into(),
                        ));
                    };
                    let Value::Int(moves) = self.eval(expression)? else {
                        return Err(LegacyRuntimeError::Runtime(
                            "startTimer() benötigt int".into(),
                        ));
                    };
                    moves
                } else {
                    0
                };
                self.register_timer(object_id, *start, moves)?;
                Ok(Value::Void)
            }
            CodeNode::RegisterDaemon { start, .. } => {
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("Daemon ohne aktuellen Empfänger".into())
                })?;
                self.register_daemon(object_id, *start)?;
                Ok(Value::Void)
            }
            CodeNode::IsFirstSecond { kind, .. } => {
                let object_id = self.current_object;
                let selected = match kind {
                    1 => self.parser_first,
                    2 => self.parser_second,
                    _ => {
                        return Err(LegacyRuntimeError::Runtime(format!(
                            "ungültiger isFirst/isSecond-Typ {kind}"
                        )))
                    }
                };
                Ok(Value::Int(
                    (object_id.is_some() && object_id == selected) as i32,
                ))
            }
            CodeNode::InternalFunction { tag, .. } if tag == "USE" => {
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("used() ohne aktuellen Empfänger".into())
                })?;
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                Ok(Value::Int(object.used as i32))
            }
            CodeNode::Toggle { attribute, .. } => {
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("toggle() ohne aktuellen Empfänger".into())
                })?;
                let object = self
                    .world
                    .objects
                    .get_mut(object_id as usize)
                    .ok_or_else(|| {
                        LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                    })?;
                if !object.attributes.remove(attribute) {
                    object.attributes.insert(attribute.clone());
                }
                Ok(Value::Void)
            }
            CodeNode::Conditional {
                condition,
                when_true,
                when_false,
            } => {
                if self.eval_truthy(condition)? {
                    self.eval(when_true)
                } else {
                    self.eval(when_false)
                }
            }
            CodeNode::Operator { tag, left, right } if tag == "DOT" => self.eval_dot(left, right),
            CodeNode::Operator { tag, left, right } => self.eval_operator(tag, left, right),
            CodeNode::Substitution { value, .. } => match value {
                Some(value) => self.eval(value),
                None => Ok(Value::String(String::new())),
            },
            CodeNode::Increment { post, operand } => {
                let Value::Int(value) = self.read_variable(operand)? else {
                    return Err(LegacyRuntimeError::Runtime("INC benötigt int".into()));
                };
                let updated = value + 1;
                self.assign(operand, Value::Int(updated))?;
                Ok(Value::Int(if *post { value } else { updated }))
            }
            CodeNode::ArrayInit { .. } => {
                Err(LegacyRuntimeError::Unsupported("ARI als Ausdruck".into()))
            }
            CodeNode::Arguments { tag, arguments } if tag == "SUS" => {
                let [source, position, length] = arguments.as_slice() else {
                    return Err(LegacyRuntimeError::Runtime(
                        "substr() erwartet drei Argumente".into(),
                    ));
                };
                let Value::String(source) = self.eval(source)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "substr() benötigt einen String".into(),
                    ));
                };
                let Value::Int(position) = self.eval(position)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "substr() benötigt eine int-Position".into(),
                    ));
                };
                let Value::Int(length) = self.eval(length)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "substr() benötigt eine int-Länge".into(),
                    ));
                };
                let start = usize::try_from(position)
                    .map_err(|_| LegacyRuntimeError::Runtime("negative substr-Position".into()))?;
                let length = usize::try_from(length)
                    .map_err(|_| LegacyRuntimeError::Runtime("negative substr-Länge".into()))?;
                Ok(Value::String(
                    source.chars().skip(start).take(length).collect(),
                ))
            }
            CodeNode::Arguments { tag, arguments } if tag == "MEN" => {
                if arguments.len() != 2 {
                    return Err(LegacyRuntimeError::Runtime(
                        "menu() erwartet zwei Argumente".into(),
                    ));
                }
                let Value::Int(kind) = self.eval(&arguments[0])? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "menu() benötigt einen int-Typ".into(),
                    ));
                };
                if !(0..=1).contains(&kind) {
                    return Err(LegacyRuntimeError::Runtime(
                        "menu() erwartet den Typ 0 oder 1".into(),
                    ));
                }
                let Value::String(_) = self.eval(&arguments[1])? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "menu() benötigt einen String".into(),
                    ));
                };
                self.menu_selection
                    .ok_or_else(|| {
                        LegacyRuntimeError::Runtime(
                            "menu() benötigt eine gesetzte interaktive Auswahl".into(),
                        )
                    })
                    .map(Value::Int)
            }
            CodeNode::Arguments { tag, arguments } if tag == "SNO" || tag == "SEP" => {
                if arguments.len() != 1 {
                    return Err(LegacyRuntimeError::Runtime(format!(
                        "{tag} erwartet ein Objekt"
                    )));
                }
                let Value::Object(object_id) = self.eval(&arguments[0])? else {
                    return Err(LegacyRuntimeError::Runtime(format!(
                        "{tag} benötigt ein Objekt"
                    )));
                };
                if tag == "SEP" {
                    self.world.player = object_id;
                } else {
                    self.parser_first = object_id;
                }
                Ok(Value::Void)
            }
            CodeNode::Arguments { tag, arguments } if tag == "PNO" => {
                if arguments.len() < 2 {
                    return Err(LegacyRuntimeError::Runtime(
                        "pnoun() erwartet Kasus und Großschreibung".into(),
                    ));
                }
                let Value::Int(upper) = self.eval(&arguments[1])? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "pnoun() benötigt einen int-Großschreibungswert".into(),
                    ));
                };
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("pnoun() ohne aktuellen Empfänger".into())
                })?;
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                let mut name = object.short_name.clone();
                if upper != 0 {
                    name = name
                        .chars()
                        .next()
                        .map(|first| {
                            first.to_uppercase().collect::<String>() + &name[first.len_utf8()..]
                        })
                        .unwrap_or(name);
                }
                Ok(Value::String(name))
            }
            CodeNode::Count => Ok(Value::Int(self.fetch_count)),
            CodeNode::SystemCall { .. } | CodeNode::Arguments { .. } => {
                Err(LegacyRuntimeError::Unsupported(format!("{node:?}")))
            }
            CodeNode::Serial => Ok(Value::String("000000".into())),
            CodeNode::FunctionCall {
                name,
                parameters,
                function,
                object,
                ..
            } => {
                let arguments = parameters
                    .iter()
                    .map(|parameter| self.eval(parameter))
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some(function) = function {
                    let id = function.parse::<i32>().map_err(|_| {
                        LegacyRuntimeError::Runtime(format!(
                            "ungültige Funktionsreferenz F{function}"
                        ))
                    })?;
                    self.call_function_id(id, arguments)
                } else if let Some(object) = object {
                    let class_id = object.parse::<i32>().map_err(|_| {
                        LegacyRuntimeError::Runtime(format!("ungültige Klassenreferenz T{object}"))
                    })?;
                    self.call_method(class_id, name, arguments, self.current_object)
                } else {
                    self.call_builtin_or_function(name, arguments)
                }
            }
            _ => Err(LegacyRuntimeError::Unsupported(format!("{node:?}"))),
        }
    }

    fn eval_dot(
        &mut self,
        receiver: &CodeNode,
        member: &CodeNode,
    ) -> Result<Value, LegacyRuntimeError> {
        let Value::Object(Some(object_id)) = self.eval(receiver)? else {
            return Err(LegacyRuntimeError::Runtime(
                "DOT benötigt ein Objekt als Empfänger".into(),
            ));
        };
        let default_class_id = match receiver {
            CodeNode::Super { base_class_id, .. } => *base_class_id,
            _ => object_id as i32,
        };
        match member {
            CodeNode::Has { attribute, .. } => {
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                Ok(Value::Int(object.attributes.contains(attribute) as i32))
            }
            CodeNode::InternalFunction { tag, .. }
                if matches!(tag.as_str(), "LOC" | "ROO" | "GLG" | "GSH" | "GEN" | "NAM") =>
            {
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                match tag.as_str() {
                    "LOC" | "ROO" => Ok(Value::Object(object.location)),
                    "GLG" => Ok(Value::String(object.long_description.clone())),
                    "GSH" => Ok(Value::String(object.short_name.clone())),
                    "GEN" => Ok(Value::Int(object.gender)),
                    "NAM" => Ok(Value::Int(object.name_index)),
                    _ => unreachable!(),
                }
            }
            CodeNode::FunctionCall {
                name, parameters, ..
            } if name == "goto" && !parameters.is_empty() => {
                let Value::Object(Some(target_id)) = self.eval(&parameters[0])? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "goto() benötigt ein Objekt".into(),
                    ));
                };
                let target = self
                    .world
                    .objects
                    .get_mut(target_id as usize)
                    .ok_or_else(|| {
                        LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {target_id}"))
                    })?;
                target.location = Some(object_id);
                Ok(Value::Void)
            }
            CodeNode::FunctionCall {
                name, parameters, ..
            } if name == "moveto" && !parameters.is_empty() => {
                let Value::Object(destination) = self.eval(&parameters[0])? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "moveto() benötigt ein Objekt".into(),
                    ));
                };
                let object = self
                    .world
                    .objects
                    .get_mut(object_id as usize)
                    .ok_or_else(|| {
                        LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                    })?;
                object.location = destination;
                Ok(Value::Void)
            }
            CodeNode::FunctionCall {
                name,
                parameters,
                function,
                object: class_reference,
                ..
            } => {
                let arguments = parameters
                    .iter()
                    .map(|parameter| self.eval(parameter))
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some(function) = function {
                    let id = function.parse::<i32>().map_err(|_| {
                        LegacyRuntimeError::Runtime(format!(
                            "ungültige Funktionsreferenz F{function}"
                        ))
                    })?;
                    self.call_function_id(id, arguments)
                } else {
                    let class_id = class_reference
                        .as_deref()
                        .and_then(|value| value.parse::<i32>().ok())
                        .unwrap_or(default_class_id);
                    self.call_method(class_id, name, arguments, Some(object_id))
                }
            }
            _ => Err(LegacyRuntimeError::Unsupported(format!(
                "DOT-Mitglied {member:?}"
            ))),
        }
    }

    fn truthy(&self, value: &Value) -> Result<bool, LegacyRuntimeError> {
        match value {
            Value::Int(value) => Ok(*value != 0),
            Value::Object(value) => Ok(value.is_some()),
            _ => Err(LegacyRuntimeError::Runtime(
                "Bedingung ist nicht int".into(),
            )),
        }
    }

    fn eval_truthy(&mut self, node: &CodeNode) -> Result<bool, LegacyRuntimeError> {
        let value = self.eval(node)?;
        self.truthy(&value)
    }

    fn eval_operator(
        &mut self,
        tag: &str,
        left: &CodeNode,
        right: &CodeNode,
    ) -> Result<Value, LegacyRuntimeError> {
        let compound = match tag {
            "AAD" => Some("ADD"),
            "ASU" => Some("MIN"),
            "AML" => Some("MUL"),
            "ADV" => Some("DIV"),
            "AMD" => Some("MOD"),
            _ => None,
        };
        if let Some(operator) = compound {
            let current = self.read_variable(left)?;
            let operand = self.eval(right)?;
            let result = self.eval_operator_values(operator, current, operand)?;
            self.assign(left, result.clone())?;
            return Ok(result);
        }
        if matches!(tag, "BWA" | "BWO" | "XOR" | "LSH" | "RSH") {
            let left_value = self.eval(left)?;
            let right_value = self.eval(right)?;
            let Value::Int(left_value) = left_value else {
                return Err(LegacyRuntimeError::Runtime(format!("{tag} benötigt int")));
            };
            let Value::Int(right_value) = right_value else {
                return Err(LegacyRuntimeError::Runtime(format!("{tag} benötigt int")));
            };
            return match tag {
                "BWA" => Ok(Value::Int(left_value & right_value)),
                "BWO" => Ok(Value::Int(left_value | right_value)),
                "XOR" => Ok(Value::Int(left_value ^ right_value)),
                "LSH" => Ok(Value::Int(
                    left_value.wrapping_shl((right_value & 31) as u32),
                )),
                "RSH" => Ok(Value::Int(
                    left_value.wrapping_shr((right_value & 31) as u32),
                )),
                _ => unreachable!(),
            };
        }
        if let Some(post) = tag
            .strip_prefix("DEC(post=")
            .and_then(|value| value.strip_suffix(')'))
        {
            let post = post == "true";
            let Value::Int(value) = self.read_variable(left)? else {
                return Err(LegacyRuntimeError::Runtime("DEC benötigt int".into()));
            };
            let updated = value - 1;
            self.assign(left, Value::Int(updated))?;
            return Ok(Value::Int(if post { value } else { updated }));
        }
        if tag == "GSH" {
            let object_id = self.current_object.ok_or_else(|| {
                LegacyRuntimeError::Runtime("getShort() ohne aktuellen Empfänger".into())
            })?;
            let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
            })?;
            return Ok(Value::String(object.short_name.clone()));
        }
        if tag == "MOV" {
            if matches!(right, CodeNode::InternalFunction { tag, .. } if tag == "MOV") {
                let Value::Object(destination) = self.eval(left)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "moveto() benötigt ein Zielobjekt".into(),
                    ));
                };
                let object_id = self.current_object.ok_or_else(|| {
                    LegacyRuntimeError::Runtime("moveto() ohne aktuellen Empfänger".into())
                })?;
                let object = self
                    .world
                    .objects
                    .get_mut(object_id as usize)
                    .ok_or_else(|| {
                        LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                    })?;
                object.location = destination;
                return Ok(Value::Void);
            }
            let Value::Object(Some(source_id)) = self.eval(left)? else {
                return Err(LegacyRuntimeError::Runtime(
                    "moveto() benötigt ein Quellobjekt".into(),
                ));
            };
            let Value::Object(destination) = self.eval(right)? else {
                return Err(LegacyRuntimeError::Runtime(
                    "moveto() benötigt ein Zielobjekt".into(),
                ));
            };
            let source = self
                .world
                .objects
                .get_mut(source_id as usize)
                .ok_or_else(|| {
                    LegacyRuntimeError::Runtime(format!("unbekanntes Objekt {source_id}"))
                })?;
            source.location = destination;
            return Ok(Value::Void);
        }
        let left = self.eval(left)?;
        if tag == "LAN" && !self.truthy(&left)? {
            return Ok(Value::Int(0));
        }
        if tag == "LOR" && self.truthy(&left)? {
            return Ok(Value::Int(1));
        }
        let right = self.eval(right)?;
        self.eval_operator_values(tag, left, right)
    }

    fn eval_operator_values(
        &self,
        tag: &str,
        left: Value,
        right: Value,
    ) -> Result<Value, LegacyRuntimeError> {
        match (tag, left, right) {
            ("ADD", Value::Int(left), Value::Int(right)) => Ok(Value::Int(left + right)),
            ("ADD", Value::String(left), Value::String(right)) => Ok(Value::String(left + &right)),
            ("MIN", Value::Int(left), Value::Int(right)) => Ok(Value::Int(left - right)),
            ("MUL", Value::Int(left), Value::Int(right)) => Ok(Value::Int(left * right)),
            ("DIV", Value::Int(left), Value::Int(right)) => Ok(Value::Int(left / right)),
            ("MOD", Value::Int(left), Value::Int(right)) => Ok(Value::Int(left % right)),
            ("EQU", left, right) => Ok(Value::Int((left == right) as i32)),
            ("NEQ", left, right) => Ok(Value::Int((left != right) as i32)),
            ("LTH", Value::Int(left), Value::Int(right)) => Ok(Value::Int((left < right) as i32)),
            ("LEQ", Value::Int(left), Value::Int(right)) => Ok(Value::Int((left <= right) as i32)),
            ("GTH", Value::Int(left), Value::Int(right)) => Ok(Value::Int((left > right) as i32)),
            ("GEQ", Value::Int(left), Value::Int(right)) => Ok(Value::Int((left >= right) as i32)),
            ("LAN", left, right) => Ok(Value::Int(
                (self.truthy(&left)? && self.truthy(&right)?) as i32,
            )),
            ("LOR", left, right) => Ok(Value::Int(
                (self.truthy(&left)? || self.truthy(&right)?) as i32,
            )),
            ("NOT", Value::Int(value), _) => Ok(Value::Int((value == 0) as i32)),
            ("NEG", Value::Int(value), _) => Ok(Value::Int(-value)),
            (tag, _, _) => Err(LegacyRuntimeError::Unsupported(tag.into())),
        }
    }

    fn execute_node(&mut self, node: &CodeNode) -> Result<Control, LegacyRuntimeError> {
        match node {
            CodeNode::Assign { left, right } => {
                let value = self.eval(right)?;
                self.assign(left, value)?;
            }
            CodeNode::ArrayInit { variable, size } => {
                let Value::Int(size) = self.eval(size)? else {
                    return Err(LegacyRuntimeError::Runtime(
                        "Arraygröße ist nicht int".into(),
                    ));
                };
                let size = usize::try_from(size).map_err(|_| {
                    LegacyRuntimeError::Runtime(format!("negative Arraygröße {size}"))
                })?;
                let existing = self.read_variable(variable)?;
                let value = match existing {
                    Value::IntArray(_) => Value::IntArray(vec![0; size]),
                    Value::StringArray(_) => Value::StringArray(vec![String::new(); size]),
                    Value::ObjectArray(_) => Value::ObjectArray(vec![None; size]),
                    _ => {
                        return Err(LegacyRuntimeError::Runtime(
                            "ARI benötigt eine Arrayvariable".into(),
                        ))
                    }
                };
                self.assign(variable, value)?;
            }
            CodeNode::Write(value) => {
                let value = self.eval(value)?;
                self.output.push_str(&format_value(&value));
            }
            CodeNode::If {
                condition,
                then_body,
                else_body,
            } => {
                let body = if self.eval_truthy(condition)? {
                    Some(then_body)
                } else {
                    else_body.as_ref()
                };
                if let Some(body) = body {
                    return self.execute_block(body);
                }
            }
            CodeNode::Switch {
                condition,
                cases,
                default,
            } => {
                let value = self.eval(condition)?;
                let mut selected = None;
                for case in cases {
                    if let Some(case_value) = &case.value {
                        if self.eval(case_value)? == value {
                            selected = Some(&case.body);
                            break;
                        }
                    }
                }
                let body = selected.or_else(|| default.as_ref().map(|case| &case.body));
                if let Some(body) = body {
                    match self.execute_block(body)? {
                        // break terminates the switch, just as in JavaFloyd.
                        Control::Break | Control::Continue => {}
                        control => return Ok(control),
                    }
                }
            }
            CodeNode::Fetch {
                variable,
                condition,
                scope,
                body,
                empty_body,
            } => {
                let scope = self.eval(scope)?;
                let scope = match scope {
                    Value::Object(scope) => scope,
                    _ => {
                        return Err(LegacyRuntimeError::Runtime(
                            "fetch scope benötigt ein Objekt".into(),
                        ))
                    }
                };
                let candidates: Vec<u64> = self
                    .world
                    .objects
                    .iter()
                    .enumerate()
                    .filter_map(|(id, object)| {
                        (scope.is_none() || object.location == scope).then_some(id as u64)
                    })
                    .collect();
                self.fetch_count = 0;
                for object_id in candidates {
                    self.assign(variable, Value::Object(Some(object_id)))?;
                    if self.eval_truthy(condition)? {
                        self.fetch_count += 1;
                        match self.execute_block(body)? {
                            Control::Continue => {}
                            control => return Ok(control),
                        }
                    }
                }
                if self.fetch_count == 0 {
                    return self.execute_block(empty_body);
                }
            }
            CodeNode::While { condition, body } => {
                while self.eval_truthy(condition)? {
                    match self.execute_block(body)? {
                        Control::Break => break,
                        control => {
                            if !matches!(control, Control::Continue) {
                                return Ok(control);
                            }
                        }
                    }
                }
            }
            CodeNode::DoLoop { condition, body } => loop {
                match self.execute_block(body)? {
                    Control::Break => break,
                    control if !matches!(control, Control::Continue) => return Ok(control),
                    _ => {}
                }
                if !self.eval_truthy(condition)? {
                    break;
                }
            },
            CodeNode::For {
                init,
                condition,
                step,
                body,
            } => {
                self.execute_node(init)?;
                while self.eval_truthy(condition)? {
                    match self.execute_block(body)? {
                        Control::Break => break,
                        control if !matches!(control, Control::Continue) => return Ok(control),
                        _ => {}
                    }
                    self.execute_node(step)?;
                }
            }
            CodeNode::Increment { operand, .. } => {
                let value = self.read_variable(operand)?;
                let Value::Int(value) = value else {
                    return Err(LegacyRuntimeError::Runtime("INC benötigt int".into()));
                };
                self.assign(operand, Value::Int(value + 1))?;
            }
            CodeNode::Return {
                expression,
                result_variable,
            } => {
                let value = match expression {
                    Some(expression) => self.eval(expression)?,
                    None => Value::Void,
                };
                if let Some(result_variable) = result_variable {
                    self.assign(result_variable, value.clone())?;
                }
                return Ok(Control::Return(value));
            }
            CodeNode::Break => return Ok(Control::Break),
            CodeNode::Halt(mode) => return Err(LegacyRuntimeError::Halt(*mode)),
            CodeNode::Quit => return Err(LegacyRuntimeError::Quit),
            CodeNode::FirstWord => {
                self.eval(node)?;
            }
            CodeNode::GetKey
            | CodeNode::GetWord
            | CodeNode::Box(_)
            | CodeNode::SetColor(_)
            | CodeNode::ShowImage(_)
            | CodeNode::AddScores(_)
            | CodeNode::SetTime { .. }
            | CodeNode::StatusLineFormat(_)
            | CodeNode::Moves
            | CodeNode::Scores
            | CodeNode::PluralInside
            | CodeNode::With { .. }
            | CodeNode::Toggle { .. }
            | CodeNode::SystemCall { .. }
            | CodeNode::RegisterTimer { .. }
            | CodeNode::RegisterDaemon { .. }
            | CodeNode::Arguments { .. } => {
                self.eval(node)?;
            }
            _ => return Err(LegacyRuntimeError::Unsupported(format!("{node:?}"))),
        }
        Ok(Control::Continue)
    }

    fn execute_block(&mut self, block: &[CodeNode]) -> Result<Control, LegacyRuntimeError> {
        for node in block {
            let control = self.execute_node(node)?;
            if !matches!(control, Control::Continue) {
                return Ok(control);
            }
        }
        Ok(Control::Continue)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Control {
    Continue,
    Return(Value),
    Break,
}

fn format_value(value: &Value) -> String {
    match value {
        Value::Int(value) => value.to_string(),
        Value::String(value) => value.clone(),
        Value::Object(None) => "null".into(),
        Value::Object(Some(value)) => format!("object({value})"),
        Value::IntArray(values) => format!("{values:?}"),
        Value::StringArray(values) => format!("{values:?}"),
        Value::ObjectArray(values) => format!("{values:?}"),
        Value::Void => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::legacy_code::{CaseNode, CodeNode};

    fn executor() -> LegacyExecutor<'static> {
        let references = Box::leak(Box::new(ReferenceTables {
            variables: vec!["x".into(), "y".into(), "z".into()],
            classes: Vec::new(),
            functions: Vec::new(),
        }));
        let mut executor = LegacyExecutor::new(references);
        executor
            .declare_groups(&[
                vec!["x".into(), "y".into()],
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ])
            .unwrap();
        executor.declare_variable(2, RuntimeType::Int).unwrap();
        executor
    }

    #[test]
    fn executes_assignment_and_arithmetic() {
        let mut executor = executor();
        executor
            .execute(&[CodeNode::Assign {
                left: Box::new(CodeNode::VariableRef("variable 0".into())),
                right: Box::new(CodeNode::Operator {
                    tag: "ADD".into(),
                    left: Box::new(CodeNode::Integer(2)),
                    right: Box::new(CodeNode::Integer(3)),
                }),
            }])
            .unwrap();
        assert_eq!(executor.environment.get("x"), Ok(&Value::Int(5)));
    }

    #[test]
    fn executes_if_and_writes_output() {
        let mut executor = executor();
        executor
            .execute(&[CodeNode::If {
                condition: Box::new(CodeNode::Integer(1)),
                then_body: vec![CodeNode::Write(Box::new(CodeNode::String("ok".into())))],
                else_body: None,
            }])
            .unwrap();
        assert_eq!(executor.output, "ok");
    }

    #[test]
    fn executes_while_and_returns_a_value() {
        let mut executor = executor();
        executor.environment.assign("x", Value::Int(3)).unwrap();
        let result = executor
            .execute_function(&[
                CodeNode::While {
                    condition: Box::new(CodeNode::VariableRef("variable 0".into())),
                    body: vec![CodeNode::Assign {
                        left: Box::new(CodeNode::VariableRef("variable 0".into())),
                        right: Box::new(CodeNode::Operator {
                            tag: "MIN".into(),
                            left: Box::new(CodeNode::VariableRef("variable 0".into())),
                            right: Box::new(CodeNode::Integer(1)),
                        }),
                    }],
                },
                CodeNode::Return {
                    expression: Some(Box::new(CodeNode::VariableRef("variable 0".into()))),
                    result_variable: None,
                },
            ])
            .unwrap();
        assert_eq!(result, Some(Value::Int(0)));
    }

    #[test]
    fn evaluates_object_attribute_and_location_members() {
        let mut executor = executor();
        executor.world.objects.push(LegacyObject {
            class_id: None,
            attributes: ["scenery".into()].into_iter().collect(),
            location: Some(7),
            used: false,
            short_name: "Lampe".into(),
            long_description: "Eine Lampe.".into(),
            gender: 1,
            name_index: 2,
            visible: true,
        });
        let scenery = executor
            .eval(&CodeNode::Operator {
                tag: "DOT".into(),
                left: Box::new(CodeNode::Object(0)),
                right: Box::new(CodeNode::Has {
                    attribute: "scenery".into(),
                    reference: None,
                }),
            })
            .unwrap();
        assert_eq!(scenery, Value::Int(1));
        let location = executor
            .eval(&CodeNode::Operator {
                tag: "DOT".into(),
                left: Box::new(CodeNode::Object(0)),
                right: Box::new(CodeNode::InternalFunction {
                    tag: "LOC".into(),
                    reference: None,
                }),
            })
            .unwrap();
        assert_eq!(location, Value::Object(Some(7)));
        let short = executor
            .eval(&CodeNode::Operator {
                tag: "DOT".into(),
                left: Box::new(CodeNode::Object(0)),
                right: Box::new(CodeNode::InternalFunction {
                    tag: "GSH".into(),
                    reference: None,
                }),
            })
            .unwrap();
        assert_eq!(short, Value::String("Lampe".into()));
        executor.set_current_object(Some(0));
        assert_eq!(
            executor
                .eval(&CodeNode::InternalFunction {
                    tag: "GLG".into(),
                    reference: None,
                })
                .unwrap(),
            Value::String("Eine Lampe.".into())
        );
        assert_eq!(
            executor
                .eval(&CodeNode::InternalFunction {
                    tag: "GEN".into(),
                    reference: None,
                })
                .unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            executor
                .eval(&CodeNode::InternalFunction {
                    tag: "NAM".into(),
                    reference: None,
                })
                .unwrap(),
            Value::Int(2)
        );
        executor.world.objects.push(LegacyObject::default());
        executor
            .eval(&CodeNode::Operator {
                tag: "DOT".into(),
                left: Box::new(CodeNode::Object(0)),
                right: Box::new(CodeNode::FunctionCall {
                    name: "goto".into(),
                    function: None,
                    object: None,
                    caller: None,
                    parameters: vec![CodeNode::Object(1)],
                }),
            })
            .unwrap();
        assert_eq!(executor.world.objects[1].location, Some(0));
    }

    #[test]
    fn calls_registered_function_in_a_new_scope() {
        let mut executor = executor();
        executor.register_function(
            "answer",
            vec![CodeNode::Return {
                expression: Some(Box::new(CodeNode::Integer(42))),
                result_variable: None,
            }],
        );
        let result = executor
            .execute_function(&[CodeNode::Write(Box::new(CodeNode::FunctionCall {
                name: "answer".into(),
                function: None,
                object: None,
                caller: None,
                parameters: Vec::new(),
            }))])
            .unwrap();
        assert_eq!(result, None);
        assert_eq!(executor.output, "42");
    }

    #[test]
    fn exposes_named_function_execution_as_runtime_entrypoint() {
        let mut executor = executor();
        executor.register_function(
            "main",
            vec![CodeNode::Write(Box::new(CodeNode::String("start".into())))],
        );
        executor.execute_named_function("main", Vec::new()).unwrap();
        assert_eq!(executor.output, "start");
    }

    #[test]
    fn installs_serialized_classes_as_stable_world_objects() {
        let mut executor = executor();
        executor.install_class_objects(&["room".into(), "player".into()]);
        assert_eq!(executor.world.objects.len(), 2);
        assert_eq!(executor.world.objects[0].class_id, Some(0));
        assert_eq!(executor.world.objects[1].short_name, "player");
        assert_eq!(executor.world.player, Some(1));
    }

    #[test]
    fn evaluates_moves_scores_and_plural_inside_system_functions() {
        let mut executor = executor();
        executor.set_moves(12);
        executor.set_scores(7);
        assert_eq!(executor.eval(&CodeNode::Moves).unwrap(), Value::Int(12));
        assert_eq!(executor.eval(&CodeNode::Scores).unwrap(), Value::Int(7));

        executor.world.objects = vec![
            LegacyObject::default(),
            LegacyObject {
                location: Some(0),
                gender: 4,
                ..LegacyObject::default()
            },
        ];
        executor.set_current_object(Some(0));
        assert_eq!(
            executor.eval(&CodeNode::PluralInside).unwrap(),
            Value::Int(1)
        );
    }

    #[test]
    fn updates_score_clock_and_status_system_state() {
        let mut executor = executor();
        executor
            .execute(&[
                CodeNode::AddScores(Box::new(CodeNode::Integer(5))),
                CodeNode::SetTime {
                    time: Box::new(CodeNode::Integer(480)),
                    rate: Box::new(CodeNode::Integer(15)),
                },
                CodeNode::StatusLineFormat(Box::new(CodeNode::Integer(3))),
            ])
            .unwrap();
        assert_eq!(executor.scores, 5);
        assert_eq!(executor.clock_time, 480);
        assert_eq!(executor.clock_rate, 15);
        assert_eq!(executor.status_line_format, 3);
    }

    #[test]
    fn records_frontend_output_events_without_faking_a_ui() {
        let mut executor = executor();
        executor
            .execute(&[
                CodeNode::Box(Box::new(CodeNode::String("Hinweis".into()))),
                CodeNode::ShowImage(Box::new(CodeNode::Integer(4))),
                CodeNode::SetColor([
                    Box::new(CodeNode::String("weiß".into())),
                    Box::new(CodeNode::String("schwarz".into())),
                    Box::new(CodeNode::String("gelb".into())),
                    Box::new(CodeNode::String("blau".into())),
                ]),
            ])
            .unwrap();
        assert_eq!(
            executor.output_events,
            vec![
                LegacyOutputEvent::Box("Hinweis".into()),
                LegacyOutputEvent::Image(4),
                LegacyOutputEvent::Color {
                    foreground_status: "weiß".into(),
                    background_status: "schwarz".into(),
                    foreground_text: "gelb".into(),
                    background_text: "blau".into(),
                },
            ]
        );
    }

    #[test]
    fn evaluates_serialized_array_values_and_builtin_tags() {
        let mut executor = executor();
        executor.set_time(123, 1);
        assert_eq!(
            executor.eval(&CodeNode::IntArray(vec![1, 2, 3])).unwrap(),
            Value::IntArray(vec![1, 2, 3])
        );
        assert_eq!(
            executor
                .eval(&CodeNode::StringArray(vec!["a".into(), "b".into()]))
                .unwrap(),
            Value::StringArray(vec!["a".into(), "b".into()])
        );
        assert_eq!(
            executor
                .eval(&CodeNode::Builtin {
                    name: "time".into(),
                    arguments: Vec::new(),
                })
                .unwrap(),
            Value::Int(123)
        );
        assert_eq!(
            executor
                .eval(&CodeNode::Builtin {
                    name: "strLen".into(),
                    arguments: vec![CodeNode::String("abc".into())],
                })
                .unwrap(),
            Value::Int(3)
        );
    }

    #[test]
    fn binds_function_parameters_by_legacy_variable_id() {
        let mut executor = executor();
        executor.register_function_with_id_and_groups(
            4,
            "identity",
            vec![CodeNode::Return {
                expression: Some(Box::new(CodeNode::VariableRef("variable 1".into()))),
                result_variable: None,
            }],
            vec![1],
            [
                vec!["x".into(), "y".into()],
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ],
        );
        let result = executor
            .eval(&CodeNode::FunctionCall {
                name: "identity".into(),
                function: Some("4".into()),
                object: None,
                caller: None,
                parameters: vec![CodeNode::Integer(9)],
            })
            .unwrap();
        assert_eq!(result, Value::Int(9));
    }

    #[test]
    fn resolves_method_by_serialized_class_reference() {
        let mut executor = executor();
        executor.register_method(
            3,
            "answer",
            vec![CodeNode::Return {
                expression: Some(Box::new(CodeNode::Integer(7))),
                result_variable: None,
            }],
            Vec::new(),
            std::array::from_fn(|_| Vec::new()),
        );
        let result = executor
            .eval(&CodeNode::FunctionCall {
                name: "answer".into(),
                function: None,
                object: Some("3".into()),
                caller: None,
                parameters: Vec::new(),
            })
            .unwrap();
        assert_eq!(result, Value::Int(7));
    }

    #[test]
    fn resolves_inherited_methods_through_class_bases() {
        let mut executor = executor();
        executor.set_class_bases(vec![-1, 0]);
        executor.register_method(
            0,
            "answer",
            vec![CodeNode::Return {
                expression: Some(Box::new(CodeNode::Integer(8))),
                result_variable: None,
            }],
            Vec::new(),
            std::array::from_fn(|_| Vec::new()),
        );
        let result = executor
            .eval(&CodeNode::FunctionCall {
                name: "answer".into(),
                function: None,
                object: Some("1".into()),
                caller: None,
                parameters: Vec::new(),
            })
            .unwrap();
        assert_eq!(result, Value::Int(8));
    }

    #[test]
    fn reads_and_writes_legacy_array_indices() {
        let references = Box::leak(Box::new(ReferenceTables {
            variables: vec!["x".into(), "numbers".into()],
            classes: Vec::new(),
            functions: Vec::new(),
        }));
        let mut executor = LegacyExecutor::new(references);
        executor
            .declare_groups(&[
                vec!["x".into()],
                Vec::new(),
                Vec::new(),
                vec!["numbers".into()],
                Vec::new(),
                Vec::new(),
            ])
            .unwrap();
        executor
            .execute(&[CodeNode::ArrayInit {
                variable: Box::new(CodeNode::VariableRef("variable 1".into())),
                size: Box::new(CodeNode::Integer(3)),
            }])
            .unwrap();
        executor
            .assign(
                &CodeNode::IndexedVariable {
                    position: 1,
                    index: None,
                    variable: "variable 1".into(),
                },
                Value::Int(42),
            )
            .unwrap();
        assert_eq!(
            executor
                .eval(&CodeNode::IndexedVariable {
                    position: 1,
                    index: None,
                    variable: "variable 1".into(),
                })
                .unwrap(),
            Value::Int(42)
        );
    }

    #[test]
    fn handles_input_word_system_functions() {
        let mut executor = executor();
        executor.set_input_words(vec!["nimm".into(), "schlüssel".into()]);
        assert_eq!(
            executor.eval(&CodeNode::GetWord).unwrap(),
            Value::String("nimm".into())
        );
        executor.eval(&CodeNode::FirstWord).unwrap();
        assert_eq!(
            executor.eval(&CodeNode::GetWord).unwrap(),
            Value::String("nimm".into())
        );
        executor.set_key("j");
        assert_eq!(
            executor.eval(&CodeNode::GetKey).unwrap(),
            Value::String("j".into())
        );
    }

    #[test]
    fn executes_object_attribute_and_description_system_calls() {
        let mut executor = executor();
        executor.world.objects.push(LegacyObject::default());
        executor.set_current_object(Some(0));

        executor
            .execute(&[
                CodeNode::SystemCall {
                    tag: "SSH".into(),
                    argument: Box::new(CodeNode::String("Lampe".into())),
                    reference: None,
                },
                CodeNode::SystemCall {
                    tag: "SLG".into(),
                    argument: Box::new(CodeNode::String("Eine Lampe.".into())),
                    reference: None,
                },
                CodeNode::With {
                    add_attributes: vec!["lit".into()],
                    remove_attributes: Vec::new(),
                    reference: None,
                },
                CodeNode::Toggle {
                    attribute: "lit".into(),
                    reference: None,
                },
            ])
            .unwrap();

        let object = &executor.world.objects[0];
        assert_eq!(object.short_name, "Lampe");
        assert_eq!(object.long_description, "Eine Lampe.");
        assert!(!object.attributes.contains("lit"));
    }

    #[test]
    fn evaluates_deterministic_builtin_functions() {
        let mut executor = executor();
        executor.set_random_seed(1);
        let random = executor
            .eval(&CodeNode::FunctionCall {
                name: "random".into(),
                function: None,
                object: None,
                caller: None,
                parameters: vec![CodeNode::Integer(10)],
            })
            .unwrap();
        assert!(matches!(random, Value::Int(value) if (0..10).contains(&value)));

        let length = executor
            .eval(&CodeNode::FunctionCall {
                name: "strLen".into(),
                function: None,
                object: None,
                caller: None,
                parameters: vec![CodeNode::String("äbc".into())],
            })
            .unwrap();
        assert_eq!(length, Value::Int(3));

        let substring = executor
            .eval(&CodeNode::FunctionCall {
                name: "substr".into(),
                function: None,
                object: None,
                caller: None,
                parameters: vec![
                    CodeNode::String("abcdef".into()),
                    CodeNode::Integer(2),
                    CodeNode::Integer(3),
                ],
            })
            .unwrap();
        assert_eq!(substring, Value::String("cde".into()));

        assert_eq!(
            executor
                .eval(&CodeNode::FunctionCall {
                    name: "strstr".into(),
                    function: None,
                    object: None,
                    caller: None,
                    parameters: vec![
                        CodeNode::String("na".into()),
                        CodeNode::String("Ananas".into()),
                    ],
                })
                .unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            executor
                .eval(&CodeNode::FunctionCall {
                    name: "strrstr".into(),
                    function: None,
                    object: None,
                    caller: None,
                    parameters: vec![
                        CodeNode::String("na".into()),
                        CodeNode::String("Ananas".into()),
                    ],
                })
                .unwrap(),
            Value::Int(3)
        );
        assert_eq!(
            executor
                .eval(&CodeNode::FunctionCall {
                    name: "split".into(),
                    function: None,
                    object: None,
                    caller: None,
                    parameters: vec![
                        CodeNode::String("eins zwei ".into()),
                        CodeNode::String(" ".into()),
                    ],
                })
                .unwrap(),
            Value::StringArray(vec!["eins".into(), "zwei".into()])
        );
    }

    #[test]
    fn executes_switch_and_fetch_blocks() {
        let references = Box::leak(Box::new(ReferenceTables {
            variables: vec!["item".into(), "x".into()],
            classes: Vec::new(),
            functions: Vec::new(),
        }));
        let mut executor = LegacyExecutor::new(references);
        executor
            .declare_groups(&[
                vec!["x".into()],
                Vec::new(),
                vec!["item".into()],
                Vec::new(),
                Vec::new(),
                Vec::new(),
            ])
            .unwrap();
        executor.world.objects = vec![
            LegacyObject::default(),
            LegacyObject {
                location: Some(0),
                ..LegacyObject::default()
            },
            LegacyObject {
                location: Some(0),
                ..LegacyObject::default()
            },
        ];
        executor
            .execute(&[CodeNode::Fetch {
                variable: Box::new(CodeNode::VariableRef("variable 0".into())),
                condition: Box::new(CodeNode::Integer(1)),
                scope: Box::new(CodeNode::Object(0)),
                body: vec![CodeNode::Increment {
                    post: true,
                    operand: Box::new(CodeNode::VariableRef("variable 1".into())),
                }],
                empty_body: vec![CodeNode::Assign {
                    left: Box::new(CodeNode::VariableRef("variable 1".into())),
                    right: Box::new(CodeNode::Integer(-1)),
                }],
            }])
            .unwrap();
        assert_eq!(executor.environment.get("x"), Ok(&Value::Int(2)));
        assert_eq!(executor.eval(&CodeNode::Count).unwrap(), Value::Int(2));

        executor
            .execute(&[CodeNode::Switch {
                condition: Box::new(CodeNode::Integer(2)),
                cases: vec![CaseNode {
                    value: Some(Box::new(CodeNode::Integer(2))),
                    body: vec![CodeNode::Assign {
                        left: Box::new(CodeNode::VariableRef("variable 1".into())),
                        right: Box::new(CodeNode::Integer(9)),
                    }],
                }],
                default: None,
            }])
            .unwrap();
        assert_eq!(executor.environment.get("x"), Ok(&Value::Int(9)));
    }

    #[test]
    fn distinguishes_visible_items_from_all_items() {
        let mut executor = executor();
        executor.world.objects = vec![
            LegacyObject::default(),
            LegacyObject {
                location: Some(0),
                ..LegacyObject::default()
            },
            LegacyObject {
                location: Some(0),
                visible: false,
                ..LegacyObject::default()
            },
            LegacyObject {
                location: Some(0),
                ..LegacyObject::default()
            },
        ];
        executor.world.player = Some(3);
        executor.set_current_object(Some(0));
        assert_eq!(
            executor
                .eval(&CodeNode::ItemsCount {
                    only_visible: true,
                    reference: None,
                })
                .unwrap(),
            Value::Int(1)
        );
        assert_eq!(
            executor
                .eval(&CodeNode::ItemsCount {
                    only_visible: false,
                    reference: None,
                })
                .unwrap(),
            Value::Int(2)
        );
    }

    #[test]
    fn executes_argument_system_functions_with_explicit_menu_state() {
        let mut executor = executor();
        executor.world.objects.push(LegacyObject {
            short_name: "lampe".into(),
            ..LegacyObject::default()
        });
        executor.set_current_object(Some(0));
        assert_eq!(
            executor
                .eval(&CodeNode::Arguments {
                    tag: "SUS".into(),
                    arguments: vec![
                        CodeNode::String("abcdef".into()),
                        CodeNode::Integer(1),
                        CodeNode::Integer(3),
                    ],
                })
                .unwrap(),
            Value::String("bcd".into())
        );
        assert_eq!(
            executor
                .eval(&CodeNode::Arguments {
                    tag: "PNO".into(),
                    arguments: vec![CodeNode::Integer(0), CodeNode::Integer(1)],
                })
                .unwrap(),
            Value::String("Lampe".into())
        );
        executor.set_menu_selection(Some(2));
        assert_eq!(
            executor
                .eval(&CodeNode::Arguments {
                    tag: "MEN".into(),
                    arguments: vec![CodeNode::Integer(1), CodeNode::String("Ja^Nein".into())],
                })
                .unwrap(),
            Value::Int(2)
        );
        executor
            .eval(&CodeNode::Arguments {
                tag: "SEP".into(),
                arguments: vec![CodeNode::Object(0)],
            })
            .unwrap();
        assert_eq!(executor.world.player, Some(0));
    }

    #[test]
    fn stores_legacy_return_result_variables_before_unwinding() {
        let mut executor = executor();
        let result = executor
            .execute_function(&[CodeNode::Return {
                expression: Some(Box::new(CodeNode::Integer(23))),
                result_variable: Some(Box::new(CodeNode::VariableRef("variable 0".into()))),
            }])
            .unwrap();
        assert_eq!(result, Some(Value::Int(23)));
        assert_eq!(executor.environment.get("x"), Ok(&Value::Int(23)));
    }

    #[test]
    fn evaluates_prefix_and_postfix_increment_and_decrement() {
        let mut executor = executor();
        executor
            .assign(&CodeNode::VariableRef("variable 0".into()), Value::Int(4))
            .unwrap();
        assert_eq!(
            executor
                .eval(&CodeNode::Increment {
                    post: true,
                    operand: Box::new(CodeNode::VariableRef("variable 0".into())),
                })
                .unwrap(),
            Value::Int(4)
        );
        assert_eq!(
            executor
                .eval(&CodeNode::Operator {
                    tag: "DEC(post=false)".into(),
                    left: Box::new(CodeNode::VariableRef("variable 0".into())),
                    right: Box::new(CodeNode::Integer(0)),
                })
                .unwrap(),
            Value::Int(4)
        );
        assert_eq!(executor.environment.get("x"), Ok(&Value::Int(4)));
    }

    #[test]
    fn evaluates_bitwise_shift_and_compound_operators() {
        let mut executor = executor();
        assert_eq!(
            executor
                .eval(&CodeNode::Operator {
                    tag: "BWA".into(),
                    left: Box::new(CodeNode::Integer(0b1100)),
                    right: Box::new(CodeNode::Integer(0b1010)),
                })
                .unwrap(),
            Value::Int(0b1000)
        );
        assert_eq!(
            executor
                .eval(&CodeNode::Operator {
                    tag: "XOR".into(),
                    left: Box::new(CodeNode::Integer(0b1100)),
                    right: Box::new(CodeNode::Integer(0b1010)),
                })
                .unwrap(),
            Value::Int(0b0110)
        );
        assert_eq!(
            executor
                .eval(&CodeNode::Operator {
                    tag: "LSH".into(),
                    left: Box::new(CodeNode::Integer(3)),
                    right: Box::new(CodeNode::Integer(2)),
                })
                .unwrap(),
            Value::Int(12)
        );
        executor
            .eval(&CodeNode::Operator {
                tag: "AAD".into(),
                left: Box::new(CodeNode::VariableRef("variable 0".into())),
                right: Box::new(CodeNode::Integer(6)),
            })
            .unwrap();
        assert_eq!(executor.environment.get("x"), Ok(&Value::Int(6)));
    }

    #[test]
    fn registers_daemons_and_one_shot_timers() {
        let mut executor = executor();
        executor.world.objects.push(LegacyObject {
            class_id: Some(2),
            ..LegacyObject::default()
        });
        executor.register_method(
            2,
            "timeout",
            vec![CodeNode::Write(Box::new(CodeNode::String("T".into())))],
            Vec::new(),
            std::array::from_fn(|_| Vec::new()),
        );
        executor.register_method(
            2,
            "daemon",
            vec![CodeNode::Write(Box::new(CodeNode::String("D".into())))],
            Vec::new(),
            std::array::from_fn(|_| Vec::new()),
        );
        executor.set_current_object(Some(0));
        executor
            .eval(&CodeNode::RegisterDaemon {
                start: true,
                reference: None,
            })
            .unwrap();
        executor
            .eval(&CodeNode::RegisterTimer {
                start: true,
                expression: Some(Box::new(CodeNode::Integer(2))),
                reference: None,
            })
            .unwrap();
        executor.run_daemons_and_timers().unwrap();
        assert_eq!(executor.output, "D");
        executor.run_daemons_and_timers().unwrap();
        assert_eq!(executor.output, "DDT");
        executor
            .eval(&CodeNode::RegisterDaemon {
                start: false,
                reference: None,
            })
            .unwrap();
        executor.run_daemons_and_timers().unwrap();
        assert_eq!(executor.output, "DDT");
    }
}
