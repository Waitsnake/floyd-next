//! Floyd's named-class model. In Floyd, a declared class is itself the unique
//! world object; `object` values are references to these class identities.
//! This registry is deliberately separate from Java-style instance creation.
use crate::parser::{Expr, Node};
use crate::runtime::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct ClassDef {
    /// Floyd class/world-object name.
    pub name: String,
    /// Optional direct base class.
    pub base: Option<String>,
    /// Whether this class may be instantiated as a world object.
    pub is_abstract: bool,
    /// Declared fields in source order.
    pub fields: Vec<(String, String, Option<Expr>, Option<Expr>)>,
    /// Methods indexed by their source name.
    pub methods: HashMap<String, Node>,
    /// Statements from the class body, executed during initialization.
    pub init_statements: Vec<Node>,
    /// Stable source-order index used for object handles.
    pub declaration_order: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    DuplicateClass(String),
    UnknownBase { class: String, base: String },
    InheritanceCycle(String),
    UnknownClass(String),
}
impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateClass(n) => write!(f, "Klasse '{n}' ist mehrfach deklariert"),
            Self::UnknownBase { class, base } => {
                write!(f, "Basisklasse '{base}' von '{class}' ist unbekannt")
            }
            Self::InheritanceCycle(n) => write!(f, "Vererbungsschleife bei Klasse '{n}'"),
            Self::UnknownClass(n) => write!(f, "unbekannte Klasse '{n}'"),
        }
    }
}
impl std::error::Error for ModelError {}

#[derive(Debug, Clone, Default)]
pub struct ClassRegistry {
    classes: Vec<ClassDef>,
    by_name: HashMap<String, usize>,
}
impl ClassRegistry {
    /// Build and validate the named-world-object registry from a parsed program.
    ///
    /// Floyd classes are not Java-style instance blueprints here: each concrete
    /// declaration represents one stable world object.
    pub fn from_program(items: &[Node]) -> Result<Self, ModelError> {
        let mut registry = Self::default();
        for item in items {
            if let Node::Class {
                name,
                base,
                is_abstract,
                members,
            } = item
            {
                if registry.by_name.contains_key(name) {
                    return Err(ModelError::DuplicateClass(name.clone()));
                }
                let mut fields = Vec::new();
                let mut methods = HashMap::new();
                let mut init_statements = Vec::new();
                for member in members {
                    match member {
                        Node::Variable { ty, declarators } => {
                            for d in declarators {
                                fields.push((
                                    d.name.clone(),
                                    ty.clone(),
                                    d.init.clone(),
                                    d.array_size.clone(),
                                ));
                            }
                        }
                        Node::Function { name, .. } => {
                            methods.insert(name.clone(), member.clone());
                        }
                        // Class-body statements execute during the class initialization phase.
                        other => init_statements.push(other.clone()),
                    }
                }
                let index = registry.classes.len();
                registry.by_name.insert(name.clone(), index);
                registry.classes.push(ClassDef {
                    name: name.clone(),
                    base: base.clone(),
                    is_abstract: *is_abstract,
                    fields,
                    methods,
                    init_statements,
                    declaration_order: index,
                });
            }
        }
        registry.validate_inheritance()?;
        Ok(registry)
    }
    /// Resolve a class by its exact Floyd source name.
    pub fn get(&self, name: &str) -> Result<&ClassDef, ModelError> {
        self.by_name
            .get(name)
            .map(|i| &self.classes[*i])
            .ok_or_else(|| ModelError::UnknownClass(name.into()))
    }
    /// Return classes in deterministic source declaration order.
    pub fn classes_in_declaration_order(&self) -> &[ClassDef] {
        &self.classes
    }
    /// Resolve a method on a class or one of its base classes.
    pub fn method(&self, class: &str, method: &str) -> Result<Option<&Node>, ModelError> {
        let mut current = Some(self.get(class)?);
        while let Some(def) = current {
            if let Some(found) = def.methods.get(method) {
                return Ok(Some(found));
            }
            current = match &def.base {
                Some(base) => Some(self.get(base)?),
                None => None,
            };
        }
        Ok(None)
    }
    #[cfg(test)]
    pub fn field(
        &self,
        class: &str,
        field: &str,
    ) -> Result<Option<&(String, String, Option<Expr>, Option<Expr>)>, ModelError> {
        let mut current = Some(self.get(class)?);
        while let Some(def) = current {
            if let Some(found) = def.fields.iter().find(|f| f.0 == field) {
                return Ok(Some(found));
            }
            current = match &def.base {
                Some(base) => Some(self.get(base)?),
                None => None,
            };
        }
        Ok(None)
    }
    /// Return the inheritance chain from the root base to `class`.
    pub fn inheritance_chain(&self, class: &str) -> Result<Vec<ClassDef>, ModelError> {
        let mut chain = Vec::new();
        let mut name = Some(class.to_owned());
        while let Some(current_name) = name {
            let def = self.get(&current_name)?.clone();
            name = def.base.clone();
            chain.push(def);
        }
        chain.reverse();
        Ok(chain)
    }
    fn validate_inheritance(&self) -> Result<(), ModelError> {
        for class in &self.classes {
            if let Some(base) = &class.base {
                if !self.by_name.contains_key(base) {
                    return Err(ModelError::UnknownBase {
                        class: class.name.clone(),
                        base: base.clone(),
                    });
                }
            }
            let mut seen = HashSet::new();
            let mut current = Some(class.name.as_str());
            while let Some(name) = current {
                if !seen.insert(name.to_owned()) {
                    return Err(ModelError::InheritanceCycle(class.name.clone()));
                }
                current = self.get(name)?.base.as_deref();
            }
        }
        Ok(())
    }
}

/// Convert a named world object into a stable Floyd object reference.
///
/// IDs are assigned in source declaration order, matching the registry's
/// deterministic ordering.
pub fn class_value(registry: &ClassRegistry, name: &str) -> Result<Value, ModelError> {
    let class = registry.get(name)?;
    Ok(Value::Object(Some(class.declaration_order as u64 + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lexer::lex, parser::parse};
    fn registry(src: &str) -> Result<ClassRegistry, ModelError> {
        let tokens = lex(src).unwrap();
        let program = parse(&tokens).unwrap();
        ClassRegistry::from_program(&program.items)
    }
    #[test]
    fn registers_named_world_classes_and_fields() {
        let r = registry("class lamp { int rounds=7; string title=\"Lampe\"; }").unwrap();
        assert_eq!(r.classes_in_declaration_order().len(), 1);
        assert_eq!(r.field("lamp", "rounds").unwrap().unwrap().1, "int");
        assert_eq!(class_value(&r, "lamp").unwrap(), Value::Object(Some(1)));
    }
    #[test]
    fn resolves_inherited_fields_and_methods() {
        let r = registry(
            "class base { int hp; int heal(int n){return(n);} } class hero:base { string name; }",
        )
        .unwrap();
        assert!(r.field("hero", "hp").unwrap().is_some());
        assert!(r.method("hero", "heal").unwrap().is_some());
    }
    #[test]
    fn rejects_unknown_bases_and_cycles() {
        assert!(matches!(
            registry("class child:missing {}"),
            Err(ModelError::UnknownBase { .. })
        ));
        assert!(matches!(
            registry("class a:b {} class b:a {}"),
            Err(ModelError::InheritanceCycle(_))
        ));
    }
    #[test]
    fn rejects_duplicate_class_names() {
        assert!(matches!(
            registry("class a {} class a {}"),
            Err(ModelError::DuplicateClass(_))
        ));
    }
}
