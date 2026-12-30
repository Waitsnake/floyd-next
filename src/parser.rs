//! Recursive-descent parser for the common Floyd statement and expression syntax.
//! This is an incremental parser: unknown serialized constructs produce a location-aware
//! error rather than being silently accepted.
use crate::lexer::{Kind, Token};

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    /// Top-level declarations and statements in source order.
    pub items: Vec<Node>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Class {
        name: String,
        base: Option<String>,
        is_abstract: bool,
        members: Vec<Node>,
    },
    Function {
        return_type: String,
        name: String,
        params: Vec<(String, String)>,
        body: Box<Node>,
    },
    Block(Vec<Node>),
    Variable {
        ty: String,
        declarators: Vec<Declarator>,
    },
    If {
        condition: Expr,
        then_branch: Box<Node>,
        else_branch: Option<Box<Node>>,
    },
    While {
        condition: Expr,
        body: Box<Node>,
    },
    DoWhile {
        body: Box<Node>,
        condition: Expr,
    },
    For {
        init: Option<Expr>,
        condition: Option<Expr>,
        step: Option<Expr>,
        body: Box<Node>,
    },
    Switch {
        value: Expr,
        body: Box<Node>,
    },
    /// Floyd object iteration/filter construct: fetch (item, predicate, mode) { ... }
    Fetch {
        args: Vec<Expr>,
        body: Box<Node>,
    },
    Case(Option<Expr>),
    Default,
    Return(Option<Expr>),
    Break,
    Expression(Expr),
    Empty,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Declarator {
    /// Declared variable name.
    pub name: String,
    /// Optional array-size expression.
    pub array_size: Option<Expr>,
    /// Optional initializer expression.
    pub init: Option<Expr>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Identifier(String),
    Integer(String),
    String(String),
    Bool(bool),
    Null,
    Unary {
        op: Kind,
        value: Box<Expr>,
    },
    Binary {
        left: Box<Expr>,
        op: Kind,
        right: Box<Expr>,
    },
    Conditional {
        condition: Box<Expr>,
        yes: Box<Expr>,
        no: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    Member {
        object: Box<Expr>,
        name: String,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    List(Vec<Expr>),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Human-readable parser diagnostic.
    pub message: String,
    /// One-based source line at which parsing failed.
    pub line: usize,
    /// One-based source column at which parsing failed.
    pub column: usize,
}
impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

/// Parse a token stream into Floyd's abstract syntax tree.
///
/// Unsupported or malformed syntax is reported as an error with the location
/// of the current token; it is never silently discarded.
pub fn parse(tokens: &[Token]) -> Result<Program, ParseError> {
    Parser { tokens, pos: 0 }.program()
}
struct Parser<'a> {
    // The parser borrows lexer output; AST nodes own their resulting data.
    tokens: &'a [Token],
    // Current token index. It remains at EOF after the stream ends.
    pos: usize,
}
impl<'a> Parser<'a> {
    /// Return the current token, clamping at EOF for diagnostic safety.
    fn current(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)]
    }
    /// Test the current token without consuming it.
    fn at(&self, k: &Kind) -> bool {
        &self.current().kind == k
    }
    /// Look ahead without changing the parser position.
    fn peek_kind(&self, offset: usize) -> &Kind {
        &self.tokens[(self.pos + offset).min(self.tokens.len() - 1)].kind
    }
    /// Consume one token; EOF is intentionally sticky.
    fn advance(&mut self) -> Token {
        let t = self.current().clone();
        if !self.at(&Kind::Eof) {
            self.pos += 1;
        }
        t
    }
    /// Construct a location-aware parser error at the current token.
    fn error<T>(&self, msg: impl Into<String>) -> Result<T, ParseError> {
        Err(ParseError {
            message: msg.into(),
            line: self.current().line,
            column: self.current().column,
        })
    }
    /// Consume a token only when it has the requested kind.
    fn eat(&mut self, k: &Kind) -> bool {
        if self.at(k) {
            self.advance();
            true
        } else {
            false
        }
    }
    /// Consume the requested token kind or report the expected/actual pair.
    fn expect(&mut self, k: &Kind) -> Result<Token, ParseError> {
        if self.at(k) {
            Ok(self.advance())
        } else {
            self.error(format!(
                "erwartet {}, gefunden {}",
                k.name(),
                self.current().kind.name()
            ))
        }
    }
    /// Parse a user-defined identifier; keywords are never accepted as names.
    fn identifier(&mut self) -> Result<String, ParseError> {
        if self.at(&Kind::Identifier) {
            Ok(self.advance().lexeme)
        } else {
            self.error("Bezeichner erwartet")
        }
    }
    /// Parse all top-level declarations until the synthetic EOF token.
    fn program(mut self) -> Result<Program, ParseError> {
        let mut items = Vec::new();
        while !self.at(&Kind::Eof) {
            // Some archived Floyd adventures contain one redundant closing
            // brace after a complete top-level class. Serialized Floyd tolerated
            // this in source projects; accept it only at program scope.
            if self.eat(&Kind::RBrace) {
                continue;
            }
            items.push(self.declaration_or_statement()?);
        }
        Ok(Program { items })
    }
    /// Dispatch a top-level or class-body item to the appropriate grammar rule.
    fn declaration_or_statement(&mut self) -> Result<Node, ParseError> {
        if self.eat(&Kind::Class) {
            // Floyd supports abstract classes using the modifier after `class`:
            // `class abstract stdobject { ... }`.
            let is_abstract = self.at(&Kind::Identifier) && self.current().lexeme == "abstract";
            if is_abstract {
                self.advance();
            }
            let name = self.identifier()?;
            // Serialized Floyd supports single inheritance: class child:parent { ... }
            let base = if self.eat(&Kind::Colon) {
                Some(self.identifier()?)
            } else {
                None
            };
            self.expect(&Kind::LBrace)?;
            let mut members = Vec::new();
            while !self.at(&Kind::RBrace) && !self.at(&Kind::Eof) {
                members.push(self.declaration_or_statement()?);
            }
            self.expect(&Kind::RBrace)?;
            return Ok(Node::Class {
                name,
                base,
                is_abstract,
                members,
            });
        }
        if self.is_type() {
            return self.typed_declaration();
        }
        self.statement()
    }
    /// Floyd has built-in scalar types and user-defined object types.
    fn is_type(&self) -> bool {
        matches!(self.current().kind, Kind::Int|Kind::StringType|Kind::Void)
            // User-defined types (notably `object`) are identifiers in Floyd.
            || (self.at(&Kind::Identifier) && self.peek_kind(1) == &Kind::Identifier)
    }
    /// Parse either a function declaration or one or more variable declarators.
    fn typed_declaration(&mut self) -> Result<Node, ParseError> {
        let ty = self.advance().lexeme;
        let name = self.identifier()?;
        if self.eat(&Kind::LParen) {
            let mut params = Vec::new();
            if !self.at(&Kind::RParen) {
                loop {
                    if !self.is_type() && !self.at(&Kind::Identifier) {
                        return self.error("Parametertyp erwartet");
                    }
                    // Floyd permits user-defined/object types in parameter lists.
                    let pty = self.advance().lexeme;
                    let pname = self.identifier()?;
                    params.push((pty, pname));
                    if !self.eat(&Kind::Comma) {
                        break;
                    }
                }
            }
            self.expect(&Kind::RParen)?;
            let body = Box::new(self.statement()?);
            return Ok(Node::Function {
                return_type: ty,
                name,
                params,
                body,
            });
        }
        let mut declarators = Vec::new();
        let mut current_name = name;
        loop {
            let array_size = if self.eat(&Kind::LBracket) {
                // Dynamic arrays in serialized Floyd are declared with empty
                // brackets (e.g. `string parts[];`). Represent their initial
                // capacity as zero; assignment may later replace the array.
                let size = if self.at(&Kind::RBracket) {
                    Expr::Integer("0".into())
                } else {
                    self.expression(1)?
                };
                self.expect(&Kind::RBracket)?;
                Some(size)
            } else {
                None
            };
            let init = if self.eat(&Kind::Assign) {
                Some(self.expression(1)?)
            } else {
                None
            };
            declarators.push(Declarator {
                name: current_name,
                array_size,
                init,
            });
            if !self.eat(&Kind::Comma) {
                break;
            }
            current_name = self.identifier()?;
        }
        self.expect(&Kind::Semicolon)?;
        Ok(Node::Variable { ty, declarators })
    }
    /// Parse control flow, blocks, declarations, or expression statements.
    fn statement(&mut self) -> Result<Node, ParseError> {
        // `fetch` is a native Floyd construct, not an ordinary function call.
        // Its arguments are commonly (object, predicate, mode), but we keep
        // the argument list general because older programs vary in arity.
        if self.eat(&Kind::Fetch) {
            self.expect(&Kind::LParen)?;
            let mut args = Vec::new();
            if !self.at(&Kind::RParen) {
                loop {
                    args.push(self.expression(1)?);
                    if !self.eat(&Kind::Comma) {
                        break;
                    }
                }
            }
            self.expect(&Kind::RParen)?;
            let body = Box::new(self.statement()?);
            return Ok(Node::Fetch { args, body });
        }
        if self.eat(&Kind::LBrace) {
            let mut body = Vec::new();
            while !self.at(&Kind::RBrace) && !self.at(&Kind::Eof) {
                body.push(self.declaration_or_statement()?);
            }
            self.expect(&Kind::RBrace)?;
            return Ok(Node::Block(body));
        }
        if self.eat(&Kind::If) {
            self.expect(&Kind::LParen)?;
            let condition = self.expression(1)?;
            self.expect(&Kind::RParen)?;
            let then_branch = Box::new(self.statement()?);
            let else_branch = if self.eat(&Kind::Else) {
                Some(Box::new(self.statement()?))
            } else {
                None
            };
            return Ok(Node::If {
                condition,
                then_branch,
                else_branch,
            });
        }
        if self.eat(&Kind::While) {
            self.expect(&Kind::LParen)?;
            let condition = self.expression(1)?;
            self.expect(&Kind::RParen)?;
            return Ok(Node::While {
                condition,
                body: Box::new(self.statement()?),
            });
        }
        if self.eat(&Kind::Do) {
            let body = Box::new(self.statement()?);
            self.expect(&Kind::While)?;
            self.expect(&Kind::LParen)?;
            let condition = self.expression(1)?;
            self.expect(&Kind::RParen)?;
            self.expect(&Kind::Semicolon)?;
            return Ok(Node::DoWhile { body, condition });
        }
        if self.eat(&Kind::For) {
            self.expect(&Kind::LParen)?;
            let init = if self.at(&Kind::Semicolon) {
                None
            } else {
                Some(self.expression(1)?)
            };
            self.expect(&Kind::Semicolon)?;
            let condition = if self.at(&Kind::Semicolon) {
                None
            } else {
                Some(self.expression(1)?)
            };
            self.expect(&Kind::Semicolon)?;
            let step = if self.at(&Kind::RParen) {
                None
            } else {
                Some(self.expression(1)?)
            };
            self.expect(&Kind::RParen)?;
            return Ok(Node::For {
                init,
                condition,
                step,
                body: Box::new(self.statement()?),
            });
        }
        if self.eat(&Kind::Switch) {
            self.expect(&Kind::LParen)?;
            let value = self.expression(1)?;
            self.expect(&Kind::RParen)?;
            return Ok(Node::Switch {
                value,
                body: Box::new(self.statement()?),
            });
        }
        if self.eat(&Kind::Case) {
            let value = if self.at(&Kind::Semicolon) || self.at(&Kind::Colon) {
                None
            } else {
                Some(self.expression(1)?)
            };
            if !self.eat(&Kind::Semicolon) {
                self.expect(&Kind::Colon)?;
            }
            return Ok(Node::Case(value));
        }
        if self.eat(&Kind::Default) {
            if !self.eat(&Kind::Semicolon) {
                self.expect(&Kind::Colon)?;
            }
            return Ok(Node::Default);
        }
        if self.eat(&Kind::Return) {
            let value = if self.at(&Kind::Semicolon) {
                None
            } else {
                Some(self.expression(1)?)
            };
            self.expect(&Kind::Semicolon)?;
            return Ok(Node::Return(value));
        }
        if self.eat(&Kind::Break) {
            self.expect(&Kind::Semicolon)?;
            return Ok(Node::Break);
        }
        if self.eat(&Kind::Semicolon) {
            return Ok(Node::Empty);
        }
        if self.is_type() {
            return self.typed_declaration();
        }
        let expr = self.expression(1)?;
        self.expect(&Kind::Semicolon)?;
        Ok(Node::Expression(expr))
    }
    /// Parse an expression using precedence climbing.
    ///
    /// `min_prec` prevents a recursive right-hand expression from consuming
    /// operators belonging to an outer expression.
    fn expression(&mut self, min_prec: u8) -> Result<Expr, ParseError> {
        let mut left = self.prefix()?;
        loop {
            // Postfix operations bind more tightly than all infix operators.
            if 15 >= min_prec {
                if self.eat(&Kind::LParen) {
                    let mut args = Vec::new();
                    if !self.at(&Kind::RParen) {
                        loop {
                            args.push(self.expression(1)?);
                            if !self.eat(&Kind::Comma) {
                                break;
                            }
                        }
                    }
                    self.expect(&Kind::RParen)?;
                    left = Expr::Call {
                        callee: Box::new(left),
                        args,
                    };
                    continue;
                }
                if self.eat(&Kind::Dot) {
                    let name = self.identifier()?;
                    left = Expr::Member {
                        object: Box::new(left),
                        name,
                    };
                    continue;
                }
                if self.eat(&Kind::LBracket) {
                    let index = self.expression(1)?;
                    self.expect(&Kind::RBracket)?;
                    left = Expr::Index {
                        object: Box::new(left),
                        index: Box::new(index),
                    };
                    continue;
                }
                if self.eat(&Kind::PlusPlus) {
                    left = Expr::Unary {
                        op: Kind::PlusPlus,
                        value: Box::new(left),
                    };
                    continue;
                }
                if self.eat(&Kind::MinusMinus) {
                    left = Expr::Unary {
                        op: Kind::MinusMinus,
                        value: Box::new(left),
                    };
                    continue;
                }
            }
            if self.at(&Kind::Question) && min_prec <= 2 {
                self.advance();
                let yes = self.expression(1)?;
                self.expect(&Kind::Colon)?;
                let no = self.expression(2)?;
                left = Expr::Conditional {
                    condition: Box::new(left),
                    yes: Box::new(yes),
                    no: Box::new(no),
                };
                continue;
            }
            let Some((prec, right_assoc)) = precedence(&self.current().kind) else {
                break;
            };
            if prec < min_prec {
                break;
            }
            let op = self.advance().kind;
            let right = self.expression(if right_assoc { prec } else { prec + 1 })?;
            left = Expr::Binary {
                left: Box::new(left),
                op,
                right: Box::new(right),
            };
        }
        Ok(left)
    }
    fn prefix(&mut self) -> Result<Expr, ParseError> {
        if matches!(
            self.current().kind,
            Kind::Not
                | Kind::BitNot
                | Kind::Minus
                | Kind::Plus
                | Kind::PlusPlus
                | Kind::MinusMinus
                | Kind::BitAnd
                | Kind::Star
        ) {
            let op = self.advance().kind;
            return Ok(Expr::Unary {
                op,
                value: Box::new(self.expression(14)?),
            });
        }
        let t = self.advance();
        match t.kind {
            Kind::Identifier | Kind::Verb | Kind::Write | Kind::Halt | Kind::Quit => {
                Ok(Expr::Identifier(t.lexeme))
            }
            Kind::Integer => Ok(Expr::Integer(t.lexeme)),
            Kind::String => Ok(Expr::String(t.lexeme)),
            Kind::True => Ok(Expr::Bool(true)),
            Kind::False => Ok(Expr::Bool(false)),
            Kind::Null => Ok(Expr::Null),
            Kind::LParen => {
                let first = self.expression(1)?;
                if self.eat(&Kind::Comma) {
                    let mut values = vec![first];
                    loop {
                        values.push(self.expression(1)?);
                        if !self.eat(&Kind::Comma) {
                            break;
                        }
                    }
                    self.expect(&Kind::RParen)?;
                    Ok(Expr::List(values))
                } else {
                    self.expect(&Kind::RParen)?;
                    Ok(first)
                }
            }
            _ => self.error(format!("Ausdruck erwartet, gefunden {}", t.kind.name())),
        }
    }
}
fn precedence(k: &Kind) -> Option<(u8, bool)> {
    use Kind::*;
    Some(match k {
        Assign | PlusAssign | MinusAssign | StarAssign | SlashAssign | PercentAssign => (1, true),
        Or => (3, false),
        And => (4, false),
        BitOr => (5, false),
        BitXor => (6, false),
        BitAnd => (7, false),
        Eq | Ne => (8, false),
        Lt | Le | Gt | Ge => (9, false),
        Shl | Shr => (10, false),
        Plus | Minus => (11, false),
        Star | Slash | Percent => (12, false),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;
    #[test]
    fn tolerates_redundant_closing_brace_at_program_scope() {
        let tokens = lex("class room {} } void main(){} }").unwrap();
        assert!(parse(&tokens).is_ok());
    }

    #[test]
    fn parses_function_and_class_methods() {
        let src="int test(object x) { return(1); } class hero { int onAction(int action) { return(1); } }";
        let tokens = lex(src).unwrap();
        let p = parse(&tokens).unwrap();
        assert_eq!(p.items.len(), 2);
    }
    #[test]
    fn parses_serialized_switch_case_syntax() {
        let src = "int f(int x) { switch(x) { case(1); return(1); default; return(0); } }";
        assert!(parse(&lex(src).unwrap()).is_ok());
    }
    #[test]
    fn parses_floyd_verb_and_write_calls() {
        let src = "verb(\"gehe\", ACTION, 0); void main() { write(\"Hallo\"); }";
        assert!(parse(&lex(src).unwrap()).is_ok());
    }
    #[test]
    fn parses_floyd_fetch_blocks() {
        let src = r#"void main() { fetch (x, x.in(c) && !x.has(hidden) && x!=player, 0) { write(x); } fetch(x, x.isfirst(), 0) {} }"#;
        assert!(parse(&lex(src).unwrap()).is_ok());
    }
    #[test]
    fn parses_inheritance_and_object_declarations() {
        let src = "class spieler:stdcreature { object ziel; }";
        assert!(parse(&lex(src).unwrap()).is_ok());
    }
    #[test]
    fn parses_abstract_class_modifier() {
        let src = "class abstract stdobject { object key; }";
        let program = parse(&lex(src).unwrap()).unwrap();
        match &program.items[0] {
            Node::Class {
                name, is_abstract, ..
            } => {
                assert_eq!(name, "stdobject");
                assert!(*is_abstract);
            }
            other => panic!("Klasse erwartet, erhalten: {other:?}"),
        }
    }
    #[test]
    fn parses_serialized_multiple_and_array_declarations() {
        let src = "void main() { int a,b; int werte[3]=(1,2,3); string x=\"a\", y; }";
        assert!(parse(&lex(src).unwrap()).is_ok());
    }
}
