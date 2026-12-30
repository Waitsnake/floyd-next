//! Core runtime storage model for Floyd values and lexical execution scopes.
//!
//! This module intentionally does not yet execute statements or invoke methods.
//! It establishes checked storage semantics that later interpreter stages can use.
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuntimeType {
    Int,
    String,
    Object,
    IntArray,
    StringArray,
    ObjectArray,
    Void,
}

impl RuntimeType {
    /// Convert a Floyd type spelling into the corresponding runtime type.
    ///
    /// Array types are represented separately by the parser/runtime because
    /// their element count is stored in the value.
    pub fn from_floyd_name(name: &str) -> Option<Self> {
        match name {
            "int" => Some(Self::Int),
            "string" => Some(Self::String),
            "object" => Some(Self::Object),
            "void" => Some(Self::Void),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Int(i32),
    String(String),
    /// A stable runtime object handle; `None` represents Floyd's NULL object.
    Object(Option<u64>),
    IntArray(Vec<i32>),
    StringArray(Vec<String>),
    ObjectArray(Vec<Option<u64>>),
    Void,
}

impl Value {
    /// Return the storage type of this runtime value.
    pub fn runtime_type(&self) -> RuntimeType {
        match self {
            Self::Int(_) => RuntimeType::Int,
            Self::String(_) => RuntimeType::String,
            Self::Object(_) => RuntimeType::Object,
            Self::IntArray(_) => RuntimeType::IntArray,
            Self::StringArray(_) => RuntimeType::StringArray,
            Self::ObjectArray(_) => RuntimeType::ObjectArray,
            Self::Void => RuntimeType::Void,
        }
    }

    /// Construct Floyd's default value for a declared type.
    pub fn default_for(ty: RuntimeType) -> Self {
        match ty {
            RuntimeType::Int => Self::Int(0),
            RuntimeType::String => Self::String(String::new()),
            RuntimeType::Object => Self::Object(None),
            RuntimeType::IntArray => Self::IntArray(Vec::new()),
            RuntimeType::StringArray => Self::StringArray(Vec::new()),
            RuntimeType::ObjectArray => Self::ObjectArray(Vec::new()),
            RuntimeType::Void => Self::Void,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    /// Declared Floyd type of the variable.
    pub ty: RuntimeType,
    /// Current value stored in the variable.
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeError {
    DuplicateVariable(String),
    UnknownVariable(String),
    TypeMismatch {
        name: String,
        expected: RuntimeType,
        actual: RuntimeType,
    },
    CannotDeclareVoid(String),
    CannotAssignVoid(String),
    CannotLeaveRootScope,
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateVariable(n) => write!(
                f,
                "Variable '{n}' ist in diesem Gültigkeitsbereich bereits deklariert"
            ),
            Self::UnknownVariable(n) => write!(f, "unbekannte Variable '{n}'"),
            Self::TypeMismatch {
                name,
                expected,
                actual,
            } => write!(
                f,
                "Typfehler bei '{name}': erwartet {expected:?}, erhalten {actual:?}"
            ),
            Self::CannotDeclareVoid(n) => write!(f, "Variable '{n}' darf nicht vom Typ void sein"),
            Self::CannotAssignVoid(n) => {
                write!(f, "void kann keiner Variable ('{n}') zugewiesen werden")
            }
            Self::CannotLeaveRootScope => write!(
                f,
                "der globale Gültigkeitsbereich kann nicht verlassen werden"
            ),
        }
    }
}
impl std::error::Error for RuntimeError {}

/// Stack of variable scopes. Reads and assignments resolve from the innermost
/// scope outwards; declarations are always local to the current scope.
#[derive(Debug, Clone)]
pub struct Environment {
    scopes: Vec<HashMap<String, Variable>>,
}

impl Default for Environment {
    fn default() -> Self {
        Self::new()
    }
}

impl Environment {
    /// Create an environment containing the global/root scope.
    pub fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
        }
    }

    #[cfg(test)]
    pub fn scope_depth(&self) -> usize {
        self.scopes.len()
    }

    /// Push a new lexical scope for a function, method, or block.
    pub fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    /// Remove the innermost scope.
    ///
    /// The root scope is permanent and cannot be removed.
    pub fn leave_scope(&mut self) -> Result<(), RuntimeError> {
        if self.scopes.len() == 1 {
            return Err(RuntimeError::CannotLeaveRootScope);
        }
        self.scopes.pop();
        Ok(())
    }

    /// Declare a typed variable in the current scope using Floyd defaults.
    ///
    /// @param name Variable name.
    /// @param ty Declared runtime type.
    /// @return `Ok(())` on success, or a type/scope error.
    pub fn declare(
        &mut self,
        name: impl Into<String>,
        ty: RuntimeType,
    ) -> Result<(), RuntimeError> {
        let name = name.into();
        if ty == RuntimeType::Void {
            return Err(RuntimeError::CannotDeclareVoid(name));
        }
        let scope = self
            .scopes
            .last_mut()
            .expect("environment always has a root scope");
        if scope.contains_key(&name) {
            return Err(RuntimeError::DuplicateVariable(name));
        }
        scope.insert(
            name,
            Variable {
                ty,
                value: Value::default_for(ty),
            },
        );
        Ok(())
    }

    #[cfg(test)]
    pub fn define(&mut self, name: impl Into<String>, value: Value) -> Result<(), RuntimeError> {
        let name = name.into();
        let ty = value.runtime_type();
        if ty == RuntimeType::Void {
            return Err(RuntimeError::CannotDeclareVoid(name));
        }
        let scope = self
            .scopes
            .last_mut()
            .expect("environment always has a root scope");
        if scope.contains_key(&name) {
            return Err(RuntimeError::DuplicateVariable(name));
        }
        scope.insert(name, Variable { ty, value });
        Ok(())
    }

    /// Look up a variable from the innermost scope outwards.
    pub fn get(&self, name: &str) -> Result<&Value, RuntimeError> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
            .map(|variable| &variable.value)
            .ok_or_else(|| RuntimeError::UnknownVariable(name.to_owned()))
    }

    #[cfg(test)]
    pub fn variable(&self, name: &str) -> Result<&Variable, RuntimeError> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
            .ok_or_else(|| RuntimeError::UnknownVariable(name.to_owned()))
    }

    /// Assign a value to the nearest existing declaration.
    ///
    /// Assignment is deliberately not declaration: unknown names remain
    /// errors so that misspelled Floyd variables are never created silently.
    pub fn assign(&mut self, name: &str, value: Value) -> Result<(), RuntimeError> {
        let scope = self
            .scopes
            .iter_mut()
            .rev()
            .find(|scope| scope.contains_key(name))
            .ok_or_else(|| RuntimeError::UnknownVariable(name.to_owned()))?;
        let variable = scope
            .get_mut(name)
            .expect("scope was selected because it contains name");
        let actual = value.runtime_type();
        if actual == RuntimeType::Void {
            return Err(RuntimeError::CannotAssignVoid(name.to_owned()));
        }
        if variable.ty != actual {
            return Err(RuntimeError::TypeMismatch {
                name: name.to_owned(),
                expected: variable.ty,
                actual,
            });
        }
        variable.value = value;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declares_floyd_defaults_and_assigns_typed_values() {
        let mut env = Environment::new();
        env.declare("punkte", RuntimeType::Int).unwrap();
        env.declare("titel", RuntimeType::String).unwrap();
        env.declare("spieler", RuntimeType::Object).unwrap();
        assert_eq!(env.get("punkte"), Ok(&Value::Int(0)));
        assert_eq!(env.variable("punkte").unwrap().ty, RuntimeType::Int);
        assert_eq!(env.get("titel"), Ok(&Value::String(String::new())));
        assert_eq!(env.get("spieler"), Ok(&Value::Object(None)));
        env.assign("punkte", Value::Int(12)).unwrap();
        assert_eq!(env.get("punkte"), Ok(&Value::Int(12)));
    }

    #[test]
    fn represents_the_three_array_families_from_javafloyd() {
        let mut env = Environment::new();
        env.declare("zahlen", RuntimeType::IntArray).unwrap();
        env.declare("texte", RuntimeType::StringArray).unwrap();
        env.declare("objekte", RuntimeType::ObjectArray).unwrap();
        assert_eq!(env.get("zahlen"), Ok(&Value::IntArray(Vec::new())));
        assert_eq!(env.get("texte"), Ok(&Value::StringArray(Vec::new())));
        assert_eq!(env.get("objekte"), Ok(&Value::ObjectArray(Vec::new())));
    }

    #[test]
    fn nested_scope_shadows_then_restores_outer_variable() {
        let mut env = Environment::new();
        env.define("x", Value::Int(1)).unwrap();
        env.enter_scope();
        env.define("x", Value::Int(2)).unwrap();
        assert_eq!(env.get("x"), Ok(&Value::Int(2)));
        env.leave_scope().unwrap();
        assert_eq!(env.get("x"), Ok(&Value::Int(1)));
    }

    #[test]
    fn assignment_updates_nearest_existing_scope() {
        let mut env = Environment::new();
        env.define("score", Value::Int(1)).unwrap();
        env.enter_scope();
        env.assign("score", Value::Int(7)).unwrap();
        assert_eq!(env.get("score"), Ok(&Value::Int(7)));
        env.leave_scope().unwrap();
        assert_eq!(env.get("score"), Ok(&Value::Int(7)));
    }

    #[test]
    fn rejects_type_mismatch_and_void_storage() {
        let mut env = Environment::new();
        env.declare("score", RuntimeType::Int).unwrap();
        assert!(matches!(
            env.assign("score", Value::String("falsch".into())),
            Err(RuntimeError::TypeMismatch { .. })
        ));
        assert!(matches!(
            env.declare("nichts", RuntimeType::Void),
            Err(RuntimeError::CannotDeclareVoid(_))
        ));
        assert!(matches!(
            env.assign("score", Value::Void),
            Err(RuntimeError::CannotAssignVoid(_))
        ));
    }

    #[test]
    fn rejects_duplicate_local_and_unknown_variables() {
        let mut env = Environment::new();
        env.declare("x", RuntimeType::Int).unwrap();
        assert!(matches!(
            env.declare("x", RuntimeType::Int),
            Err(RuntimeError::DuplicateVariable(_))
        ));
        assert!(matches!(
            env.get("missing"),
            Err(RuntimeError::UnknownVariable(_))
        ));
    }

    #[test]
    fn cannot_pop_global_scope() {
        let mut env = Environment::new();
        assert_eq!(env.leave_scope(), Err(RuntimeError::CannotLeaveRootScope));
        assert_eq!(env.scope_depth(), 1);
    }
}
