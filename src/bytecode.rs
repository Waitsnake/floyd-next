//! Low-level reader for the tagged code-element stream in `.floydc` files.
//!
//! This is intentionally small at first. It establishes the cursor and the
//! primitive encoding used by JavaFloyd (`TAG`, followed by quoted values).

use crate::bytecode_tags::CODE_TAGS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeNode {
    Integer(i32),
    String(String),
    VariableRef(String),
    IndexedVariable {
        position: i32,
        index: Option<Box<CodeNode>>,
        variable: String,
    },
    DynamicVariable {
        variable_id: i32,
        function_id: i32,
    },
    DynamicIndexedVariable {
        variable_id: i32,
        function_id: i32,
        position: i32,
        index: Option<Box<CodeNode>>,
        variable: String,
    },
    Object(i32),
    InternalFunction {
        tag: String,
        reference: Option<String>,
    },
    Assign {
        left: Box<CodeNode>,
        right: Box<CodeNode>,
    },
    Operator {
        tag: String,
        left: Box<CodeNode>,
        right: Box<CodeNode>,
    },
    Conditional {
        condition: Box<CodeNode>,
        when_true: Box<CodeNode>,
        when_false: Box<CodeNode>,
    },
    Has {
        attribute: String,
        reference: Option<String>,
    },
    In {
        container: Box<CodeNode>,
        reference: Option<String>,
    },
    ItemsCount {
        only_visible: bool,
        reference: Option<String>,
    },
    Super {
        base_class_id: i32,
        reference: Option<String>,
    },
    IsFirstSecond {
        kind: i32,
        reference: Option<String>,
    },
    With {
        add_attributes: Vec<String>,
        remove_attributes: Vec<String>,
        reference: Option<String>,
    },
    FunctionCall {
        name: String,
        function: Option<String>,
        object: Option<String>,
        caller: Option<String>,
        parameters: Vec<CodeNode>,
    },
    Write(Box<CodeNode>),
    Substitution {
        kind: i32,
        text: String,
        value: Option<Box<CodeNode>>,
    },
    If {
        condition: Box<CodeNode>,
        then_body: Vec<CodeNode>,
        else_body: Option<Vec<CodeNode>>,
    },
    For {
        init: Box<CodeNode>,
        condition: Box<CodeNode>,
        step: Box<CodeNode>,
        body: Vec<CodeNode>,
    },
    While {
        condition: Box<CodeNode>,
        body: Vec<CodeNode>,
    },
    DoLoop {
        condition: Box<CodeNode>,
        body: Vec<CodeNode>,
    },
    Fetch {
        variable: Box<CodeNode>,
        condition: Box<CodeNode>,
        scope: Box<CodeNode>,
        body: Vec<CodeNode>,
        empty_body: Vec<CodeNode>,
    },
    Increment {
        post: bool,
        operand: Box<CodeNode>,
    },
    Return {
        expression: Option<Box<CodeNode>>,
        result_variable: Option<Box<CodeNode>>,
    },
    Break,
    Halt(i32),
    Count,
    Toggle {
        attribute: String,
        reference: Option<String>,
    },
    SystemCall {
        tag: String,
        argument: Box<CodeNode>,
        reference: Option<String>,
    },
    RegisterTimer {
        start: bool,
        expression: Option<Box<CodeNode>>,
        reference: Option<String>,
    },
    RegisterDaemon {
        start: bool,
        reference: Option<String>,
    },
    Quit,
    Box(Box<CodeNode>),
    SetColor([Box<CodeNode>; 4]),
    ShowImage(Box<CodeNode>),
    IntArray(Vec<i32>),
    StringArray(Vec<String>),
    ObjectArray(Vec<i32>),
    Builtin {
        name: String,
        arguments: Vec<CodeNode>,
    },
    AddScores(Box<CodeNode>),
    SetTime {
        time: Box<CodeNode>,
        rate: Box<CodeNode>,
    },
    StatusLineFormat(Box<CodeNode>),
    GetKey,
    GetWord,
    FirstWord,
    Serial,
    Moves,
    Scores,
    PluralInside,
    Arguments {
        tag: String,
        arguments: Vec<CodeNode>,
    },
    Switch {
        condition: Box<CodeNode>,
        cases: Vec<CaseNode>,
        default: Option<CaseNode>,
    },
    ArrayInit {
        variable: Box<CodeNode>,
        size: Box<CodeNode>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseNode {
    pub value: Option<Box<CodeNode>>,
    pub body: Vec<CodeNode>,
}

pub struct CodeCursor<'a> {
    chars: Vec<char>,
    position: usize,
    _source: &'a str,
}

#[derive(Debug)]
pub struct FunctionBody {
    pub name: String,
    pub variable_groups: [Vec<String>; 6],
    pub parameter_ids: Vec<i32>,
    pub statement_count: usize,
    pub statements: Vec<CodeNode>,
}

#[derive(Debug)]
pub struct ClassBody {
    pub name: String,
    pub content: String,
    pub functions: Vec<FunctionBody>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceTables {
    pub variables: Vec<String>,
    pub classes: Vec<String>,
    pub functions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedReference {
    pub kind: char,
    pub id: i32,
    pub name: Option<String>,
}

impl ReferenceTables {
    pub fn resolve(&self, kind: char, id: i32) -> Option<String> {
        if id < 0 {
            return None;
        }
        let values = match kind {
            'V' => &self.variables,
            'C' => &self.classes,
            'F' => &self.functions,
            _ => return None,
        };
        values.get(id as usize).cloned()
    }

    /// Resolve every numeric reference occurring in a decoded node tree.
    ///
    /// The debug representation is deliberately used only as a compact
    /// traversal adapter here; the decoder remains independent of the model
    /// metadata and keeps its nodes lossless.
    pub fn resolve_nodes(&self, nodes: &[CodeNode]) -> Vec<ResolvedReference> {
        let mut result = Vec::new();
        for node in nodes {
            let text = format!("{node:?}");
            collect_reference_text(&text, self, &mut result);
        }
        result
    }
}

fn collect_reference_text(
    text: &str,
    tables: &ReferenceTables,
    output: &mut Vec<ResolvedReference>,
) {
    let mut rest = text;
    while let Some(index) = rest.find("variable ") {
        rest = &rest[index + "variable ".len()..];
        let digits = rest
            .chars()
            .take_while(|ch| ch.is_ascii_digit())
            .collect::<String>();
        if let Ok(id) = digits.parse::<i32>() {
            output.push(ResolvedReference {
                kind: 'V',
                id,
                name: tables.resolve('V', id),
            });
        }
        rest = &rest[digits.len()..];
    }
    for kind in ['C', 'F'] {
        let marker = format!("Some(\"{kind}");
        let mut rest = text;
        while let Some(index) = rest.find(&marker) {
            rest = &rest[index + marker.len()..];
            let digits = rest
                .chars()
                .take_while(|ch| ch.is_ascii_digit())
                .collect::<String>();
            if let Ok(id) = digits.parse::<i32>() {
                output.push(ResolvedReference {
                    kind,
                    id,
                    name: tables.resolve(kind, id),
                });
            }
            rest = &rest[digits.len()..];
        }
    }
    for (field, kind) in [
        ("function: Some(\"", 'F'),
        ("caller: Some(\"", 'F'),
        ("object: Some(\"", 'C'),
        ("base_class_id: ", 'C'),
        ("variable_id: ", 'V'),
        ("function_id: ", 'F'),
    ] {
        let mut rest = text;
        while let Some(index) = rest.find(field) {
            rest = &rest[index + field.len()..];
            let digits = rest
                .chars()
                .take_while(|ch| ch.is_ascii_digit() || *ch == '-')
                .collect::<String>();
            if let Ok(id) = digits.parse::<i32>() {
                output.push(ResolvedReference {
                    kind,
                    id,
                    name: tables.resolve(kind, id),
                });
            }
            rest = &rest[digits.len()..];
        }
    }
}

impl<'a> CodeCursor<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            chars: source.chars().collect(),
            position: 0,
            _source: source,
        }
    }

    pub fn position(&self) -> usize {
        self.position
    }

    pub fn read_char(&mut self) -> Result<char, String> {
        let ch = self
            .chars
            .get(self.position)
            .copied()
            .ok_or_else(|| "unerwartetes Ende des Codeelementstroms".to_string())?;
        self.position += 1;
        Ok(ch)
    }

    pub fn read_line(&mut self) -> Result<String, String> {
        let mut line = String::new();
        loop {
            let ch = self.read_char()?;
            if ch == '\n' {
                return Ok(line);
            }
            if ch != '\r' {
                line.push(ch);
            }
        }
    }

    pub fn read_tag(&mut self) -> Result<&'static str, String> {
        let mut tag = String::new();
        for _ in 0..3 {
            tag.push(self.read_char()?);
        }
        CODE_TAGS
            .iter()
            .find(|entry| entry.tag == tag)
            .map(|entry| entry.tag)
            .ok_or_else(|| {
                format!(
                    "unbekanntes Serialized-Codeelement {:?} an Zeichenposition {}",
                    tag,
                    self.position.saturating_sub(3)
                )
            })
    }

    pub fn read_quoted_string(&mut self) -> Result<String, String> {
        let mut value = String::new();
        loop {
            let ch = self.read_char()?;
            if ch == '"' {
                return Ok(value);
            }
            value.push(ch);
        }
    }

    pub fn read_quoted_number(&mut self) -> Result<i32, String> {
        let text = self.read_quoted_string()?;
        text.parse::<i32>().map_err(|_| {
            format!(
                "ungültige Zahl im Codeelement an Zeichenposition {}: {text:?}",
                self.position
            )
        })
    }

    pub fn read_node(&mut self) -> Result<CodeNode, String> {
        let tag = self.read_tag()?;
        match tag {
            "IVL" => Ok(CodeNode::Integer(self.read_quoted_number()?)),
            "SVL" => Ok(CodeNode::String(self.read_quoted_string()?)),
            "OVL" => Ok(CodeNode::Object(self.read_quoted_number()?)),
            "LOC" => Ok(self.read_internal_function("LOC")?),
            "ROO" | "GLG" | "USE" | "GEN" | "NAM" => Ok(self.read_internal_function(tag)?),
            "GSH" => {
                let casus = self.read_node()?;
                let article = self.read_node()?;
                Ok(CodeNode::Operator {
                    tag: "GSH".into(),
                    left: Box::new(casus),
                    right: Box::new(CodeNode::Operator {
                        tag: "GSH.article".into(),
                        left: Box::new(article),
                        right: Box::new(CodeNode::InternalFunction {
                            tag: "GSH".into(),
                            reference: self.read_internal_reference()?,
                        }),
                    }),
                })
            }
            "SUP" => Ok(CodeNode::Super {
                base_class_id: self.read_quoted_number()?,
                reference: self.read_internal_reference()?,
            }),
            "MOV" => {
                let object = self.read_node()?;
                let reference = self.read_internal_reference()?;
                Ok(CodeNode::Operator {
                    tag: "MOV".into(),
                    left: Box::new(object),
                    right: Box::new(CodeNode::InternalFunction {
                        tag: "MOV".into(),
                        reference,
                    }),
                })
            }
            "HAS" => {
                let attribute = self.read_quoted_string()?;
                let reference = self.read_internal_reference()?;
                Ok(CodeNode::Has {
                    attribute,
                    reference,
                })
            }
            "INF" => {
                let container = self.read_node()?;
                let reference = self.read_internal_reference()?;
                Ok(CodeNode::In {
                    container: Box::new(container),
                    reference,
                })
            }
            "ICT" => {
                let only_visible = match self.read_char()? {
                    'V' => true,
                    'A' => false,
                    marker => return Err(format!("ungültiger ItemsCount-Marker {:?}", marker)),
                };
                Ok(CodeNode::ItemsCount {
                    only_visible,
                    reference: self.read_internal_reference()?,
                })
            }
            "IFS" => Ok(CodeNode::IsFirstSecond {
                kind: self.read_quoted_number()?,
                reference: self.read_internal_reference()?,
            }),
            "WTH" => {
                let add_count = self.read_quoted_number()?;
                let mut add_attributes = Vec::with_capacity(add_count.max(0) as usize);
                for _ in 0..add_count {
                    add_attributes.push(self.read_quoted_string()?);
                }
                let remove_count = self.read_quoted_number()?;
                let mut remove_attributes = Vec::with_capacity(remove_count.max(0) as usize);
                for _ in 0..remove_count {
                    remove_attributes.push(self.read_quoted_string()?);
                }
                Ok(CodeNode::With {
                    add_attributes,
                    remove_attributes,
                    reference: self.read_internal_reference()?,
                })
            }
            "FCL" => {
                let name = self.read_quoted_string()?;
                let mut function = None;
                let mut object = None;
                let mut caller = None;
                let parameter_count = loop {
                    match self.read_char()? {
                        'F' => function = Some(self.read_quoted_number()?.to_string()),
                        'T' => object = Some(self.read_quoted_number()?.to_string()),
                        'C' => caller = Some(self.read_quoted_number()?.to_string()),
                        'P' => break self.read_quoted_number()?,
                        marker => return Err(format!("ungültiger FuncCall-Marker {:?}", marker)),
                    }
                };
                let mut parameters = Vec::with_capacity(parameter_count.max(0) as usize);
                for _ in 0..parameter_count {
                    parameters.push(self.read_node()?);
                }
                Ok(CodeNode::FunctionCall {
                    name,
                    function,
                    object,
                    caller,
                    parameters,
                })
            }
            "WRI" => Ok(CodeNode::Write(Box::new(self.read_node()?))),
            "SBS" => {
                let kind = self.read_quoted_number()?;
                let text = self.read_quoted_string()?;
                let value = if kind == 0 {
                    Some(Box::new(self.read_node()?))
                } else {
                    None
                };
                Ok(CodeNode::Substitution { kind, text, value })
            }
            "VRF" => Ok(CodeNode::VariableRef(self.read_variable_ref()?)),
            "IVR" => {
                let position = self.read_quoted_number()?;
                let index = match self.read_char()? {
                    'I' => Some(Box::new(self.read_node()?)),
                    'X' => None,
                    other => {
                        return Err(format!("ungültiger IndexedVarRef-Indexmarker {:?}", other))
                    }
                };
                let variable = self.read_variable_ref()?;
                Ok(CodeNode::IndexedVariable {
                    position,
                    index,
                    variable,
                })
            }
            "DYV" => Ok(CodeNode::DynamicVariable {
                variable_id: self.read_quoted_number()?,
                function_id: self.read_quoted_number()?,
            }),
            "DIR" => {
                let variable_id = self.read_quoted_number()?;
                let function_id = self.read_quoted_number()?;
                let position = self.read_quoted_number()?;
                let index = match self.read_char()? {
                    'I' => Some(Box::new(self.read_node()?)),
                    'X' => None,
                    other => {
                        return Err(format!(
                            "ungültiger DynIndexedVarRef-Indexmarker {:?}",
                            other
                        ))
                    }
                };
                let variable = self.read_variable_ref()?;
                Ok(CodeNode::DynamicIndexedVariable {
                    variable_id,
                    function_id,
                    position,
                    index,
                    variable,
                })
            }
            "ASS" => {
                let left = self.read_node()?;
                let right = self.read_node()?;
                Ok(CodeNode::Assign {
                    left: Box::new(left),
                    right: Box::new(right),
                })
            }
            "AAD" | "ADV" | "AMD" | "AML" | "ASU" | "BWA" | "BWO" | "DIV" | "DOT" | "EQU"
            | "GEQ" | "GTH" | "LAN" | "LEQ" | "LOR" | "LSH" | "LTH" | "MIN" | "MOD" | "MUL"
            | "NEQ" | "ADD" | "RSH" | "XOR" => {
                let left = self.read_node()?;
                let right = self.read_node()?;
                Ok(CodeNode::Operator {
                    tag: tag.to_string(),
                    left: Box::new(left),
                    right: Box::new(right),
                })
            }
            "XIF" => {
                let condition = self.read_node()?;
                let when_true = self.read_node()?;
                let when_false = self.read_node()?;
                Ok(CodeNode::Conditional {
                    condition: Box::new(condition),
                    when_true: Box::new(when_true),
                    when_false: Box::new(when_false),
                })
            }
            "IFC" => {
                let condition = self.read_node()?;
                self.read_line()?;
                let then_body = self.read_statement_list()?;
                let else_marker = self.read_line()?;
                let else_body = match else_marker.as_str() {
                    "X" => None,
                    "E" => Some(self.read_statement_list()?),
                    other => return Err(format!("ungültiger If-Else-Marker {:?}", other)),
                };
                Ok(CodeNode::If {
                    condition: Box::new(condition),
                    then_body,
                    else_body,
                })
            }
            "LOP" => {
                let init = self.read_node()?;
                let condition = self.read_node()?;
                let step = self.read_node()?;
                let body = self.read_statement_list()?;
                Ok(CodeNode::For {
                    init: Box::new(init),
                    condition: Box::new(condition),
                    step: Box::new(step),
                    body,
                })
            }
            "FET" => {
                let variable = self.read_node()?;
                let condition = self.read_node()?;
                let scope = self.read_node()?;
                let body = self.read_statement_list()?;
                let empty_body = self.read_statement_list()?;
                Ok(CodeNode::Fetch {
                    variable: Box::new(variable),
                    condition: Box::new(condition),
                    scope: Box::new(scope),
                    body,
                    empty_body,
                })
            }
            "WHL" => Ok(CodeNode::While {
                condition: Box::new(self.read_node()?),
                body: self.read_statement_list()?,
            }),
            "DLO" => Ok(CodeNode::DoLoop {
                condition: Box::new(self.read_node()?),
                body: self.read_statement_list()?,
            }),
            "INC" => {
                let post = match self.read_char()? {
                    '1' => true,
                    '0' => false,
                    other => return Err(format!("ungültiger Inkrementmarker {:?}", other)),
                };
                Ok(CodeNode::Increment {
                    post,
                    operand: Box::new(self.read_node()?),
                })
            }
            "DEC" => {
                let post = match self.read_char()? {
                    '1' => true,
                    '0' => false,
                    other => return Err(format!("ungültiger Dekrementmarker {:?}", other)),
                };
                Ok(CodeNode::Operator {
                    tag: format!("DEC(post={post})"),
                    left: Box::new(self.read_node()?),
                    right: Box::new(CodeNode::Integer(0)),
                })
            }
            "NOT" | "NEG" => Ok(CodeNode::Operator {
                tag: tag.to_string(),
                left: Box::new(self.read_node()?),
                right: Box::new(CodeNode::Integer(0)),
            }),
            "RET" => {
                let expression = match self.read_char()? {
                    '1' => Some(Box::new(self.read_node()?)),
                    '0' => None,
                    other => return Err(format!("ungültiger Return-Ausdrucksmarker {:?}", other)),
                };
                let result_variable = match self.read_char()? {
                    '1' => Some(Box::new(self.read_node()?)),
                    '0' => None,
                    other => return Err(format!("ungültiger Return-Zielmarker {:?}", other)),
                };
                Ok(CodeNode::Return {
                    expression,
                    result_variable,
                })
            }
            "BRK" => Ok(CodeNode::Break),
            "HLT" => Ok(CodeNode::Halt(self.read_quoted_number()?)),
            "CNT" => Ok(CodeNode::Count),
            "TOG" => Ok(CodeNode::Toggle {
                attribute: self.read_quoted_string()?,
                reference: self.read_internal_reference()?,
            }),
            "SLG" | "SSH" => {
                let argument = self.read_node()?;
                Ok(CodeNode::SystemCall {
                    tag: tag.to_string(),
                    argument: Box::new(argument),
                    reference: self.read_internal_reference()?,
                })
            }
            "RTI" => {
                let start = match self.read_char()? {
                    '1' => true,
                    '0' => false,
                    marker => return Err(format!("ungültiger Timer-Marker {:?}", marker)),
                };
                let expression = match self.read_char()? {
                    '1' => Some(Box::new(self.read_node()?)),
                    '0' => None,
                    marker => return Err(format!("ungültiger Timer-Ausdrucksmarker {:?}", marker)),
                };
                Ok(CodeNode::RegisterTimer {
                    start,
                    expression,
                    reference: self.read_internal_reference()?,
                })
            }
            "RGD" => {
                let start = match self.read_char()? {
                    '1' => true,
                    '0' => false,
                    marker => return Err(format!("ungültiger Daemon-Marker {:?}", marker)),
                };
                Ok(CodeNode::RegisterDaemon {
                    start,
                    reference: self.read_internal_reference()?,
                })
            }
            "QUT" => Ok(CodeNode::Quit),
            "BOX" => Ok(CodeNode::Box(Box::new(self.read_node()?))),
            "SCL" => Ok(CodeNode::SetColor([
                Box::new(self.read_node()?),
                Box::new(self.read_node()?),
                Box::new(self.read_node()?),
                Box::new(self.read_node()?),
            ])),
            "SIM" => Ok(CodeNode::ShowImage(Box::new(self.read_node()?))),
            "IAV" => {
                let count = self.read_quoted_number()?;
                let mut values = Vec::with_capacity(count.max(0) as usize);
                for _ in 0..count {
                    values.push(self.read_quoted_number()?);
                }
                Ok(CodeNode::IntArray(values))
            }
            "SAV" => {
                let count = self.read_quoted_number()?;
                let mut values = Vec::with_capacity(count.max(0) as usize);
                for _ in 0..count {
                    values.push(self.read_quoted_string()?);
                }
                Ok(CodeNode::StringArray(values))
            }
            "OAV" => {
                let count = self.read_quoted_number()?;
                let mut values = Vec::with_capacity(count.max(0) as usize);
                for _ in 0..count {
                    values.push(self.read_quoted_number()?);
                }
                Ok(CodeNode::ObjectArray(values))
            }
            "GTI" => Ok(CodeNode::Builtin {
                name: match self.read_quoted_number()? {
                    1 => "time",
                    2 => "day",
                    other => return Err(format!("ungültiger Zeit-Typ {other}")),
                }
                .into(),
                arguments: Vec::new(),
            }),
            "RND" => Ok(CodeNode::Builtin {
                name: "random".into(),
                arguments: vec![self.read_node()?],
            }),
            "SIZ" => Ok(CodeNode::Builtin {
                name: "sizeof".into(),
                arguments: vec![self.read_node()?],
            }),
            "SPL" => Ok(CodeNode::Builtin {
                name: "split".into(),
                arguments: vec![self.read_node()?, self.read_node()?],
            }),
            "SLN" => Ok(CodeNode::Builtin {
                name: "strLen".into(),
                arguments: vec![self.read_node()?],
            }),
            "SRS" => Ok(CodeNode::Builtin {
                name: "strrstr".into(),
                arguments: vec![self.read_node()?, self.read_node()?],
            }),
            "STR" => Ok(CodeNode::Builtin {
                name: "strstr".into(),
                arguments: vec![self.read_node()?, self.read_node()?],
            }),
            "ASC" => Ok(CodeNode::AddScores(Box::new(self.read_node()?))),
            "STI" => Ok(CodeNode::SetTime {
                time: Box::new(self.read_node()?),
                rate: Box::new(self.read_node()?),
            }),
            "SLF" => Ok(CodeNode::StatusLineFormat(Box::new(self.read_node()?))),
            "GKY" => Ok(CodeNode::GetKey),
            "GWO" => Ok(CodeNode::GetWord),
            "FWO" => Ok(CodeNode::FirstWord),
            "SER" => Ok(CodeNode::Serial),
            "MVS" => Ok(CodeNode::Moves),
            "SCO" => Ok(CodeNode::Scores),
            "PLI" => Ok(CodeNode::PluralInside),
            "SUS" | "MEN" | "SNO" | "PNO" | "SEP" => Ok(CodeNode::Arguments {
                tag: tag.to_string(),
                arguments: if tag == "SUS" {
                    vec![self.read_node()?, self.read_node()?, self.read_node()?]
                } else if tag == "MEN" {
                    vec![self.read_node()?, self.read_node()?]
                } else if tag == "PNO" {
                    vec![
                        self.read_node()?,
                        self.read_node()?,
                        CodeNode::InternalFunction {
                            tag: "PNO".into(),
                            reference: self.read_internal_reference()?,
                        },
                    ]
                } else if tag == "SEP" {
                    vec![self.read_node()?]
                } else {
                    vec![self.read_node()?]
                },
            }),
            "SWI" => {
                let condition = self.read_node()?;
                self.read_line()?;
                let case_count = self
                    .read_line()?
                    .parse::<usize>()
                    .map_err(|error| format!("ungültige Case-Anzahl: {error}"))?;
                let mut cases = Vec::with_capacity(case_count);
                for _ in 0..case_count {
                    cases.push(self.read_case()?);
                    self.read_line()?;
                }
                let default = match self.read_line()?.as_str() {
                    "X" => None,
                    "D" => Some(self.read_case()?),
                    marker => return Err(format!("ungültiger Switch-Default-Marker {marker:?}")),
                };
                Ok(CodeNode::Switch {
                    condition: Box::new(condition),
                    cases,
                    default,
                })
            }
            "ARI" => {
                let variable = self.read_node()?;
                let size = self.read_node()?;
                Ok(CodeNode::ArrayInit {
                    variable: Box::new(variable),
                    size: Box::new(size),
                })
            }
            tag => Err(format!(
                "Codeelement {tag} ist noch nicht dekodiert (Zeichenposition {})",
                self.position.saturating_sub(3)
            )),
        }
    }

    fn read_variable_ref(&mut self) -> Result<String, String> {
        let kind = self.read_char()?;
        let value = self.read_quoted_string()?;
        match kind {
            'V' => Ok(format!("variable {value}")),
            'N' => Ok(format!("name {value}")),
            other => Err(format!("ungültiger VarRef-Typ {:?}", other)),
        }
    }

    fn read_internal_function(&mut self, tag: &str) -> Result<CodeNode, String> {
        let reference = self.read_internal_reference()?;
        Ok(CodeNode::InternalFunction {
            tag: tag.to_string(),
            reference,
        })
    }

    fn read_internal_reference(&mut self) -> Result<Option<String>, String> {
        let marker = self.read_char()?;
        if marker == '#' {
            return Ok(None);
        }
        let value = self.read_quoted_number()?;
        Ok(Some(format!("{marker}{value}")))
    }

    pub(crate) fn read_statement_list(&mut self) -> Result<Vec<CodeNode>, String> {
        let count = self
            .read_line()?
            .parse::<usize>()
            .map_err(|error| format!("ungültige Statementanzahl: {error}"))?;
        let mut statements = Vec::with_capacity(count);
        for _ in 0..count {
            statements.push(self.read_node()?);
            self.read_line()?;
        }
        Ok(statements)
    }

    fn read_case(&mut self) -> Result<CaseNode, String> {
        if self.read_tag()? != "CAS" {
            return Err("Case-Liste enthält kein CAS-Element".into());
        }
        let value = match self.read_char()? {
            'V' => Some(Box::new(self.read_node()?)),
            'X' => None,
            marker => return Err(format!("ungültiger Case-Wertmarker {marker:?}")),
        };
        Ok(CaseNode {
            value,
            body: self.read_statement_list()?,
        })
    }

    /// Read one function body after the class/function content marker.
    ///
    /// Function-local variable names and parameter IDs are consumed here even
    /// though they are not yet resolved to the global serialized variable table.
    pub fn read_function_body(&mut self) -> Result<FunctionBody, String> {
        let name = self.read_line()?;
        let mut variable_counts = [0usize; 6];
        for count in &mut variable_counts {
            *count = self
                .read_line()?
                .parse::<usize>()
                .map_err(|error| format!("ungültige Variablenanzahl: {error}"))?;
        }
        let mut variable_groups: [Vec<String>; 6] = std::array::from_fn(|_| Vec::new());
        for (group, count) in variable_counts.into_iter().enumerate() {
            for _ in 0..count {
                variable_groups[group].push(self.read_line()?);
            }
        }
        let parameter_count = self
            .read_line()?
            .parse::<usize>()
            .map_err(|error| format!("ungültige Parameteranzahl: {error}"))?;
        let mut parameter_ids = Vec::with_capacity(parameter_count);
        for _ in 0..parameter_count {
            parameter_ids.push(
                self.read_line()?
                    .parse::<i32>()
                    .map_err(|error| format!("ungültige Parameterreferenz: {error}"))?,
            );
        }
        let statements = self.read_statement_list()?;
        Ok(FunctionBody {
            name,
            variable_groups,
            parameter_ids,
            statement_count: statements.len(),
            statements,
        })
    }

    /// Read one serialized class body. The class declaration itself was
    /// already read from the metadata section; the body starts with the class
    /// name, followed by its short/long-description line and function bodies.
    pub fn read_class_body(&mut self) -> Result<ClassBody, String> {
        let name = self.read_line()?.trim_end_matches(':').to_owned();
        let content = self.read_line()?;
        let function_count = self
            .read_line()?
            .parse::<usize>()
            .map_err(|error| format!("ungültige Funktionsanzahl der Klasse {name:?}: {error}"))?;
        let mut functions = Vec::with_capacity(function_count);
        for function_index in 0..function_count {
            functions.push(self.read_function_body().map_err(|error| {
                format!("Funktion {function_index} der Klasse {name:?}: {error}")
            })?);
        }
        Ok(ClassBody {
            name,
            content,
            functions,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nested_first_bytecode_element() {
        let mut cursor = CodeCursor::new(r#"ARIVRFV51"IVL16""#);
        assert_eq!(
            cursor.read_node().unwrap(),
            CodeNode::ArrayInit {
                variable: Box::new(CodeNode::VariableRef("variable 51".into())),
                size: Box::new(CodeNode::Integer(16)),
            }
        );
        assert_eq!(cursor.position(), 16);
    }

    #[test]
    fn rejects_unknown_tags_before_consuming_payload() {
        let mut cursor = CodeCursor::new("???");
        let error = cursor.read_node().unwrap_err();
        assert!(error.contains("unbekanntes Serialized-Codeelement"));
    }

    #[test]
    fn resolves_numeric_references_against_metadata_tables() {
        let tables = ReferenceTables {
            variables: vec!["actor".into()],
            classes: vec!["stdobject".into()],
            functions: vec!["main".into()],
        };
        let nodes = vec![CodeNode::VariableRef("variable 0".into())];
        assert_eq!(
            tables.resolve_nodes(&nodes),
            vec![ResolvedReference {
                kind: 'V',
                id: 0,
                name: Some("actor".into())
            }]
        );
    }
}
