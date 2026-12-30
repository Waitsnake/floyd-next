//! Runtime execution of decoded Floyd code and its persistent world state.
//!
//! Serialized variable IDs identify global storage, typed object-field slots,
//! or function-local slots. Active call frames supply dynamic `this` references.

use crate::{
    bytecode::{ClassBody, CodeNode, ReferenceTables},
    runtime::{Environment, RuntimeError, RuntimeType, Value},
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FloydRuntimeError {
    Runtime(String),
    Unsupported(String),
    Return(Value),
    Break,
    Halt(i32),
    Quit,
    MenuRequest { entries: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputEvent {
    Box(String),
    Image(i32),
    Color {
        foreground_status: String,
        background_status: String,
        foreground_text: String,
        background_text: String,
    },
}

impl std::fmt::Display for FloydRuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Runtime(error) => write!(f, "{error}"),
            Self::Unsupported(element) => {
                write!(f, "Serialized-Codeelement nicht ausführbar: {element}")
            }
            Self::Return(_) => write!(f, "unerwartetes return"),
            Self::Break => write!(f, "break außerhalb einer Schleife"),
            Self::Halt(mode) => write!(f, "halt({mode})"),
            Self::Quit => write!(f, "Spielende"),
            Self::MenuRequest { .. } => write!(f, "Menüauswahl erforderlich"),
        }
    }
}

impl std::error::Error for FloydRuntimeError {}

impl From<RuntimeError> for FloydRuntimeError {
    fn from(error: RuntimeError) -> Self {
        Self::Runtime(error.to_string())
    }
}

#[derive(Debug)]
pub struct FloydRuntime<'a> {
    pub environment: Environment,
    pub references: &'a ReferenceTables,
    pub output: String,
    pub output_events: Vec<OutputEvent>,
    pub world: WorldState,
    pub input_words: Vec<String>,
    pub input_word_index: usize,
    pub key: String,
    pub menu_selection: Option<i32>,
    menu_history: Vec<i32>,
    menu_cursor: usize,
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
    fetch_stack: Vec<i32>,
    current_object: Option<u64>,
    functions: HashMap<String, FunctionEntry>,
    functions_by_id: HashMap<i32, FunctionEntry>,
    methods: HashMap<(i32, String), FunctionEntry>,
    class_bases: Vec<i32>,
    timers: Vec<Timer>,
    daemons: Vec<u64>,
    pause_timer_daemons: bool,
    variable_bindings: Vec<VariableBinding>,
    class_fields: Vec<HashMap<String, FieldSlot>>,
    frames: Vec<CallFrame>,
    storage_configured: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldSlot {
    ty: RuntimeType,
    index: usize,
}

const STORAGE_TYPES: [RuntimeType; 6] = [
    RuntimeType::Int,
    RuntimeType::String,
    RuntimeType::Object,
    RuntimeType::IntArray,
    RuntimeType::StringArray,
    RuntimeType::ObjectArray,
];

#[derive(Debug, Clone)]
enum VariableBinding {
    Global(String),
    Field { class_id: i32, slot: FieldSlot },
    Local { function_id: i32, slot: FieldSlot },
}

#[derive(Debug)]
struct CallFrame {
    function_id: Option<i32>,
    receiver: Option<u64>,
    locals: HashMap<FieldSlot, Value>,
}

#[derive(Debug)]
enum VariablePlace {
    Global(String),
    Field(u64, FieldSlot),
    Local(usize, FieldSlot),
}

#[derive(Debug, Clone)]
struct FunctionEntry {
    function_id: Option<i32>,
    statements: Vec<CodeNode>,
    parameter_ids: Vec<i32>,
    variable_groups: [Vec<String>; 6],
}

#[derive(Debug, Clone, Default)]
pub struct WorldState {
    pub objects: Vec<WorldObject>,
    pub player: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct WorldObject {
    pub class_id: Option<i32>,
    pub attributes: HashSet<String>,
    pub location: Option<u64>,
    pub used: bool,
    pub short_name: String,
    /// Full setShort() pattern, including alternate names and their markers.
    pub name_pattern: String,
    pub long_description: String,
    pub gender: i32,
    pub name_index: i32,
    pub visible: bool,
    pub fields: HashMap<FieldSlot, Value>,
}

impl Default for WorldObject {
    fn default() -> Self {
        Self {
            class_id: None,
            attributes: HashSet::new(),
            location: None,
            used: false,
            short_name: String::new(),
            name_pattern: String::new(),
            long_description: String::new(),
            gender: 0,
            name_index: 0,
            visible: true,
            fields: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timer {
    pub object_id: u64,
    pub remaining: i32,
}

impl<'a> FloydRuntime<'a> {
    pub fn new(references: &'a ReferenceTables) -> Self {
        Self {
            environment: Environment::new(),
            references,
            output: String::new(),
            output_events: Vec::new(),
            world: WorldState::default(),
            input_words: Vec::new(),
            input_word_index: 0,
            key: String::new(),
            menu_selection: None,
            menu_history: Vec::new(),
            menu_cursor: 0,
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
            fetch_stack: Vec::new(),
            current_object: None,
            functions: HashMap::new(),
            functions_by_id: HashMap::new(),
            methods: HashMap::new(),
            class_bases: Vec::new(),
            timers: Vec::new(),
            daemons: Vec::new(),
            pause_timer_daemons: false,
            variable_bindings: references
                .variables
                .iter()
                .cloned()
                .map(VariableBinding::Global)
                .collect(),
            class_fields: Vec::new(),
            frames: Vec::new(),
            storage_configured: false,
        }
    }

    pub fn declare_variable(&mut self, id: i32, ty: RuntimeType) -> Result<(), FloydRuntimeError> {
        let name = self.variable_name(id)?;
        self.environment.declare(name, ty)?;
        Ok(())
    }

    pub fn set_input_words(&mut self, words: Vec<String>) {
        self.input_words = words;
        self.input_word_index = 0;
    }

    pub fn clear_parser_nouns(&mut self) {
        self.parser_first = None;
        self.parser_second = None;
        for object in &mut self.world.objects {
            object.used = false;
        }
    }

    pub fn set_parser_nouns(&mut self, nouns: &[(u64, i32)]) {
        self.clear_parser_nouns();
        self.parser_first = nouns.first().map(|(id, _)| *id);
        self.parser_second = nouns.get(1).map(|(id, _)| *id);
        for &(id, index) in nouns {
            if let Some(object) = self.world.objects.get_mut(id as usize) {
                object.name_index = index;
                object.used = true;
            }
        }
    }

    /// Resolve a complete noun phrase without mutating parser/world state.
    /// Literal verb prepositions have already been separated by the matcher.
    pub fn resolve_noun_phrase(
        &self,
        phrase: &str,
        slot: &str,
    ) -> Result<(u64, i32), FloydRuntimeError> {
        let phrase_key = normalize_noun_phrase(phrase);
        let actor = match self.environment.get("actor") {
            Ok(Value::Object(actor)) => *actor,
            _ => self.world.player,
        };
        let room = actor.map(|id| self.room_of(id)).transpose()?.flatten();
        let mut matches = Vec::new();
        let mut known = false;
        let mut in_scope = false;
        for (id, object) in self.world.objects.iter().enumerate() {
            let pattern = if object.name_pattern.is_empty() {
                &object.short_name
            } else {
                &object.name_pattern
            };
            for (index, alias) in pattern.split(',').enumerate() {
                if alias.trim().is_empty() || !noun_alias_matches(alias.trim(), &phrase_key) {
                    continue;
                }
                known = true;
                let id = id as u64;
                let reachable = slot == "#oos"
                    || Some(id) == actor
                    || (object.location.is_some() && self.room_of(id)? == room)
                    || Some(id) == room;
                if !reachable {
                    continue;
                }
                in_scope = true;
                if slot == "#held" && object.location != actor && Some(id) != actor {
                    continue;
                }
                if slot == "#reachable" && object.location == actor {
                    continue;
                }
                if slot == "#single" && short_name_gender(alias.trim()) == 4 {
                    continue;
                }
                if !matches.iter().any(|(found, _)| *found == id) {
                    matches.push((id, index as i32));
                }
            }
        }
        match matches.as_slice() {
            [noun] => Ok(*noun),
            [] => Err(FloydRuntimeError::Runtime(if !known {
                format!("unbekannter Gegenstand: {phrase}")
            } else if !in_scope {
                format!("hier nicht erreichbar: {phrase}")
            } else if slot == "#held" {
                format!("nicht im Inventar: {phrase}")
            } else {
                format!("Gegenstand passt nicht zu {slot}: {phrase}")
            })),
            _ => Err(FloydRuntimeError::Runtime(format!(
                "mehrdeutiger Gegenstand: {phrase}"
            ))),
        }
    }

    pub fn set_key(&mut self, key: impl Into<String>) {
        self.key = key.into();
    }

    pub fn set_menu_selection(&mut self, selection: Option<i32>) {
        self.menu_selection = selection;
    }

    pub fn begin_action_replay(&mut self) {
        self.menu_cursor = 0;
    }

    pub fn record_menu_selection(&mut self, selection: i32) {
        let index = self.menu_cursor.saturating_sub(1);
        if self.menu_history.len() > index {
            self.menu_history[index] = selection;
            self.menu_history.truncate(index + 1);
        } else {
            self.menu_history.push(selection);
        }
    }

    pub fn clear_action_replay(&mut self) {
        self.menu_history.clear();
        self.menu_cursor = 0;
    }

    pub fn reset_menu_replay(&mut self, depth: usize) {
        self.menu_history.truncate(depth);
        self.menu_cursor = depth;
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

    pub fn mark_used(&mut self, object_id: u64) -> Result<(), FloydRuntimeError> {
        let object = self
            .world
            .objects
            .get_mut(object_id as usize)
            .ok_or_else(|| FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}")))?;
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
    ) -> Result<(), FloydRuntimeError> {
        self.require_object(object_id)?;
        self.timers.retain(|timer| timer.object_id != object_id);
        if start {
            if moves < 0 {
                return Err(FloydRuntimeError::Runtime(
                    "Timerdauer darf nicht negativ sein".into(),
                ));
            }
            self.timers.push(Timer {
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
    ) -> Result<(), FloydRuntimeError> {
        self.require_object(object_id)?;
        self.daemons.retain(|registered| *registered != object_id);
        if start {
            self.daemons.push(object_id);
        }
        Ok(())
    }

    pub fn run_daemons_and_timers(&mut self) -> Result<(), FloydRuntimeError> {
        if self.pause_timer_daemons {
            return Ok(());
        }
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

    fn require_object(&self, object_id: u64) -> Result<(), FloydRuntimeError> {
        if self.world.objects.get(object_id as usize).is_some() {
            Ok(())
        } else {
            Err(FloydRuntimeError::Runtime(format!(
                "unbekanntes Objekt {object_id}"
            )))
        }
    }

    fn invoke_world_callback(
        &mut self,
        object_id: u64,
        method: &str,
    ) -> Result<(), FloydRuntimeError> {
        let class_id = self
            .world
            .objects
            .get(object_id as usize)
            .ok_or_else(|| FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}")))?
            .class_id;
        if let Some(class_id) = class_id {
            self.call_method(class_id, method, Vec::new(), Some(object_id))?;
        }
        Ok(())
    }

    /// Declare one serialized six-family variable map.
    pub fn declare_groups(&mut self, groups: &[Vec<String>; 6]) -> Result<(), FloydRuntimeError> {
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
                    if self.environment.get(name).is_err() {
                        self.environment.declare(name, ty)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub fn execute(&mut self, statements: &[CodeNode]) -> Result<(), FloydRuntimeError> {
        for statement in statements {
            match self.execute_node(statement)? {
                Control::Continue => {}
                Control::Return(value) => return Err(FloydRuntimeError::Return(value)),
                Control::Break => return Err(FloydRuntimeError::Break),
            }
        }
        Ok(())
    }

    /// Execute a decoded function body and return its optional Floyd result.
    pub fn execute_function(
        &mut self,
        statements: &[CodeNode],
    ) -> Result<Option<Value>, FloydRuntimeError> {
        match self.execute(statements) {
            Ok(()) => Ok(None),
            Err(FloydRuntimeError::Return(value)) => Ok(Some(value)),
            Err(error) => Err(error),
        }
    }

    pub fn execute_named_function(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, FloydRuntimeError> {
        self.call_function(name, arguments)
    }

    pub fn function_names(&self) -> Vec<String> {
        self.functions.keys().cloned().collect()
    }

    pub fn dispatch_action(&mut self, action: i32) -> Result<Value, FloydRuntimeError> {
        self.pause_timer_daemons = false;
        let player = self
            .world
            .player
            .ok_or_else(|| FloydRuntimeError::Runtime("kein Spieler gesetzt".into()))?;
        let class_id = self
            .world
            .objects
            .get(player as usize)
            .and_then(|object| object.class_id)
            .ok_or_else(|| FloydRuntimeError::Runtime("Spieler hat keine Klasse".into()))?;
        let mut handled = None;
        // Read each slot at dispatch time: halt(1/2) may clear the remaining
        // noun lists while an earlier object's method is running.
        for slot in 0..2 {
            let Some(object_id) = (if slot == 0 {
                self.parser_first
            } else {
                self.parser_second
            }) else {
                continue;
            };
            if object_id == player {
                continue;
            }
            let Some(class_id) = self
                .world
                .objects
                .get(object_id as usize)
                .and_then(|object| object.class_id)
            else {
                continue;
            };
            let result = self.call_method(
                class_id,
                "onAction",
                vec![Value::Int(action)],
                Some(object_id),
            )?;
            if matches!(result, Value::Int(value) if value != 0) {
                handled = Some(result);
            }
        }
        if let Some(result) = handled {
            return Ok(result);
        }
        self.call_method(class_id, "onAction", vec![Value::Int(action)], Some(player))
    }

    pub fn register_function(&mut self, name: impl Into<String>, statements: Vec<CodeNode>) {
        self.functions.insert(
            name.into(),
            FunctionEntry {
                function_id: None,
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
            function_id: Some(id),
            statements,
            parameter_ids,
            variable_groups,
        };
        self.functions_by_id.insert(id, entry.clone());
        self.functions
            .insert(name.into().trim().trim_end_matches(':').to_owned(), entry);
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
            (
                class_id,
                name.into().trim().trim_end_matches(':').to_owned(),
            ),
            FunctionEntry {
                function_id: None,
                statements,
                parameter_ids,
                variable_groups,
            },
        );
    }

    pub fn set_class_bases(&mut self, class_bases: Vec<i32>) {
        self.class_bases = class_bases;
    }

    pub fn set_method_function_id(&mut self, class_id: i32, name: &str, function_id: i32) {
        if let Some(entry) = self
            .methods
            .get_mut(&(class_id, name.trim().trim_end_matches(':').to_owned()))
        {
            entry.function_id = Some(function_id);
        }
    }

    /// Reproduce VariableMap.restore(): IDs count named entries only, while
    /// storage indices include inherited '#' placeholders in each type family.
    pub fn configure_variable_storage(
        &mut self,
        globals: &[Vec<String>; 6],
        classes: &[&[Vec<String>; 6]],
        functions: &[&[Vec<String>; 6]],
    ) -> Result<(), FloydRuntimeError> {
        self.variable_bindings.clear();
        self.class_fields = vec![HashMap::new(); classes.len()];
        for group in globals {
            for name in group.iter().filter(|name| !name.starts_with('#')) {
                self.variable_bindings
                    .push(VariableBinding::Global(name.clone()));
            }
        }
        for (class_id, groups) in classes.iter().enumerate() {
            let object = self.world.objects.get_mut(class_id).ok_or_else(|| {
                FloydRuntimeError::Runtime(format!("unbekanntes Klassenobjekt {class_id}"))
            })?;
            for (group, ty) in groups.iter().zip(STORAGE_TYPES) {
                for (index, name) in group.iter().enumerate() {
                    let slot = FieldSlot { ty, index };
                    object.fields.insert(slot, Value::default_for(ty));
                    if !name.starts_with('#') {
                        self.class_fields[class_id].insert(name.clone(), slot);
                        self.variable_bindings.push(VariableBinding::Field {
                            class_id: class_id as i32,
                            slot,
                        });
                    }
                }
            }
        }
        for (function_id, groups) in functions.iter().enumerate() {
            for (group, ty) in groups.iter().zip(STORAGE_TYPES) {
                for (index, name) in group.iter().enumerate() {
                    if !name.starts_with('#') {
                        self.variable_bindings.push(VariableBinding::Local {
                            function_id: function_id as i32,
                            slot: FieldSlot { ty, index },
                        });
                    }
                }
            }
        }
        if self.variable_bindings.len() != self.references.variables.len() {
            return Err(FloydRuntimeError::Runtime(
                "inkonsistente Variablen-ID-Tabelle".into(),
            ));
        }
        self.storage_configured = true;
        Ok(())
    }

    /// Install one stable world handle for every serialized class.
    pub fn install_class_objects(&mut self, class_names: &[String]) {
        self.world.objects.clear();
        self.world.objects.reserve(class_names.len());
        for (class_id, name) in class_names.iter().enumerate() {
            self.world.objects.push(WorldObject {
                class_id: Some(class_id as i32),
                short_name: name.clone(),
                long_description: name.clone(),
                ..WorldObject::default()
            });
        }
        self.world.player = None;
    }

    pub fn install_class_descriptions(&mut self, classes: &[ClassBody]) {
        for (class_id, class) in classes.iter().enumerate() {
            let Some(object) = self.world.objects.get_mut(class_id) else {
                continue;
            };
            if let Some(short_name) = quoted_class_text(&class.content, 'N') {
                object.gender = short_name_gender(&short_name);
                object.name_pattern = short_name.clone();
                object.short_name = short_name
                    .split(',')
                    .next()
                    .unwrap_or(&short_name)
                    .to_owned();
            }
            if let Some(long_description) = quoted_class_text(&class.content, 'D') {
                object.long_description = long_description;
            }
        }
    }

    pub fn initialize_world_objects(
        &mut self,
        concrete_classes: impl IntoIterator<Item = usize>,
    ) -> Result<(), FloydRuntimeError> {
        let mut chains = Vec::new();
        for class_id in concrete_classes {
            let mut chain = Vec::new();
            let mut visited = HashSet::new();
            let mut current = class_id as i32;
            while current >= 0 {
                if !visited.insert(current) {
                    return Err(FloydRuntimeError::Runtime(format!(
                        "Zyklus in Klassenvererbung bei C{current}"
                    )));
                }
                chain.push(current);
                current = *self.class_bases.get(current as usize).ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("unbekannte Klasse C{current}"))
                })?;
            }
            chains.push((class_id as u64, chain));
        }
        for name in ["@init", "init"] {
            for (object_id, chain) in &chains {
                for &class_id in chain.iter().rev() {
                    if let Some(entry) = self.methods.get(&(class_id, name.to_owned())).cloned() {
                        self.call_entry(entry, Vec::new(), Some(*object_id))?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Re-display the room after a cancelled menu, matching JavaFloyd's
    /// return-to-game behavior.
    pub fn redraw_current_room(&mut self) -> Result<(), FloydRuntimeError> {
        let room = self
            .world
            .player
            .and_then(|player| self.world.objects.get(player as usize))
            .and_then(|player| player.location)
            .ok_or_else(|| FloydRuntimeError::Runtime("Spieler hat keinen aktuellen Ort".into()))?;
        let class_id = self
            .world
            .objects
            .get(room as usize)
            .and_then(|object| object.class_id)
            .ok_or_else(|| FloydRuntimeError::Runtime("Ort hat keine Klasse".into()))?;
        let short_name = self
            .world
            .objects
            .get(room as usize)
            .map(|object| object.short_name.clone())
            .unwrap_or_default();
        let long_description = self
            .world
            .objects
            .get(room as usize)
            .map(|object| object.long_description.clone())
            .unwrap_or_default();
        if !short_name.is_empty() {
            let display_name = short_name
                .get(0..1)
                .map(|first| first.to_ascii_uppercase() + &short_name[1..])
                .unwrap_or_else(|| short_name.clone());
            self.output.push_str(&display_name);
            self.output.push('^');
        }
        if !long_description.is_empty() && long_description != short_name {
            self.output.push_str(&long_description);
            self.output.push('^');
        } else {
            self.call_method(class_id, "description", Vec::new(), Some(room))?;
        }
        Ok(())
    }

    fn call_entry(
        &mut self,
        entry: FunctionEntry,
        arguments: Vec<Value>,
        receiver: Option<u64>,
    ) -> Result<Value, FloydRuntimeError> {
        if entry.parameter_ids.len() != arguments.len() {
            return Err(FloydRuntimeError::Runtime(format!(
                "falsche Parameteranzahl: erwartet {}, erhalten {}",
                entry.parameter_ids.len(),
                arguments.len()
            )));
        }
        let previous_object = self.current_object;
        self.current_object = receiver.or(previous_object);
        self.environment.enter_scope();
        let mut frame = CallFrame {
            function_id: entry.function_id,
            receiver: self.current_object,
            locals: HashMap::new(),
        };
        for (group, ty) in entry.variable_groups.iter().zip(STORAGE_TYPES) {
            for (index, name) in group.iter().enumerate() {
                let value = if name == "this" && ty == RuntimeType::Object {
                    Value::Object(self.current_object)
                } else {
                    Value::default_for(ty)
                };
                frame.locals.insert(FieldSlot { ty, index }, value);
            }
        }
        self.frames.push(frame);
        // These groups belong to the function, not the receiver's class.
        // Always shadow outer declarations and discard locals after the call.
        let result = (|| {
            if !self.storage_configured {
                for (group, ty) in entry.variable_groups.iter().zip(STORAGE_TYPES) {
                    for name in group.iter().filter(|name| !name.starts_with('#')) {
                        self.environment.declare(name, ty)?;
                    }
                }
                if let Some(receiver) = self.current_object {
                    if self.environment.get("this").is_ok() {
                        self.environment
                            .assign("this", Value::Object(Some(receiver)))?;
                    }
                }
            }
            for (id, value) in entry.parameter_ids.iter().zip(arguments) {
                let place = self.variable_place(*id, None)?;
                self.write_place(&place, value)?;
            }
            self.execute_function(&entry.statements)
        })();
        self.frames.pop();
        let cleanup = self.environment.leave_scope();
        self.current_object = previous_object;
        cleanup?;
        Ok(result?.unwrap_or(Value::Void))
    }

    fn call_function(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, FloydRuntimeError> {
        let entry = self
            .functions
            .get(name)
            .cloned()
            .ok_or_else(|| FloydRuntimeError::Runtime(format!("unbekannte Funktion {name}")))?;
        self.call_entry(entry, arguments, None)
    }

    fn call_function_id(
        &mut self,
        id: i32,
        arguments: Vec<Value>,
    ) -> Result<Value, FloydRuntimeError> {
        let entry = self
            .functions_by_id
            .get(&id)
            .cloned()
            .ok_or_else(|| FloydRuntimeError::Runtime(format!("unbekannte Funktion F{id}")))?;
        self.call_entry(entry, arguments, self.current_object)
    }

    fn call_builtin_or_function(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<Value, FloydRuntimeError> {
        match name {
            "sizeof" if arguments.len() == 1 => match &arguments[0] {
                Value::IntArray(values) => Ok(Value::Int(values.len() as i32)),
                Value::StringArray(values) => Ok(Value::Int(values.len() as i32)),
                Value::ObjectArray(values) => Ok(Value::Int(values.len() as i32)),
                _ => Err(FloydRuntimeError::Runtime(
                    "sizeof() benötigt ein Array".into(),
                )),
            },
            "random" if arguments.len() == 1 => {
                let Value::Int(range) = arguments[0] else {
                    return Err(FloydRuntimeError::Runtime("random() benötigt int".into()));
                };
                if range <= 0 {
                    return Err(FloydRuntimeError::Runtime(
                        "random() benötigt einen positiven Bereich".into(),
                    ));
                }
                // A local LCG keeps serialized execution reproducible when seeded.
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
                    return Err(FloydRuntimeError::Runtime(
                        "strLen() benötigt einen String".into(),
                    ));
                };
                Ok(Value::Int(value.chars().count() as i32))
            }
            "strstr" | "strrstr" if arguments.len() == 2 => {
                let Value::String(needle) = &arguments[0] else {
                    return Err(FloydRuntimeError::Runtime(format!(
                        "{name}() benötigt zwei Strings"
                    )));
                };
                let Value::String(haystack) = &arguments[1] else {
                    return Err(FloydRuntimeError::Runtime(format!(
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
                    return Err(FloydRuntimeError::Runtime(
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
                    return Err(FloydRuntimeError::Runtime(
                        "substr() erwartet string, int, int".into(),
                    ));
                };
                let start = usize::try_from(*position).map_err(|_| {
                    FloydRuntimeError::Runtime("substr() benötigt eine positive Position".into())
                })?;
                let length = usize::try_from(*length).map_err(|_| {
                    FloydRuntimeError::Runtime("substr() benötigt eine positive Länge".into())
                })?;
                let result: String = value.chars().skip(start).take(length).collect();
                Ok(Value::String(result))
            }
            _ => {
                if let Some(receiver) = self.current_object {
                    if let Some(class_id) = self
                        .world
                        .objects
                        .get(receiver as usize)
                        .and_then(|object| object.class_id)
                    {
                        let mut class = class_id;
                        let mut visited = HashSet::new();
                        while class >= 0 && visited.insert(class) {
                            if self.methods.contains_key(&(class, name.to_owned())) {
                                return self.call_method(class_id, name, arguments, Some(receiver));
                            }
                            class = self.class_bases.get(class as usize).copied().unwrap_or(-1);
                        }
                    }
                }
                self.call_function(name, arguments)
            }
        }
    }

    fn call_method(
        &mut self,
        class_id: i32,
        name: &str,
        arguments: Vec<Value>,
        receiver: Option<u64>,
    ) -> Result<Value, FloydRuntimeError> {
        let mut current = class_id;
        let mut visited = HashSet::new();
        let entry = loop {
            if !visited.insert(current) {
                return Err(FloydRuntimeError::Runtime(format!(
                    "Zyklus in Klassenvererbung bei C{current}"
                )));
            }
            if let Some(entry) = self.methods.get(&(current, name.to_owned())).cloned() {
                break entry;
            }
            let Some(base) = self.class_bases.get(current as usize).copied() else {
                return Err(FloydRuntimeError::Runtime(format!(
                    "unbekannte Methode {name}() der Klasse C{class_id}"
                )));
            };
            if base < 0 {
                return Err(FloydRuntimeError::Runtime(format!(
                    "unbekannte Methode {name}() der Klasse C{class_id}"
                )));
            }
            current = base;
        };
        self.call_entry(entry, arguments, receiver)
    }

    fn variable_name(&self, id: i32) -> Result<String, FloydRuntimeError> {
        self.references.resolve('V', id).ok_or_else(|| {
            FloydRuntimeError::Runtime(format!("unbekannte Serialized-Variable V{id}"))
        })
    }

    fn room_of(&self, object_id: u64) -> Result<Option<u64>, FloydRuntimeError> {
        let mut current = object_id;
        let mut visited = HashSet::from([object_id]);
        let mut room = None;
        loop {
            let object = self.world.objects.get(current as usize).ok_or_else(|| {
                FloydRuntimeError::Runtime(format!("unbekanntes Objekt {current}"))
            })?;
            let Some(parent) = object.location else {
                return Ok(room);
            };
            if !visited.insert(parent) {
                return Err(FloydRuntimeError::Runtime(
                    "Zyklus in Objektpositionen bei room()".into(),
                ));
            }
            room = Some(parent);
            current = parent;
        }
    }

    fn item_count(&self, object_id: u64, only_visible: bool) -> i32 {
        self.world
            .objects
            .iter()
            .enumerate()
            .filter(|(id, object)| {
                object.location == Some(object_id)
                    && (!only_visible
                        || (self.world.player != Some(*id as u64)
                            && object.visible
                            && !object.attributes.contains("hidden")))
            })
            .count() as i32
    }

    fn variable_place(
        &self,
        id: i32,
        dynamic_function: Option<i32>,
    ) -> Result<VariablePlace, FloydRuntimeError> {
        let binding = self
            .variable_bindings
            .get(id as usize)
            .ok_or_else(|| FloydRuntimeError::Runtime(format!("unbekannte Variable V{id}")))?;
        if let Some(function_id) = dynamic_function {
            let receiver = self
                .frames
                .iter()
                .rev()
                .find(|frame| frame.function_id == Some(function_id))
                .and_then(|frame| frame.receiver)
                .ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("kein aktives this für F{function_id}"))
                })?;
            let VariableBinding::Field { slot, .. } = binding else {
                return Err(FloydRuntimeError::Runtime(format!(
                    "V{id} ist kein Klassenfeld"
                )));
            };
            return Ok(VariablePlace::Field(receiver, *slot));
        }
        match binding {
            VariableBinding::Global(name) => Ok(VariablePlace::Global(name.clone())),
            VariableBinding::Field { class_id, slot } => {
                Ok(VariablePlace::Field(*class_id as u64, *slot))
            }
            VariableBinding::Local { function_id, slot } => {
                let frame = self
                    .frames
                    .iter()
                    .rposition(|frame| frame.function_id == Some(*function_id))
                    .ok_or_else(|| {
                        FloydRuntimeError::Runtime(format!("kein Aufrufrahmen für F{function_id}"))
                    })?;
                Ok(VariablePlace::Local(frame, *slot))
            }
        }
    }

    fn named_field(
        &self,
        object_id: u64,
        reference: &str,
    ) -> Result<VariablePlace, FloydRuntimeError> {
        self.require_object(object_id)?;
        let name = if let Some(name) = reference.strip_prefix("name ") {
            name.to_owned()
        } else {
            self.variable_name(Self::parse_variable_id(reference)?)?
        };
        let mut class = self.world.objects[object_id as usize]
            .class_id
            .unwrap_or(object_id as i32);
        let mut visited = HashSet::new();
        while class >= 0 && visited.insert(class) {
            if let Some(slot) = self
                .class_fields
                .get(class as usize)
                .and_then(|fields| fields.get(&name))
            {
                return Ok(VariablePlace::Field(object_id, *slot));
            }
            class = self.class_bases.get(class as usize).copied().unwrap_or(-1);
        }
        Err(FloydRuntimeError::Runtime(format!(
            "unbekanntes Feld {name} von Objekt {object_id}"
        )))
    }

    fn variable_target(
        &mut self,
        node: &CodeNode,
        receiver: Option<u64>,
    ) -> Result<(VariablePlace, Option<usize>), FloydRuntimeError> {
        let (place, index) = match node {
            CodeNode::Operator { tag, left, right } if tag == "DOT" => {
                let Value::Object(Some(object_id)) = self.eval(left)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "Objektfeld benötigt ein Objekt".into(),
                    ));
                };
                return self.variable_target(right, Some(object_id));
            }
            CodeNode::VariableRef(reference) => {
                let place = if let Some(object_id) = receiver {
                    self.named_field(object_id, reference)?
                } else {
                    self.variable_place(Self::parse_variable_id(reference)?, None)?
                };
                (place, None)
            }
            CodeNode::DynamicVariable {
                variable_id,
                function_id,
            } => {
                let place = if let Some(object_id) = receiver {
                    self.named_field(object_id, &format!("variable {variable_id}"))?
                } else {
                    self.variable_place(*variable_id, Some(*function_id))?
                };
                (place, None)
            }
            CodeNode::IndexedVariable {
                position,
                index,
                variable,
            } => {
                let place = if let Some(object_id) = receiver {
                    self.named_field(object_id, variable)?
                } else {
                    self.variable_place(Self::parse_variable_id(variable)?, None)?
                };
                (place, Some(self.index_value(*position, index.as_deref())?))
            }
            CodeNode::DynamicIndexedVariable {
                variable_id,
                function_id,
                position,
                index,
                ..
            } => {
                let place = if let Some(object_id) = receiver {
                    self.named_field(object_id, &format!("variable {variable_id}"))?
                } else {
                    self.variable_place(*variable_id, Some(*function_id))?
                };
                (place, Some(self.index_value(*position, index.as_deref())?))
            }
            _ => {
                return Err(FloydRuntimeError::Runtime(
                    "Ausdruck ist keine Variable".into(),
                ))
            }
        };
        Ok((place, index))
    }

    fn read_place(&self, place: &VariablePlace) -> Result<Value, FloydRuntimeError> {
        let value = match place {
            VariablePlace::Global(name) => return Ok(self.environment.get(name)?.clone()),
            VariablePlace::Field(id, slot) => self
                .world
                .objects
                .get(*id as usize)
                .and_then(|object| object.fields.get(slot)),
            VariablePlace::Local(frame, slot) => self
                .frames
                .get(*frame)
                .and_then(|frame| frame.locals.get(slot)),
        };
        value.cloned().ok_or_else(|| {
            FloydRuntimeError::Runtime(format!("unbekannter Speicherplatz {place:?}"))
        })
    }

    fn write_place(
        &mut self,
        place: &VariablePlace,
        value: Value,
    ) -> Result<(), FloydRuntimeError> {
        let slot = match place {
            VariablePlace::Global(name) => return Ok(self.environment.assign(name, value)?),
            VariablePlace::Field(_, slot) | VariablePlace::Local(_, slot) => slot,
        };
        if slot.ty != value.runtime_type() {
            return Err(FloydRuntimeError::Runtime(format!(
                "inkompatibler Typ für {place:?}: {:?}",
                value.runtime_type()
            )));
        }
        let destination = match place {
            VariablePlace::Field(id, slot) => self
                .world
                .objects
                .get_mut(*id as usize)
                .and_then(|object| object.fields.get_mut(slot)),
            VariablePlace::Local(frame, slot) => self
                .frames
                .get_mut(*frame)
                .and_then(|frame| frame.locals.get_mut(slot)),
            VariablePlace::Global(_) => unreachable!(),
        }
        .ok_or_else(|| {
            FloydRuntimeError::Runtime(format!("unbekannter Speicherplatz {place:?}"))
        })?;
        *destination = value;
        Ok(())
    }

    fn read_target(
        &self,
        place: &VariablePlace,
        index: Option<usize>,
    ) -> Result<Value, FloydRuntimeError> {
        let value = self.read_place(place)?;
        let Some(index) = index else {
            return Ok(value);
        };
        match value {
            Value::IntArray(values) => {
                Ok(Value::Int(values.get(index).copied().unwrap_or_default()))
            }
            Value::StringArray(values) => Ok(Value::String(
                values.get(index).cloned().unwrap_or_default(),
            )),
            Value::ObjectArray(values) => {
                Ok(Value::Object(values.get(index).copied().unwrap_or(None)))
            }
            _ => Err(FloydRuntimeError::Runtime(
                "Indexzugriff benötigt ein Array".into(),
            )),
        }
    }

    fn read_variable(&mut self, node: &CodeNode) -> Result<Value, FloydRuntimeError> {
        let (place, index) = self.variable_target(node, None)?;
        self.read_target(&place, index)
    }

    fn assign(&mut self, target: &CodeNode, value: Value) -> Result<(), FloydRuntimeError> {
        let (place, index) = self.variable_target(target, None)?;
        self.write_target(&place, index, value)
    }

    fn write_target(
        &mut self,
        place: &VariablePlace,
        index: Option<usize>,
        value: Value,
    ) -> Result<(), FloydRuntimeError> {
        let Some(index) = index else {
            return self.write_place(place, value);
        };
        let mut array = self.read_place(place)?;
        match (&mut array, value) {
            (Value::IntArray(values), Value::Int(value)) => {
                if index >= values.len() {
                    values.resize(index + 1, 0);
                }
                values[index] = value;
            }
            (Value::StringArray(values), Value::String(value)) => {
                if index >= values.len() {
                    values.resize(index + 1, String::new());
                }
                values[index] = value;
            }
            (Value::ObjectArray(values), Value::Object(value)) => {
                if index >= values.len() {
                    values.resize(index + 1, None);
                }
                values[index] = value;
            }
            _ => {
                return Err(FloydRuntimeError::Runtime(
                    "Arrayzuweisung hat einen inkompatiblen Typ".into(),
                ))
            }
        }
        self.write_place(place, array)
    }

    fn parse_variable_id(value: &str) -> Result<i32, FloydRuntimeError> {
        value
            .strip_prefix("variable ")
            .and_then(|value| value.parse::<i32>().ok())
            .ok_or_else(|| FloydRuntimeError::Runtime(format!("ungültige Variable {value:?}")))
    }

    fn index_value(
        &mut self,
        position: i32,
        index: Option<&CodeNode>,
    ) -> Result<usize, FloydRuntimeError> {
        let index = match index {
            Some(index) => self.eval(index)?,
            None => Value::Int(position),
        };
        let Value::Int(index) = index else {
            return Err(FloydRuntimeError::Runtime(
                "Arrayindex ist nicht int".into(),
            ));
        };
        usize::try_from(index)
            .map_err(|_| FloydRuntimeError::Runtime(format!("negativer Arrayindex {index}")))
    }

    fn eval(&mut self, node: &CodeNode) -> Result<Value, FloydRuntimeError> {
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
                    FloydRuntimeError::Runtime(format!("{tag}() ohne aktuellen Empfänger"))
                })?;
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                match tag.as_str() {
                    "LOC" => Ok(Value::Object(object.location)),
                    "ROO" => Ok(Value::Object(self.room_of(object_id)?)),
                    "GLG" => Ok(Value::String(object.long_description.clone())),
                    "GSH" => Ok(Value::String(object.short_name.clone())),
                    "GEN" => Ok(Value::Int(object.gender)),
                    "NAM" => Ok(Value::Int(object.name_index)),
                    _ => unreachable!(),
                }
            }
            CodeNode::Has { attribute, .. } => {
                let object_id = self.current_object.ok_or_else(|| {
                    FloydRuntimeError::Runtime("has() ohne aktuellen Empfänger".into())
                })?;
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                Ok(Value::Int(object.attributes.contains(attribute) as i32))
            }
            CodeNode::In { container, .. } => {
                let Value::Object(container) = self.eval(container)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "in() benötigt ein Containerobjekt".into(),
                    ));
                };
                let object_id = self.current_object.ok_or_else(|| {
                    FloydRuntimeError::Runtime("in() ohne aktuellen Empfänger".into())
                })?;
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                Ok(Value::Int((object.location == container) as i32))
            }
            CodeNode::ItemsCount { only_visible, .. } => {
                let object_id = self.current_object.ok_or_else(|| {
                    FloydRuntimeError::Runtime("items() ohne aktuellen Empfänger".into())
                })?;
                Ok(Value::Int(self.item_count(object_id, *only_visible)))
            }
            CodeNode::With {
                add_attributes,
                remove_attributes,
                ..
            } => {
                let object_id = self.current_object.ok_or_else(|| {
                    FloydRuntimeError::Runtime("with() ohne aktuellen Empfänger".into())
                })?;
                let object = self
                    .world
                    .objects
                    .get_mut(object_id as usize)
                    .ok_or_else(|| {
                        FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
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
                    Value::Object(value) => self.display_value(&Value::Object(value)),
                    _ => {
                        return Err(FloydRuntimeError::Runtime(
                            "box() akzeptiert nur int, string oder object".into(),
                        ))
                    }
                };
                self.output_events.push(OutputEvent::Box(text));
                Ok(Value::Void)
            }
            CodeNode::ShowImage(expression) => {
                let Value::Int(image) = self.eval(expression)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "showImage() benötigt int".into(),
                    ));
                };
                self.output_events.push(OutputEvent::Image(image));
                Ok(Value::Void)
            }
            CodeNode::SetColor(colors) => {
                let mut values = Vec::with_capacity(4);
                for color in colors {
                    let Value::String(color) = self.eval(color)? else {
                        return Err(FloydRuntimeError::Runtime(
                            "setColor() benötigt vier Strings".into(),
                        ));
                    };
                    values.push(color);
                }
                let [foreground_status, background_status, foreground_text, background_text] =
                    values
                        .try_into()
                        .expect("genau vier Farben wurden evaluiert");
                self.output_events.push(OutputEvent::Color {
                    foreground_status,
                    background_status,
                    foreground_text,
                    background_text,
                });
                Ok(Value::Void)
            }
            CodeNode::AddScores(expression) => {
                let Value::Int(value) = self.eval(expression)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "addScores() benötigt int".into(),
                    ));
                };
                self.scores = self.scores.saturating_add(value);
                Ok(Value::Void)
            }
            CodeNode::SetTime { time, rate } => {
                let Value::Int(time) = self.eval(time)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "setTime() benötigt eine int-Zeit".into(),
                    ));
                };
                let Value::Int(rate) = self.eval(rate)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "setTime() benötigt eine int-Rate".into(),
                    ));
                };
                self.set_time(time, rate);
                Ok(Value::Void)
            }
            CodeNode::StatusLineFormat(expression) => {
                let Value::Int(format) = self.eval(expression)? else {
                    return Err(FloydRuntimeError::Runtime(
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
                    FloydRuntimeError::Runtime("pluralInside() ohne aktuellen Empfänger".into())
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
                    return Err(FloydRuntimeError::Runtime(format!(
                        "{tag} benötigt einen String"
                    )));
                };
                let object_id = self.current_object.ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("{tag} ohne aktuellen Empfänger"))
                })?;
                let object = self
                    .world
                    .objects
                    .get_mut(object_id as usize)
                    .ok_or_else(|| {
                        FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                    })?;
                if tag == "SLG" {
                    object.long_description = value;
                } else {
                    object.gender = short_name_gender(&value);
                    object.short_name = value.split(',').next().unwrap_or(&value).to_owned();
                    object.name_pattern = value;
                }
                Ok(Value::Void)
            }
            CodeNode::RegisterTimer {
                start, expression, ..
            } => {
                let object_id = self.current_object.ok_or_else(|| {
                    FloydRuntimeError::Runtime("Timer ohne aktuellen Empfänger".into())
                })?;
                let moves = if *start {
                    let Some(expression) = expression else {
                        return Err(FloydRuntimeError::Runtime(
                            "startTimer() benötigt eine Zuganzahl".into(),
                        ));
                    };
                    let Value::Int(moves) = self.eval(expression)? else {
                        return Err(FloydRuntimeError::Runtime(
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
                    FloydRuntimeError::Runtime("Daemon ohne aktuellen Empfänger".into())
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
                        return Err(FloydRuntimeError::Runtime(format!(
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
                    FloydRuntimeError::Runtime("used() ohne aktuellen Empfänger".into())
                })?;
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                Ok(Value::Int(object.used as i32))
            }
            CodeNode::Toggle { attribute, .. } => {
                let object_id = self.current_object.ok_or_else(|| {
                    FloydRuntimeError::Runtime("toggle() ohne aktuellen Empfänger".into())
                })?;
                let object = self
                    .world
                    .objects
                    .get_mut(object_id as usize)
                    .ok_or_else(|| {
                        FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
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
            CodeNode::Substitution { kind, text, value } => {
                let actor = match self.environment.get("actor") {
                    Ok(Value::Object(actor)) => *actor,
                    _ => self.world.player,
                };
                let actor_is_player = actor == self.world.player;
                match *kind {
                    1 => {
                        let alternatives = text.split_whitespace().collect::<Vec<_>>();
                        Ok(Value::String(
                            if actor_is_player {
                                alternatives.first().copied().unwrap_or("")
                            } else {
                                alternatives.get(1).copied().unwrap_or("")
                            }
                            .to_owned(),
                        ))
                    }
                    0 => {
                        let Some(value) = value else {
                            return Ok(Value::String(text.clone()));
                        };
                        let Value::Object(Some(object_id)) = self.eval(value)? else {
                            return Ok(Value::String(text.clone()));
                        };
                        let object =
                            self.world.objects.get(object_id as usize).ok_or_else(|| {
                                FloydRuntimeError::Runtime(format!(
                                    "unbekanntes Objekt {object_id}"
                                ))
                            })?;
                        let phrase = text.to_lowercase();
                        if phrase.starts_with("der actor")
                            && object_id == self.world.player.unwrap_or(u64::MAX)
                        {
                            Ok(Value::String("Du".into()))
                        } else if phrase.starts_with("den this") {
                            Ok(Value::String(format_article_name(
                                &object.short_name,
                                object.gender,
                                1,
                                1,
                            )))
                        } else {
                            Ok(Value::String(format_article_name(
                                &object.short_name,
                                object.gender,
                                0,
                                1,
                            )))
                        }
                    }
                    _ => Ok(Value::String(text.clone())),
                }
            }
            CodeNode::Increment { post, operand } => {
                let (place, index) = self.variable_target(operand, None)?;
                let Value::Int(value) = self.read_target(&place, index)? else {
                    return Err(FloydRuntimeError::Runtime("INC benötigt int".into()));
                };
                let updated = value + 1;
                self.write_target(&place, index, Value::Int(updated))?;
                Ok(Value::Int(if *post { value } else { updated }))
            }
            CodeNode::ArrayInit { .. } => {
                Err(FloydRuntimeError::Unsupported("ARI als Ausdruck".into()))
            }
            CodeNode::Arguments { tag, arguments } if tag == "SUS" => {
                let [source, position, length] = arguments.as_slice() else {
                    return Err(FloydRuntimeError::Runtime(
                        "substr() erwartet drei Argumente".into(),
                    ));
                };
                let Value::String(source) = self.eval(source)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "substr() benötigt einen String".into(),
                    ));
                };
                let Value::Int(position) = self.eval(position)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "substr() benötigt eine int-Position".into(),
                    ));
                };
                let Value::Int(length) = self.eval(length)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "substr() benötigt eine int-Länge".into(),
                    ));
                };
                let start = usize::try_from(position)
                    .map_err(|_| FloydRuntimeError::Runtime("negative substr-Position".into()))?;
                let length = usize::try_from(length)
                    .map_err(|_| FloydRuntimeError::Runtime("negative substr-Länge".into()))?;
                Ok(Value::String(
                    source.chars().skip(start).take(length).collect(),
                ))
            }
            CodeNode::Arguments { tag, arguments } if tag == "MEN" => {
                if arguments.len() != 2 {
                    return Err(FloydRuntimeError::Runtime(
                        "menu() erwartet zwei Argumente".into(),
                    ));
                }
                let Value::Int(kind) = self.eval(&arguments[0])? else {
                    return Err(FloydRuntimeError::Runtime(
                        "menu() benötigt einen int-Typ".into(),
                    ));
                };
                if !(0..=1).contains(&kind) {
                    return Err(FloydRuntimeError::Runtime(
                        "menu() erwartet den Typ 0 oder 1".into(),
                    ));
                }
                let Value::String(_) = self.eval(&arguments[1])? else {
                    return Err(FloydRuntimeError::Runtime(
                        "menu() benötigt einen String".into(),
                    ));
                };
                let menu_index = self.menu_cursor;
                self.menu_cursor += 1;
                if let Some(selection) = self.menu_history.get(menu_index).copied() {
                    Ok(Value::Int(selection))
                } else if let Some(selection) = self.menu_selection.take() {
                    self.record_menu_selection(selection);
                    Ok(Value::Int(selection))
                } else {
                    Err(FloydRuntimeError::MenuRequest {
                        entries: match self.eval(&arguments[1])? {
                            Value::String(value) => value
                                .split('^')
                                .map(str::trim)
                                .filter(|entry| !entry.is_empty())
                                .map(str::to_owned)
                                .collect(),
                            _ => unreachable!("menu string was validated above"),
                        },
                    })
                }
            }
            CodeNode::Arguments { tag, arguments } if tag == "SNO" || tag == "SEP" => {
                if arguments.len() != 1 {
                    return Err(FloydRuntimeError::Runtime(format!(
                        "{tag} erwartet ein Objekt"
                    )));
                }
                let Value::Object(object_id) = self.eval(&arguments[0])? else {
                    return Err(FloydRuntimeError::Runtime(format!(
                        "{tag} benötigt ein Objekt"
                    )));
                };
                if tag == "SEP" {
                    self.world.player = object_id;
                    for name in ["player", "actor"] {
                        if self.environment.get(name).is_ok() {
                            self.environment.assign(name, Value::Object(object_id))?;
                        }
                    }
                } else {
                    self.parser_first = object_id;
                }
                Ok(Value::Void)
            }
            CodeNode::Arguments { tag, arguments } if tag == "PNO" => {
                if arguments.len() < 2 {
                    return Err(FloydRuntimeError::Runtime(
                        "pnoun() erwartet Kasus und Großschreibung".into(),
                    ));
                }
                let Value::Int(upper) = self.eval(&arguments[1])? else {
                    return Err(FloydRuntimeError::Runtime(
                        "pnoun() benötigt einen int-Großschreibungswert".into(),
                    ));
                };
                let object_id = self.current_object.ok_or_else(|| {
                    FloydRuntimeError::Runtime("pnoun() ohne aktuellen Empfänger".into())
                })?;
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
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
                if name.contains('*') {
                    let gender = self
                        .world
                        .objects
                        .get(object_id as usize)
                        .map(|object| object.gender)
                        .unwrap_or(2);
                    return Ok(Value::String(format_article_name(&name, gender, 0, 2)));
                }
                Ok(Value::String(name))
            }
            CodeNode::Count => Ok(Value::Int(
                self.fetch_stack.last().copied().unwrap_or(self.fetch_count),
            )),
            CodeNode::SystemCall { .. } | CodeNode::Arguments { .. } => {
                Err(FloydRuntimeError::Unsupported(format!("{node:?}")))
            }
            CodeNode::Serial => Ok(Value::String("000000".into())),
            CodeNode::FunctionCall {
                name,
                parameters,
                function,
                object,
                caller: _,
            } => {
                let arguments = parameters
                    .iter()
                    .map(|parameter| self.eval(parameter))
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some(function) = function {
                    let id = function.parse::<i32>().map_err(|_| {
                        FloydRuntimeError::Runtime(format!(
                            "ungültige Funktionsreferenz F{function}"
                        ))
                    })?;
                    if let Some(object) = object {
                        let receiver = object.parse::<u64>().map_err(|_| {
                            FloydRuntimeError::Runtime(format!("ungültiger Empfänger T{object}"))
                        })?;
                        let entry = self.functions_by_id.get(&id).cloned().ok_or_else(|| {
                            FloydRuntimeError::Runtime(format!("unbekannte Funktion F{id}"))
                        })?;
                        self.call_entry(entry, arguments, Some(receiver))
                    } else {
                        self.call_function_id(id, arguments)
                    }
                } else if let Some(object) = object {
                    let class_id = object.parse::<i32>().map_err(|_| {
                        FloydRuntimeError::Runtime(format!("ungültige Klassenreferenz T{object}"))
                    })?;
                    self.call_method(class_id, name, arguments, Some(class_id as u64))
                } else {
                    self.call_builtin_or_function(name, arguments)
                }
            }
            _ => Err(FloydRuntimeError::Unsupported(format!("{node:?}"))),
        }
    }

    fn eval_dot(
        &mut self,
        receiver: &CodeNode,
        member: &CodeNode,
    ) -> Result<Value, FloydRuntimeError> {
        let Value::Object(Some(object_id)) = self.eval(receiver)? else {
            return Err(FloydRuntimeError::Runtime(
                "DOT benötigt ein Objekt als Empfänger".into(),
            ));
        };
        let default_class_id = match receiver {
            CodeNode::Super { base_class_id, .. } => self
                .class_bases
                .get(*base_class_id as usize)
                .copied()
                .filter(|base| *base >= 0)
                .unwrap_or(*base_class_id),
            _ => object_id as i32,
        };
        match member {
            CodeNode::VariableRef(_)
            | CodeNode::DynamicVariable { .. }
            | CodeNode::IndexedVariable { .. }
            | CodeNode::DynamicIndexedVariable { .. } => {
                let (place, index) = self.variable_target(member, Some(object_id))?;
                self.read_target(&place, index)
            }
            CodeNode::Operator { tag, left, right } if tag == "GSH" => {
                let previous_object = self.current_object;
                self.current_object = Some(object_id);
                let result = self.eval_operator(tag, left, right);
                self.current_object = previous_object;
                result
            }
            CodeNode::Operator { tag, left, right } if tag == "GSH.article" => {
                let Value::Int(article) = self.eval(left)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "GSH.article benötigt eine Artikelart".into(),
                    ));
                };
                let Value::String(raw) = self.eval(right)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "GSH.article benötigt einen Namen".into(),
                    ));
                };
                let gender = self
                    .world
                    .objects
                    .get(object_id as usize)
                    .map(|object| object.gender)
                    .unwrap_or(2);
                Ok(Value::String(format_article_name(&raw, gender, 0, article)))
            }
            CodeNode::With { .. } | CodeNode::Toggle { .. } | CodeNode::IsFirstSecond { .. } => {
                let previous_object = self.current_object;
                self.current_object = Some(object_id);
                let result = self.eval(member);
                self.current_object = previous_object;
                result
            }
            CodeNode::ItemsCount { only_visible, .. } => {
                Ok(Value::Int(self.item_count(object_id, *only_visible)))
            }
            CodeNode::In { container, .. } => {
                let Value::Object(container) = self.eval(container)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "in() benötigt ein Containerobjekt".into(),
                    ));
                };
                Ok(Value::Int(
                    (self
                        .world
                        .objects
                        .get(object_id as usize)
                        .and_then(|object| object.location)
                        == container) as i32,
                ))
            }
            CodeNode::Operator { tag, left, right } if tag == "MOV" => {
                let previous_object = self.current_object;
                self.current_object = Some(object_id);
                let result = self.eval_operator(tag, left, right);
                self.current_object = previous_object;
                result
            }
            CodeNode::RegisterTimer {
                start, expression, ..
            } => {
                let moves = if *start {
                    let Some(expression) = expression else {
                        return Err(FloydRuntimeError::Runtime(
                            "startTimer() benötigt eine Zuganzahl".into(),
                        ));
                    };
                    let Value::Int(moves) = self.eval(expression)? else {
                        return Err(FloydRuntimeError::Runtime(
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
                self.register_daemon(object_id, *start)?;
                Ok(Value::Void)
            }
            CodeNode::Has { attribute, .. } => {
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                Ok(Value::Int(object.attributes.contains(attribute) as i32))
            }
            CodeNode::InternalFunction { tag, .. }
                if matches!(tag.as_str(), "LOC" | "ROO" | "GLG" | "GSH" | "GEN" | "NAM") =>
            {
                let object = self.world.objects.get(object_id as usize).ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                })?;
                match tag.as_str() {
                    "LOC" => Ok(Value::Object(object.location)),
                    "ROO" => Ok(Value::Object(self.room_of(object_id)?)),
                    "GLG" => Ok(Value::String(object.long_description.clone())),
                    "GSH" => Ok(Value::String(object.short_name.clone())),
                    "GEN" => Ok(Value::Int(object.gender)),
                    "NAM" => Ok(Value::Int(object.name_index)),
                    _ => unreachable!(),
                }
            }
            // `goto(object)` is the object-placement helper.  Room movement
            // uses the overloaded `room.goto(direction, actor)` method below.
            CodeNode::FunctionCall {
                name, parameters, ..
            } if name == "goto" && parameters.len() == 1 => {
                let Value::Object(Some(target_id)) = self.eval(&parameters[0])? else {
                    return Err(FloydRuntimeError::Runtime(
                        "goto() benötigt ein Objekt".into(),
                    ));
                };
                let target = self
                    .world
                    .objects
                    .get_mut(target_id as usize)
                    .ok_or_else(|| {
                        FloydRuntimeError::Runtime(format!("unbekanntes Objekt {target_id}"))
                    })?;
                target.location = Some(object_id);
                Ok(Value::Void)
            }
            CodeNode::FunctionCall {
                name, parameters, ..
            } if name == "moveto" && !parameters.is_empty() => {
                let Value::Object(destination) = self.eval(&parameters[0])? else {
                    return Err(FloydRuntimeError::Runtime(
                        "moveto() benötigt ein Objekt".into(),
                    ));
                };
                let object = self
                    .world
                    .objects
                    .get_mut(object_id as usize)
                    .ok_or_else(|| {
                        FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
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
                let class_id = class_reference
                    .as_deref()
                    .and_then(|value| value.parse::<i32>().ok())
                    .unwrap_or(default_class_id);
                if let Some(function) = function {
                    let id = function.parse::<i32>().map_err(|_| {
                        FloydRuntimeError::Runtime(format!("ungültige Funktion F{function}"))
                    })?;
                    let entry = self.functions_by_id.get(&id).cloned().ok_or_else(|| {
                        FloydRuntimeError::Runtime(format!("unbekannte Funktion F{id}"))
                    })?;
                    return self.call_entry(entry, arguments, Some(object_id));
                }
                self.call_method(class_id, name, arguments, Some(object_id))
            }
            _ => Err(FloydRuntimeError::Unsupported(format!(
                "DOT-Mitglied {member:?}"
            ))),
        }
    }

    fn truthy(&self, value: &Value) -> Result<bool, FloydRuntimeError> {
        match value {
            Value::Int(value) => Ok(*value != 0),
            Value::Object(value) => Ok(value.is_some()),
            _ => Err(FloydRuntimeError::Runtime("Bedingung ist nicht int".into())),
        }
    }

    fn display_value(&self, value: &Value) -> String {
        match value {
            Value::Object(Some(id)) => self
                .world
                .objects
                .get(*id as usize)
                .filter(|object| !object.short_name.is_empty())
                .map(|object| object.short_name.clone())
                .unwrap_or_else(|| format_value(value)),
            _ => format_value(value),
        }
    }

    fn normalize_marked_names(&self, text: &str) -> String {
        let mut rendered = text.to_owned();
        let mut names = self
            .world
            .objects
            .iter()
            .filter(|object| object.short_name.contains('*'))
            .map(|object| {
                (
                    object
                        .short_name
                        .split(',')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_owned(),
                    object.gender,
                )
            })
            .collect::<Vec<_>>();
        names.sort_by_key(|(name, _)| std::cmp::Reverse(name.len()));
        for (raw, gender) in names {
            if !raw.is_empty() {
                rendered = rendered.replace(&raw, &format_article_name(&raw, gender, 0, 2));
            }
        }
        rendered
    }

    fn eval_truthy(&mut self, node: &CodeNode) -> Result<bool, FloydRuntimeError> {
        let value = self.eval(node)?;
        self.truthy(&value)
    }

    fn eval_operator(
        &mut self,
        tag: &str,
        left: &CodeNode,
        right: &CodeNode,
    ) -> Result<Value, FloydRuntimeError> {
        let compound = match tag {
            "AAD" => Some("ADD"),
            "ASU" => Some("MIN"),
            "AML" => Some("MUL"),
            "ADV" => Some("DIV"),
            "AMD" => Some("MOD"),
            _ => None,
        };
        if let Some(operator) = compound {
            let (place, index) = self.variable_target(left, None)?;
            let current = self.read_target(&place, index)?;
            let operand = self.eval(right)?;
            let result = self.eval_operator_values(operator, current, operand)?;
            self.write_target(&place, index, result.clone())?;
            return Ok(result);
        }
        if matches!(tag, "BWA" | "BWO" | "XOR" | "LSH" | "RSH") {
            let left_value = self.eval(left)?;
            let right_value = self.eval(right)?;
            let Value::Int(left_value) = left_value else {
                return Err(FloydRuntimeError::Runtime(format!("{tag} benötigt int")));
            };
            let Value::Int(right_value) = right_value else {
                return Err(FloydRuntimeError::Runtime(format!("{tag} benötigt int")));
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
            let (place, index) = self.variable_target(left, None)?;
            let Value::Int(value) = self.read_target(&place, index)? else {
                return Err(FloydRuntimeError::Runtime("DEC benötigt int".into()));
            };
            let updated = value - 1;
            self.write_target(&place, index, Value::Int(updated))?;
            return Ok(Value::Int(if post { value } else { updated }));
        }
        if tag == "GSH" {
            let left_value = self.eval(left)?;
            let object_id = match &left_value {
                Value::Object(Some(object_id)) => *object_id,
                _ => self.current_object.ok_or_else(|| {
                    FloydRuntimeError::Runtime("getShort() benötigt ein Objekt".into())
                })?,
            };
            let previous_object = self.current_object;
            self.current_object = Some(object_id);
            if let Value::Int(casus) = left_value {
                if let CodeNode::Operator {
                    tag: article_tag,
                    left: article,
                    right: raw,
                } = right
                {
                    if article_tag == "GSH.article" {
                        let Value::Int(article) = self.eval(article)? else {
                            return Err(FloydRuntimeError::Runtime(
                                "GSH.article benötigt eine Artikelart".into(),
                            ));
                        };
                        let Value::String(raw) = self.eval(raw)? else {
                            return Err(FloydRuntimeError::Runtime(
                                "GSH.article benötigt einen Namen".into(),
                            ));
                        };
                        let gender = self
                            .world
                            .objects
                            .get(object_id as usize)
                            .map(|object| object.gender)
                            .unwrap_or(2);
                        self.current_object = previous_object;
                        return Ok(Value::String(format_article_name(
                            &raw, gender, casus, article,
                        )));
                    }
                }
            }
            let result = self.eval(right);
            self.current_object = previous_object;
            return result;
        }
        if tag == "GSH.article" {
            let Value::Int(article) = self.eval(left)? else {
                return Err(FloydRuntimeError::Runtime(
                    "GSH.article benötigt eine Artikelart".into(),
                ));
            };
            let Value::String(raw) = self.eval(right)? else {
                return Err(FloydRuntimeError::Runtime(
                    "GSH.article benötigt einen Namen".into(),
                ));
            };
            let object_id = self.current_object.ok_or_else(|| {
                FloydRuntimeError::Runtime("GSH.article ohne aktuellen Empfänger".into())
            })?;
            let gender = self
                .world
                .objects
                .get(object_id as usize)
                .map(|object| object.gender)
                .unwrap_or(2);
            return Ok(Value::String(format_article_name(
                raw.as_str(),
                gender,
                0,
                article,
            )));
        }
        if tag == "MOV" {
            if matches!(right, CodeNode::InternalFunction { tag, .. } if tag == "MOV") {
                let Value::Object(destination) = self.eval(left)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "moveto() benötigt ein Zielobjekt".into(),
                    ));
                };
                let object_id = self.current_object.ok_or_else(|| {
                    FloydRuntimeError::Runtime("moveto() ohne aktuellen Empfänger".into())
                })?;
                let object = self
                    .world
                    .objects
                    .get_mut(object_id as usize)
                    .ok_or_else(|| {
                        FloydRuntimeError::Runtime(format!("unbekanntes Objekt {object_id}"))
                    })?;
                object.location = destination;
                return Ok(Value::Void);
            }
            let Value::Object(Some(source_id)) = self.eval(left)? else {
                return Err(FloydRuntimeError::Runtime(
                    "moveto() benötigt ein Quellobjekt".into(),
                ));
            };
            let Value::Object(destination) = self.eval(right)? else {
                return Err(FloydRuntimeError::Runtime(
                    "moveto() benötigt ein Zielobjekt".into(),
                ));
            };
            let source = self
                .world
                .objects
                .get_mut(source_id as usize)
                .ok_or_else(|| {
                    FloydRuntimeError::Runtime(format!("unbekanntes Objekt {source_id}"))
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
    ) -> Result<Value, FloydRuntimeError> {
        match (tag, left, right) {
            ("ADD", Value::Int(left), Value::Int(right)) => Ok(Value::Int(left + right)),
            ("ADD", Value::String(left), Value::String(right)) => Ok(Value::String(left + &right)),
            ("ADD", left, right) => Ok(Value::String(
                self.display_value(&left) + &self.display_value(&right),
            )),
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
            (tag, _, _) => Err(FloydRuntimeError::Unsupported(tag.into())),
        }
    }

    fn execute_node(&mut self, node: &CodeNode) -> Result<Control, FloydRuntimeError> {
        match node {
            CodeNode::Assign { left, right } => {
                let value = self.eval(right)?;
                self.assign(left, value)?;
            }
            CodeNode::ArrayInit { variable, size } => {
                let Value::Int(size) = self.eval(size)? else {
                    return Err(FloydRuntimeError::Runtime(
                        "Arraygröße ist nicht int".into(),
                    ));
                };
                let size = usize::try_from(size).map_err(|_| {
                    FloydRuntimeError::Runtime(format!("negative Arraygröße {size}"))
                })?;
                let existing = self.read_variable(variable)?;
                let value = match existing {
                    Value::IntArray(_) => Value::IntArray(vec![0; size]),
                    Value::StringArray(_) => Value::StringArray(vec![String::new(); size]),
                    Value::ObjectArray(_) => Value::ObjectArray(vec![None; size]),
                    _ => {
                        return Err(FloydRuntimeError::Runtime(
                            "ARI benötigt eine Arrayvariable".into(),
                        ))
                    }
                };
                self.assign(variable, value)?;
            }
            CodeNode::Write(value) => {
                let value = self.eval(value)?;
                let rendered = self.display_value(&value);
                self.output
                    .push_str(&self.normalize_marked_names(&rendered));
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
                for (index, case) in cases.iter().enumerate() {
                    if let Some(case_value) = &case.value {
                        if self.eval(case_value)? == value {
                            selected = Some(index);
                            break;
                        }
                    }
                }
                if let Some(index) = selected {
                    let mut broken = false;
                    // Floyd switches fall through until an explicit break, like
                    // the source language's `case(...);` syntax.
                    for case in &cases[index..] {
                        match self.execute_block(&case.body)? {
                            Control::Break => {
                                broken = true;
                                break;
                            }
                            Control::Continue => {}
                            control => return Ok(control),
                        }
                    }
                    if !broken {
                        if let Some(default) = default {
                            match self.execute_block(&default.body)? {
                                Control::Break | Control::Continue => {}
                                control => return Ok(control),
                            }
                        }
                    }
                } else if let Some(default) = default {
                    match self.execute_block(&default.body)? {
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
                let (scope_mode, object_scope) = match scope {
                    Value::Int(scope) => (Some(scope), None),
                    Value::Object(scope) => (None, scope),
                    _ => {
                        return Err(FloydRuntimeError::Runtime(
                            "fetch scope benötigt int".into(),
                        ))
                    }
                };
                let player_room = self
                    .world
                    .player
                    .map(|player| self.room_of(player))
                    .transpose()?
                    .flatten();
                let mut candidates = Vec::new();
                for (id, object) in self.world.objects.iter().enumerate() {
                    let id = id as u64;
                    let in_scope = if let Some(target) = object_scope {
                        object.location == Some(target)
                    } else if scope_mode == Some(0) && self.world.player.is_some() {
                        if object.attributes.contains("scenery") {
                            Some(id) == player_room
                        } else {
                            object.location.is_some() && self.room_of(id)? == player_room
                        }
                    } else {
                        true
                    };
                    if in_scope {
                        candidates.push(id);
                    }
                }
                // Java computes the complete selection before executing any
                // body. Mutating a later object must not change this selection.
                let mut selected = Vec::new();
                for object_id in candidates {
                    self.assign(variable, Value::Object(Some(object_id)))?;
                    if self.eval_truthy(condition)?
                        && !self.world.objects[object_id as usize].short_name.is_empty()
                    {
                        selected.push(object_id);
                    }
                }
                let count = selected.len() as i32;
                if self.fetch_stack.is_empty() {
                    self.fetch_count = count;
                }
                self.fetch_stack.push(count);
                let result = (|| {
                    if selected.is_empty() {
                        return self.execute_block(empty_body);
                    }
                    self.assign(variable, Value::Object(None))?;
                    for object_id in selected {
                        self.assign(variable, Value::Object(Some(object_id)))?;
                        let control = self.execute_block(body)?;
                        if !matches!(control, Control::Continue) {
                            return Ok(control);
                        }
                    }
                    Ok(Control::Continue)
                })();
                self.fetch_stack.pop();
                return result;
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
            CodeNode::Increment { .. } => {
                self.eval(node)?;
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
            CodeNode::Halt(mode) => match mode {
                1 => {
                    self.parser_first = None;
                    self.parser_second = None;
                }
                2 => self.parser_second = None,
                3 => self.pause_timer_daemons = true,
                _ => {
                    return Err(FloydRuntimeError::Runtime(format!(
                        "ungültiger halt-Modus {mode}"
                    )))
                }
            },
            CodeNode::Quit => return Err(FloydRuntimeError::Quit),
            CodeNode::FirstWord => {
                self.eval(node)?;
            }
            CodeNode::Operator { .. } => {
                self.eval(node)?;
            }
            CodeNode::FunctionCall { .. } => {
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
            _ => return Err(FloydRuntimeError::Unsupported(format!("{node:?}"))),
        }
        Ok(Control::Continue)
    }

    fn execute_block(&mut self, block: &[CodeNode]) -> Result<Control, FloydRuntimeError> {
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

fn quoted_class_text(content: &str, marker: char) -> Option<String> {
    let start = content.find(marker)? + marker.len_utf8();
    let end = content[start..].find('"')? + start;
    Some(content[start..end].replace("\\^", "^"))
}

fn short_name_gender(raw: &str) -> i32 {
    match raw.chars().next() {
        Some('+') => 0,
        Some('-') => 1,
        Some('$') => 3,
        Some('&') => 4,
        Some(_) => 2,
        None => 0,
    }
}

fn normalize_noun_phrase(raw: &str) -> String {
    raw.to_lowercase()
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace('ß', "ss")
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn noun_alias_matches(alias: &str, phrase: &str) -> bool {
    let body = alias.trim_start_matches(['+', '-', '$', '&']);
    let noun = body.split_once('*').map(|(_, noun)| noun).unwrap_or(body);
    if normalize_noun_phrase(noun.trim_end_matches('?')) == phrase {
        return true;
    }
    let gender = short_name_gender(alias);
    for casus in 0..4 {
        for article in 0..3 {
            if normalize_noun_phrase(&format_article_name(alias, gender, casus, article)) == phrase
            {
                return true;
            }
        }
    }
    false
}

fn format_article_name(raw: &str, gender: i32, casus: i32, article: i32) -> String {
    let first = raw.split(',').next().unwrap_or("").trim();
    let body = if matches!(first.chars().next(), Some('+' | '-' | '$' | '&')) {
        &first[1..]
    } else {
        first
    };
    let (adjective, noun) = body
        .split_once('*')
        .map(|(adjective, noun)| (Some(adjective.trim()), noun.trim()))
        .unwrap_or((None, body));
    if gender == 3 {
        return noun.to_owned();
    }
    let plural = gender == 4;
    let gender = gender.clamp(0, 2) as usize;
    let casus = casus.clamp(0, 3) as usize;
    let prefix = match article {
        0 => "",
        _ if plural => ["die ", "die ", "der ", "den "][casus],
        1 => [
            ["der ", "die ", "das "],
            ["den ", "die ", "das "],
            ["des ", "der ", "des "],
            ["dem ", "der ", "dem "],
        ][casus][gender],
        _ => [
            ["ein ", "eine ", "ein "],
            ["einen ", "eine ", "ein "],
            ["eines ", "einer ", "eines "],
            ["einem ", "einer ", "einem "],
        ][casus][gender],
    };
    let adjective = adjective.map(|value| {
        let ending = if plural {
            "en"
        } else if article == 1 {
            [
                ["e", "e", "e"],
                ["en", "e", "e"],
                ["en", "en", "en"],
                ["en", "en", "en"],
            ][casus][gender]
        } else {
            [
                ["er", "e", "es"],
                ["en", "e", "es"],
                ["en", "er", "en"],
                ["em", "er", "em"],
            ][casus][gender]
        };
        format!("{value}{ending}")
    });
    format!(
        "{}{}{}",
        prefix,
        adjective.map(|value| value + " ").unwrap_or_default(),
        noun
    )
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
mod storage_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::{CaseNode, CodeNode};

    fn halt_test_runtime(mode: i32) -> FloydRuntime<'static> {
        let mut runtime = executor();
        runtime.world.objects = (0..3)
            .map(|id| WorldObject {
                class_id: Some(id),
                ..WorldObject::default()
            })
            .collect();
        runtime.world.player = Some(0);
        runtime.parser_first = Some(1);
        runtime.parser_second = Some(2);
        for id in 0..3 {
            let mut statements = vec![CodeNode::Write(Box::new(CodeNode::String(
                ["actor", "first", "second"][id as usize].into(),
            )))];
            if id == 1 {
                statements.push(CodeNode::Halt(mode));
                statements.push(CodeNode::Write(Box::new(CodeNode::String("after".into()))));
            }
            statements.push(CodeNode::Return {
                expression: Some(Box::new(CodeNode::Integer(1))),
                result_variable: None,
            });
            runtime.register_method(
                id,
                "onAction",
                statements,
                vec![0],
                [vec!["x".into()], vec![], vec![], vec![], vec![], vec![]],
            );
        }
        runtime
    }

    #[test]
    fn halt_clears_noun_lists_without_returning_from_the_running_method() {
        for mode in [1, 2, 3] {
            let mut runtime = halt_test_runtime(mode);
            assert_eq!(runtime.dispatch_action(42).unwrap(), Value::Int(1));
            assert_eq!(
                runtime.output,
                if mode == 3 {
                    "firstaftersecond"
                } else {
                    "firstafter"
                }
            );
            assert_eq!(runtime.parser_first, if mode == 1 { None } else { Some(1) });
            assert_eq!(
                runtime.parser_second,
                if mode == 3 { Some(2) } else { None }
            );
        }
    }

    #[test]
    fn halt_three_pauses_events_for_one_turn_without_decrementing_timers() {
        let mut runtime = halt_test_runtime(3);
        for (method, text) in [("daemon", "D"), ("timeout", "T")] {
            runtime.register_method(
                0,
                method,
                vec![CodeNode::Write(Box::new(CodeNode::String(text.into())))],
                vec![],
                std::array::from_fn(|_| vec![]),
            );
        }
        runtime.register_daemon(0, true).unwrap();
        runtime.register_timer(0, true, 1).unwrap();
        runtime.dispatch_action(42).unwrap();
        runtime.run_daemons_and_timers().unwrap();
        assert_eq!(runtime.output, "firstaftersecond");
        assert_eq!(runtime.timers[0].remaining, 1);
        runtime.clear_parser_nouns();
        runtime.dispatch_action(42).unwrap();
        runtime.run_daemons_and_timers().unwrap();
        assert!(runtime.output.ends_with("actorDT"));
        assert!(runtime.timers.is_empty());
    }

    #[test]
    fn halt_one_and_two_do_not_suppress_events_and_invalid_mode_fails() {
        for mode in [1, 2] {
            let mut runtime = halt_test_runtime(mode);
            runtime.register_method(
                0,
                "daemon",
                vec![CodeNode::Write(Box::new(CodeNode::String("D".into())))],
                vec![],
                std::array::from_fn(|_| vec![]),
            );
            runtime.register_daemon(0, true).unwrap();
            runtime.dispatch_action(42).unwrap();
            runtime.run_daemons_and_timers().unwrap();
            assert_eq!(runtime.output, "firstafterD");
        }
        assert!(executor().execute(&[CodeNode::Halt(99)]).is_err());
    }

    #[test]
    fn explicit_parser_position_tests_use_the_receiver_and_restore_this() {
        let mut runtime = executor();
        runtime.world.objects = vec![WorldObject::default(); 3];
        runtime.current_object = Some(2);
        runtime.parser_first = Some(0);
        runtime.parser_second = Some(1);
        for (object, kind, expected) in [(0, 1, 1), (0, 2, 0), (1, 2, 1), (2, 1, 0)] {
            let member = CodeNode::IsFirstSecond {
                kind,
                reference: None,
            };
            assert_eq!(
                runtime
                    .eval_dot(&CodeNode::Object(object), &member)
                    .unwrap(),
                Value::Int(expected)
            );
            assert_eq!(runtime.current_object, Some(2));
        }
        assert!(runtime
            .eval_dot(
                &CodeNode::Object(0),
                &CodeNode::IsFirstSecond {
                    kind: 99,
                    reference: None
                }
            )
            .is_err());
        assert_eq!(runtime.current_object, Some(2));
    }

    #[test]
    fn parser_does_not_match_prepositions_inside_object_names() {
        let mut runtime = executor();
        runtime.world.objects = vec![
            WorldObject::default(),
            WorldObject {
                location: Some(0),
                ..WorldObject::default()
            },
            WorldObject {
                location: Some(1),
                short_name: "rot* Gerät".into(),
                ..WorldObject::default()
            },
            WorldObject {
                location: Some(0),
                short_name: "Weg zur Bank".into(),
                ..WorldObject::default()
            },
            WorldObject {
                location: Some(0),
                short_name: "-Person".into(),
                ..WorldObject::default()
            },
        ];
        runtime.world.player = Some(1);
        assert!(runtime.resolve_noun_phrase("an", "#noun").is_err());
        assert_eq!(
            runtime.resolve_noun_phrase("Gerät", "#noun").unwrap(),
            (2, 0)
        );
        assert_eq!(
            runtime.resolve_noun_phrase("Person", "#noun").unwrap(),
            (4, 0)
        );
        assert!(runtime
            .resolve_noun_phrase("unbekanntes Gerät", "#noun")
            .is_err());
    }

    #[test]
    fn both_nouns_receive_actions_even_when_first_handles_it() {
        let mut runtime = executor();
        runtime.world.objects = (0..3)
            .map(|id| WorldObject {
                class_id: Some(id),
                ..WorldObject::default()
            })
            .collect();
        runtime.world.player = Some(0);
        runtime.parser_first = Some(1);
        runtime.parser_second = Some(2);
        for id in 0..3 {
            runtime.register_method(
                id,
                "onAction",
                vec![
                    CodeNode::Write(Box::new(CodeNode::String(id.to_string()))),
                    CodeNode::Return {
                        expression: Some(Box::new(CodeNode::Integer(1))),
                        result_variable: None,
                    },
                ],
                vec![0],
                [vec!["x".into()], vec![], vec![], vec![], vec![], vec![]],
            );
        }
        assert_eq!(runtime.dispatch_action(42).unwrap(), Value::Int(1));
        assert_eq!(runtime.output, "12");
    }

    fn fetch_executor() -> FloydRuntime<'static> {
        let references = Box::leak(Box::new(ReferenceTables {
            variables: vec!["item".into(), "inner".into()],
            classes: vec![],
            functions: vec![],
        }));
        let mut runtime = FloydRuntime::new(references);
        runtime
            .declare_groups(&[
                vec![],
                vec![],
                vec!["item".into(), "inner".into()],
                vec![],
                vec![],
                vec![],
            ])
            .unwrap();
        runtime.world.objects = vec![
            WorldObject::default(),
            WorldObject {
                short_name: "one".into(),
                location: Some(0),
                attributes: ["selected".into()].into_iter().collect(),
                ..WorldObject::default()
            },
            WorldObject {
                short_name: "two".into(),
                location: Some(0),
                attributes: ["selected".into()].into_iter().collect(),
                ..WorldObject::default()
            },
            WorldObject {
                location: Some(0),
                ..WorldObject::default()
            },
        ];
        runtime
    }

    #[test]
    fn fetch_freezes_selection_and_exposes_total_count_before_first_body() {
        let mut runtime = fetch_executor();
        runtime
            .execute(&[CodeNode::Fetch {
                variable: Box::new(CodeNode::VariableRef("variable 0".into())),
                condition: Box::new(CodeNode::Operator {
                    tag: "DOT".into(),
                    left: Box::new(CodeNode::VariableRef("variable 0".into())),
                    right: Box::new(CodeNode::Has {
                        attribute: "selected".into(),
                        reference: None,
                    }),
                }),
                scope: Box::new(CodeNode::Object(0)),
                body: vec![
                    CodeNode::Write(Box::new(CodeNode::Count)),
                    CodeNode::Operator {
                        tag: "DOT".into(),
                        left: Box::new(CodeNode::Object(2)),
                        right: Box::new(CodeNode::With {
                            add_attributes: vec![],
                            remove_attributes: vec!["selected".into()],
                            reference: None,
                        }),
                    },
                ],
                empty_body: vec![],
            }])
            .unwrap();
        assert_eq!(runtime.output, "22");
        assert_eq!(runtime.eval(&CodeNode::Count).unwrap(), Value::Int(2));
    }

    #[test]
    fn nested_fetch_restores_outer_count_and_cleans_up_on_error() {
        let mut runtime = fetch_executor();
        let inner = CodeNode::Fetch {
            variable: Box::new(CodeNode::VariableRef("variable 1".into())),
            condition: Box::new(CodeNode::Operator {
                tag: "EQU".into(),
                left: Box::new(CodeNode::VariableRef("variable 1".into())),
                right: Box::new(CodeNode::Object(1)),
            }),
            scope: Box::new(CodeNode::Integer(1)),
            body: vec![CodeNode::Write(Box::new(CodeNode::Count))],
            empty_body: vec![],
        };
        let mut outer = CodeNode::Fetch {
            variable: Box::new(CodeNode::VariableRef("variable 0".into())),
            condition: Box::new(CodeNode::Integer(1)),
            scope: Box::new(CodeNode::Object(0)),
            body: vec![
                CodeNode::Write(Box::new(CodeNode::Count)),
                inner,
                CodeNode::Write(Box::new(CodeNode::Count)),
            ],
            empty_body: vec![],
        };
        runtime.execute(&[outer.clone()]).unwrap();
        assert_eq!(runtime.output, "212212");
        assert_eq!(runtime.eval(&CodeNode::Count).unwrap(), Value::Int(2));
        if let CodeNode::Fetch { body, .. } = &mut outer {
            *body = vec![CodeNode::Quit];
        }
        assert!(matches!(
            runtime.execute(&[outer]),
            Err(FloydRuntimeError::Quit)
        ));
        assert!(runtime.fetch_stack.is_empty());
    }

    #[test]
    fn visible_item_count_excludes_hidden_and_player_for_both_receiver_forms() {
        let mut runtime = fetch_executor();
        runtime.world.player = Some(1);
        runtime.world.objects[2].attributes.insert("hidden".into());
        runtime.current_object = Some(0);
        for only_visible in [false, true] {
            let count = CodeNode::ItemsCount {
                only_visible,
                reference: None,
            };
            let expected = Value::Int(if only_visible { 1 } else { 3 });
            assert_eq!(runtime.eval(&count).unwrap(), expected);
            assert_eq!(
                runtime.eval_dot(&CodeNode::Object(0), &count).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn local_fetch_includes_nested_room_contents_and_current_scenery_room() {
        let mut runtime = fetch_executor();
        runtime.world.objects = vec![
            WorldObject {
                short_name: "room".into(),
                attributes: ["scenery".into()].into_iter().collect(),
                ..WorldObject::default()
            },
            WorldObject {
                short_name: "player".into(),
                location: Some(2),
                ..WorldObject::default()
            },
            WorldObject {
                short_name: "container".into(),
                location: Some(0),
                ..WorldObject::default()
            },
            WorldObject {
                short_name: "nested".into(),
                location: Some(2),
                ..WorldObject::default()
            },
            WorldObject {
                short_name: "elsewhere".into(),
                location: Some(5),
                ..WorldObject::default()
            },
            WorldObject {
                short_name: "other room".into(),
                attributes: ["scenery".into()].into_iter().collect(),
                ..WorldObject::default()
            },
        ];
        runtime.world.player = Some(1);
        runtime
            .execute(&[CodeNode::Fetch {
                variable: Box::new(CodeNode::VariableRef("variable 0".into())),
                condition: Box::new(CodeNode::Integer(1)),
                scope: Box::new(CodeNode::Integer(0)),
                body: vec![CodeNode::Write(Box::new(CodeNode::Count))],
                empty_body: vec![],
            }])
            .unwrap();
        assert_eq!(runtime.output, "4444");
    }

    #[test]
    fn gender_comes_from_short_name_markers_and_changes_with_set_short() {
        let mut runtime = executor();
        let names = ["+Schlüssel,+Key", "-Tasche", "Gerät", "$Alex", "&Münzen"];
        runtime.world.objects = vec![WorldObject::default(); names.len()];
        let classes = names
            .iter()
            .map(|name| ClassBody {
                name: "test".into(),
                content: format!("N{name}\""),
                functions: vec![],
            })
            .collect::<Vec<_>>();
        runtime.install_class_descriptions(&classes);
        assert_eq!(runtime.world.objects[0].name_pattern, "+Schlüssel,+Key");
        assert_eq!(runtime.world.objects[0].short_name, "+Schlüssel");
        assert_eq!(runtime.resolve_noun_phrase("Key", "#oos").unwrap(), (0, 1));
        assert_eq!(
            runtime
                .world
                .objects
                .iter()
                .map(|object| object.gender)
                .collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 4]
        );
        runtime.current_object = Some(0);
        runtime
            .eval(&CodeNode::SystemCall {
                tag: "SSH".into(),
                argument: Box::new(CodeNode::String("-Tüte,+Beutel".into())),
                reference: None,
            })
            .unwrap();
        assert_eq!(runtime.world.objects[0].gender, 1);
        assert_eq!(runtime.world.objects[0].short_name, "-Tüte");
        assert_eq!(
            runtime.resolve_noun_phrase("Beutel", "#oos").unwrap(),
            (0, 1)
        );
        assert!(runtime.resolve_noun_phrase("Key", "#oos").is_err());
        assert_eq!(format_article_name("-Tüte", 1, 1, 2), "eine Tüte");
        assert_eq!(format_article_name("&Münzen", 4, 0, 2), "die Münzen");
        assert_eq!(format_article_name("$Alex", 3, 0, 1), "Alex");
    }

    #[test]
    fn verb_substitutions_use_actor_not_method_receiver() {
        let mut runtime = executor();
        runtime
            .environment
            .declare("actor", RuntimeType::Object)
            .unwrap();
        runtime.world.player = Some(0);
        runtime.current_object = Some(1);
        for (actor, expected) in [(0, "streichelst"), (2, "streichelt")] {
            runtime
                .environment
                .assign("actor", Value::Object(Some(actor)))
                .unwrap();
            assert_eq!(
                runtime
                    .eval(&CodeNode::Substitution {
                        kind: 1,
                        text: "streichelst streichelt".into(),
                        value: None,
                    })
                    .unwrap(),
                Value::String(expected.into())
            );
        }
        assert_eq!(
            runtime
                .eval(&CodeNode::Substitution {
                    kind: 1,
                    text: "trägst trägt".into(),
                    value: None,
                })
                .unwrap(),
            Value::String("trägt".into())
        );
    }

    #[test]
    fn method_locals_are_fresh_and_never_saved_as_object_fields() {
        let references = ReferenceTables {
            variables: vec!["x".into()],
            classes: vec![],
            functions: vec![],
        };
        let mut runtime = FloydRuntime::new(&references);
        runtime.world.objects.push(WorldObject::default());
        runtime.world.objects[0].fields.insert(
            FieldSlot {
                ty: RuntimeType::Int,
                index: 0,
            },
            Value::Int(7),
        );
        runtime
            .environment
            .declare("x", RuntimeType::String)
            .unwrap();
        runtime
            .environment
            .assign("x", Value::String("outer".into()))
            .unwrap();
        runtime.register_method(
            0,
            "list",
            vec![
                CodeNode::Operator {
                    tag: "AAD".into(),
                    left: Box::new(CodeNode::VariableRef("variable 0".into())),
                    right: Box::new(CodeNode::String("item".into())),
                },
                CodeNode::Return {
                    expression: Some(Box::new(CodeNode::VariableRef("variable 0".into()))),
                    result_variable: None,
                },
            ],
            vec![],
            [vec![], vec!["x".into()], vec![], vec![], vec![], vec![]],
        );
        for _ in 0..3 {
            assert_eq!(
                runtime.call_method(0, "list", vec![], Some(0)).unwrap(),
                Value::String("item".into())
            );
            assert_eq!(
                runtime.environment.get("x").unwrap(),
                &Value::String("outer".into())
            );
            assert_eq!(runtime.world.objects[0].fields.len(), 1);
        }
    }

    #[test]
    fn failed_parameter_binding_restores_call_frame_and_receiver() {
        let mut runtime = executor();
        runtime.current_object = Some(3);
        let entry = FunctionEntry {
            function_id: None,
            statements: vec![],
            parameter_ids: vec![0],
            variable_groups: [vec!["x".into()], vec![], vec![], vec![], vec![], vec![]],
        };
        assert!(runtime
            .call_entry(entry, vec![Value::String("wrong type".into())], Some(4))
            .is_err());
        assert_eq!(runtime.environment.scope_depth(), 1);
        assert_eq!(runtime.current_object, Some(3));
    }

    #[test]
    fn nested_methods_preserve_outer_locals_and_receiver() {
        let references = ReferenceTables {
            variables: vec!["x".into(), "this".into()],
            classes: vec![],
            functions: vec![],
        };
        let mut runtime = FloydRuntime::new(&references);
        runtime.world.objects = vec![WorldObject::default(), WorldObject::default()];
        let locals = [
            vec!["x".into()],
            vec![],
            vec!["this".into()],
            vec![],
            vec![],
            vec![],
        ];
        runtime.register_method(
            1,
            "inner",
            vec![
                CodeNode::Assign {
                    left: Box::new(CodeNode::VariableRef("variable 0".into())),
                    right: Box::new(CodeNode::Integer(99)),
                },
                CodeNode::Return {
                    expression: Some(Box::new(CodeNode::VariableRef("variable 1".into()))),
                    result_variable: None,
                },
            ],
            vec![],
            locals.clone(),
        );
        runtime.register_method(
            0,
            "outer",
            vec![
                CodeNode::Assign {
                    left: Box::new(CodeNode::VariableRef("variable 0".into())),
                    right: Box::new(CodeNode::Integer(7)),
                },
                CodeNode::Operator {
                    tag: "DOT".into(),
                    left: Box::new(CodeNode::Object(1)),
                    right: Box::new(CodeNode::FunctionCall {
                        name: "inner".into(),
                        function: None,
                        object: None,
                        caller: None,
                        parameters: vec![],
                    }),
                },
                CodeNode::Return {
                    expression: Some(Box::new(CodeNode::VariableRef("variable 0".into()))),
                    result_variable: None,
                },
            ],
            vec![],
            locals,
        );
        assert_eq!(
            runtime.call_method(0, "outer", vec![], Some(0)).unwrap(),
            Value::Int(7)
        );
        assert_eq!(runtime.environment.scope_depth(), 1);
        assert_eq!(runtime.current_object, None);
        assert!(runtime
            .world
            .objects
            .iter()
            .all(|object| object.fields.is_empty()));
    }

    #[test]
    fn room_traverses_containers_for_implicit_and_explicit_receivers() {
        let mut runtime = executor();
        runtime.world.objects = vec![
            WorldObject {
                location: Some(1),
                ..WorldObject::default()
            },
            WorldObject {
                location: Some(2),
                ..WorldObject::default()
            },
            WorldObject::default(),
        ];
        let room = CodeNode::InternalFunction {
            tag: "ROO".into(),
            reference: None,
        };
        let location = CodeNode::InternalFunction {
            tag: "LOC".into(),
            reference: None,
        };
        runtime.current_object = Some(0);
        assert_eq!(runtime.eval(&location).unwrap(), Value::Object(Some(1)));
        assert_eq!(runtime.eval(&room).unwrap(), Value::Object(Some(2)));
        assert_eq!(
            runtime.eval_dot(&CodeNode::Object(0), &room).unwrap(),
            Value::Object(Some(2))
        );
        assert_eq!(
            runtime.eval_dot(&CodeNode::Object(2), &room).unwrap(),
            Value::Object(None)
        );
        runtime.world.objects[2].location = Some(0);
        assert!(runtime.eval(&room).is_err());
        runtime.world.objects[2].location = Some(99);
        assert!(runtime.eval(&room).is_err());
    }

    #[test]
    fn output_keeps_deliberately_repeated_names() {
        let mut runtime = executor();
        runtime.world.objects.push(WorldObject {
            short_name: "gut* Haus".into(),
            gender: 2,
            ..WorldObject::default()
        });
        runtime
            .execute(&[CodeNode::Write(Box::new(CodeNode::String(
                "ein gutes Hausein gutes Haus".into(),
            )))])
            .unwrap();
        assert_eq!(runtime.output, "ein gutes Hausein gutes Haus");
    }

    #[test]
    fn switch_falls_through_to_default_unless_broken() {
        let mut runtime = executor();
        for breaks in [false, true] {
            runtime.output.clear();
            let mut body = vec![CodeNode::Write(Box::new(CodeNode::String("case".into())))];
            if breaks {
                body.push(CodeNode::Break);
            }
            runtime
                .execute(&[CodeNode::Switch {
                    condition: Box::new(CodeNode::Integer(1)),
                    cases: vec![CaseNode {
                        value: Some(Box::new(CodeNode::Integer(1))),
                        body,
                    }],
                    default: Some(CaseNode {
                        value: None,
                        body: vec![CodeNode::Write(Box::new(CodeNode::String(
                            "default".into(),
                        )))],
                    }),
                }])
                .unwrap();
            assert_eq!(runtime.output, if breaks { "case" } else { "casedefault" });
        }
    }

    fn executor() -> FloydRuntime<'static> {
        let references = Box::leak(Box::new(ReferenceTables {
            variables: vec!["x".into(), "y".into(), "z".into()],
            classes: Vec::new(),
            functions: Vec::new(),
        }));
        let mut executor = FloydRuntime::new(references);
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
        executor.world.objects.push(WorldObject {
            class_id: None,
            attributes: ["scenery".into()].into_iter().collect(),
            location: Some(7),
            used: false,
            short_name: "Lampe".into(),
            long_description: "Eine Lampe.".into(),
            gender: 1,
            name_index: 2,
            visible: true,
            ..WorldObject::default()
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
        executor.world.objects.push(WorldObject::default());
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
        assert_eq!(executor.world.player, None);
    }

    #[test]
    fn evaluates_moves_scores_and_plural_inside_system_functions() {
        let mut executor = executor();
        executor.set_moves(12);
        executor.set_scores(7);
        assert_eq!(executor.eval(&CodeNode::Moves).unwrap(), Value::Int(12));
        assert_eq!(executor.eval(&CodeNode::Scores).unwrap(), Value::Int(7));

        executor.world.objects = vec![
            WorldObject::default(),
            WorldObject {
                location: Some(0),
                gender: 4,
                ..WorldObject::default()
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
                OutputEvent::Box("Hinweis".into()),
                OutputEvent::Image(4),
                OutputEvent::Color {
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
    fn binds_function_parameters_by_serialized_variable_id() {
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
    fn reads_and_writes_serialized_array_indices() {
        let references = Box::leak(Box::new(ReferenceTables {
            variables: vec!["x".into(), "numbers".into()],
            classes: Vec::new(),
            functions: Vec::new(),
        }));
        let mut executor = FloydRuntime::new(references);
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
        executor.world.objects.push(WorldObject::default());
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
        let mut executor = FloydRuntime::new(references);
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
            WorldObject::default(),
            WorldObject {
                location: Some(0),
                short_name: "first".into(),
                ..WorldObject::default()
            },
            WorldObject {
                location: Some(0),
                short_name: "second".into(),
                ..WorldObject::default()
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
            WorldObject::default(),
            WorldObject {
                location: Some(0),
                ..WorldObject::default()
            },
            WorldObject {
                location: Some(0),
                visible: false,
                ..WorldObject::default()
            },
            WorldObject {
                location: Some(0),
                ..WorldObject::default()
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
            Value::Int(3)
        );
    }

    #[test]
    fn executes_argument_system_functions_with_explicit_menu_state() {
        let mut executor = executor();
        executor.world.objects.push(WorldObject {
            short_name: "lampe".into(),
            ..WorldObject::default()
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
    fn stores_serialized_return_result_variables_before_unwinding() {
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
        executor.world.objects.push(WorldObject {
            class_id: Some(2),
            ..WorldObject::default()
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
