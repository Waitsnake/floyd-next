//! Unicode-aware lexer for the original Floyd surface syntax.
//! This is milestone 1: tokenization only; parsing and execution follow.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Identifier,
    Integer,
    String,
    Int,
    StringType,
    Void,
    Class,
    If,
    Else,
    While,
    Do,
    For,
    Switch,
    Case,
    Default,
    Return,
    Break,
    Halt,
    Quit,
    Include,
    Define,
    Verb,
    Write,
    Fetch,
    True,
    False,
    Null,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Comma,
    Semicolon,
    Dot,
    Question,
    Colon,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Assign,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Not,
    BitAnd,
    BitOr,
    BitXor,
    BitNot,
    Shl,
    Shr,
    PlusAssign,
    MinusAssign,
    StarAssign,
    SlashAssign,
    PercentAssign,
    PlusPlus,
    MinusMinus,
    Eof,
}

impl Kind {
    /// Return the diagnostic spelling used when displaying this token kind.
    pub fn name(&self) -> &'static str {
        use Kind::*;
        match self {
            Identifier => "IDENT",
            Integer => "INTEGER",
            String => "STRING",
            Int => "int",
            StringType => "string",
            Void => "void",
            Class => "class",
            If => "if",
            Else => "else",
            While => "while",
            Do => "do",
            For => "for",
            Switch => "switch",
            Case => "case",
            Default => "default",
            Return => "return",
            Break => "break",
            Halt => "halt",
            Quit => "quit",
            Include => "#include",
            Define => "#define",
            Verb => "verb",
            Write => "write",
            Fetch => "fetch",
            True => "true",
            False => "false",
            Null => "NULL",
            LParen => "(",
            RParen => ")",
            LBrace => "{",
            RBrace => "}",
            LBracket => "[",
            RBracket => "]",
            Comma => ",",
            Semicolon => ";",
            Dot => ".",
            Question => "?",
            Colon => ":",
            Plus => "+",
            Minus => "-",
            Star => "*",
            Slash => "/",
            Percent => "%",
            Assign => "=",
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            And => "&&",
            Or => "||",
            Not => "!",
            BitAnd => "&",
            BitOr => "|",
            BitXor => "^",
            BitNot => "~",
            Shl => "<<",
            Shr => ">>",
            PlusAssign => "+=",
            MinusAssign => "-=",
            StarAssign => "*=",
            SlashAssign => "/=",
            PercentAssign => "%=",
            PlusPlus => "++",
            MinusMinus => "--",
            Eof => "EOF",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// Syntactic category of the token.
    pub kind: Kind,
    /// Exact source spelling, including the contents of literals.
    pub lexeme: String,
    /// One-based source line.
    pub line: usize,
    /// One-based Unicode character column.
    pub column: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexError {
    /// Human-readable lexer diagnostic.
    pub message: String,
    /// One-based source line at which lexing failed.
    pub line: usize,
    /// One-based Unicode character column at which lexing failed.
    pub column: usize,
}
impl std::fmt::Display for LexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

struct Scanner {
    // Work on Unicode scalar values so German identifiers keep useful source
    // positions instead of exposing byte offsets to the parser.
    chars: Vec<char>,
    // Current character index in `chars`.
    pos: usize,
    // One-based source location maintained by `advance`.
    line: usize,
    col: usize,
    // Tokens are accumulated before the EOF marker is appended.
    tokens: Vec<Token>,
}
impl Scanner {
    /// Create a scanner positioned at the first source character.
    fn new(src: &str) -> Self {
        Self {
            chars: src.chars().collect(),
            pos: 0,
            line: 1,
            col: 1,
            tokens: vec![],
        }
    }
    fn peek(&self) -> char {
        self.chars.get(self.pos).copied().unwrap_or('\0')
    }
    fn peek2(&self) -> char {
        self.chars.get(self.pos + 1).copied().unwrap_or('\0')
    }
    fn advance(&mut self) -> char {
        let c = self.peek();
        if c != '\0' {
            self.pos += 1;
            if c == '\n' {
                self.line += 1;
                self.col = 1;
            } else {
                self.col += 1;
            }
        }
        c
    }
    /// Add the source range `[start, self.pos)` as one token.
    fn add(&mut self, kind: Kind, start: usize, line: usize, col: usize) {
        let lexeme: String = self.chars[start..self.pos].iter().collect();
        self.tokens.push(Token {
            kind,
            lexeme,
            line,
            column: col,
        });
    }
    fn err<T>(&self, msg: &str, line: usize, col: usize) -> Result<T, LexError> {
        Err(LexError {
            message: msg.into(),
            line,
            column: col,
        })
    }
    /// Scan the complete input using longest-match handling for operators.
    ///
    /// Comments and whitespace are discarded; grammatical validation belongs
    /// to the parser.
    fn run(mut self) -> Result<Vec<Token>, LexError> {
        while self.peek() != '\0' {
            let c = self.peek();
            if c.is_whitespace() {
                self.advance();
                continue;
            }
            let start = self.pos;
            let line = self.line;
            let col = self.col;
            if c == '/' && self.peek2() == '/' {
                while self.peek() != '\n' && self.peek() != '\0' {
                    self.advance();
                }
                continue;
            }
            if c == '/' && self.peek2() == '*' {
                self.advance();
                self.advance();
                let mut closed = false;
                while self.peek() != '\0' {
                    if self.peek() == '*' && self.peek2() == '/' {
                        self.advance();
                        self.advance();
                        closed = true;
                        break;
                    }
                    self.advance();
                }
                if !closed {
                    return self.err("nicht abgeschlossener Blockkommentar", line, col);
                }
                continue;
            }
            if c == '#' {
                // Keep preprocessor directives as tokens for lexer diagnostics.
                self.advance();
                while self.peek().is_alphabetic() {
                    self.advance();
                }
                let word: String = self.chars[start..self.pos].iter().collect();
                let kind = match word.as_str() {
                    "#include" => Kind::Include,
                    "#define" => Kind::Define,
                    _ => {
                        return self.err(
                            &format!("unbekannte Präprozessor-Direktive {}", word),
                            line,
                            col,
                        )
                    }
                };
                self.add(kind, start, line, col);
                continue;
            }
            if c.is_ascii_digit() {
                // Signs are operators in Floyd, so integer tokens contain
                // decimal digits only.
                self.advance();
                while self.peek().is_ascii_digit() {
                    self.advance();
                }
                self.add(Kind::Integer, start, line, col);
                continue;
            }
            if c.is_alphabetic() || c == '_' {
                // Collect the complete Unicode identifier before classifying
                // keywords such as `class`, `return`, and `fetch`.
                self.advance();
                while self.peek().is_alphanumeric() || self.peek() == '_' {
                    self.advance();
                }
                let word: String = self.chars[start..self.pos].iter().collect();
                let kind = match word.as_str() {
                    "int" => Kind::Int,
                    "string" => Kind::StringType,
                    "void" => Kind::Void,
                    "class" => Kind::Class,
                    "if" => Kind::If,
                    "else" => Kind::Else,
                    "while" => Kind::While,
                    "do" => Kind::Do,
                    "for" => Kind::For,
                    "switch" => Kind::Switch,
                    "case" => Kind::Case,
                    "default" => Kind::Default,
                    "return" => Kind::Return,
                    "break" => Kind::Break,
                    "halt" => Kind::Halt,
                    "quit" => Kind::Quit,
                    "verb" => Kind::Verb,
                    "write" => Kind::Write,
                    "fetch" => Kind::Fetch,
                    "true" => Kind::True,
                    "false" => Kind::False,
                    "NULL" => Kind::Null,
                    _ => Kind::Identifier,
                };
                self.add(kind, start, line, col);
                continue;
            }
            if c == '"' {
                // Serialized Floyd does not treat backslashes as quote escapes.
                self.advance();
                let mut closed = false;
                while self.peek() != '\0' {
                    // In serialized Floyd, backslashes inside strings are ordinary
                    // text/formatting markers. In particular, \" does NOT
                    // escape the quote: the quote still terminates the string.
                    if self.peek() == '"' {
                        self.advance();
                        closed = true;
                        break;
                    }
                    self.advance();
                }
                if !closed {
                    return self.err("nicht abgeschlossene Zeichenkette", line, col);
                }
                self.add(Kind::String, start, line, col);
                continue;
            }
            let pair = match (c, self.peek2()) {
                ('=', '=') => Some(Kind::Eq),
                ('!', '=') => Some(Kind::Ne),
                ('<', '=') => Some(Kind::Le),
                ('>', '=') => Some(Kind::Ge),
                ('&', '&') => Some(Kind::And),
                ('|', '|') => Some(Kind::Or),
                ('<', '<') => Some(Kind::Shl),
                ('>', '>') => Some(Kind::Shr),
                ('+', '=') => Some(Kind::PlusAssign),
                ('-', '=') => Some(Kind::MinusAssign),
                ('*', '=') => Some(Kind::StarAssign),
                ('/', '=') => Some(Kind::SlashAssign),
                ('%', '=') => Some(Kind::PercentAssign),
                ('+', '+') => Some(Kind::PlusPlus),
                ('-', '-') => Some(Kind::MinusMinus),
                _ => None,
            };
            if let Some(k) = pair {
                // Check two-character operators before their one-character
                // prefixes (`==` before `=`, `++` before `+`, and so on).
                self.advance();
                self.advance();
                self.add(k, start, line, col);
                continue;
            }
            let kind = match c {
                '(' => Kind::LParen,
                ')' => Kind::RParen,
                '{' => Kind::LBrace,
                '}' => Kind::RBrace,
                '[' => Kind::LBracket,
                ']' => Kind::RBracket,
                ',' => Kind::Comma,
                ';' => Kind::Semicolon,
                '.' => Kind::Dot,
                '?' => Kind::Question,
                ':' => Kind::Colon,
                '+' => Kind::Plus,
                '-' => Kind::Minus,
                '*' => Kind::Star,
                '/' => Kind::Slash,
                '%' => Kind::Percent,
                '=' => Kind::Assign,
                '<' => Kind::Lt,
                '>' => Kind::Gt,
                '!' => Kind::Not,
                '&' => Kind::BitAnd,
                '|' => Kind::BitOr,
                '^' => Kind::BitXor,
                '~' => Kind::BitNot,
                _ => return self.err(&format!("unerwartetes Zeichen {:?}", c), line, col),
            };
            self.advance();
            self.add(kind, start, line, col);
        }
        self.tokens.push(Token {
            kind: Kind::Eof,
            lexeme: String::new(),
            line: self.line,
            column: self.col,
        });
        Ok(self.tokens)
    }
}
/// Tokenize Floyd source text without applying syntactic or semantic rules.
///
/// The lexer is Unicode-aware and preserves token positions for parser and
/// runtime diagnostics.
pub fn lex(source: &str) -> Result<Vec<Token>, LexError> {
    Scanner::new(source).run()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognizes_floyd_types_and_unicode_identifiers() {
        let ts = lex("int größe; string text = \"Grüße\";").unwrap();
        assert_eq!(ts[0].kind, Kind::Int);
        assert_eq!(ts[1].lexeme, "größe");
        assert_eq!(ts[6].lexeme, "\"Grüße\"");
    }
    #[test]
    fn handles_comments() {
        let ts = lex("/* hi */ int x; // there\nx++;").unwrap();
        assert_eq!(ts.iter().filter(|t| t.kind == Kind::Int).count(), 1);
        assert_eq!(ts.iter().filter(|t| t.kind == Kind::PlusPlus).count(), 1);
    }
    #[test]
    fn serialized_backslashes_do_not_escape_quotes() {
        let source = r#"s="Ich kenne das Wort \"+lastWord+"\ nicht.";"#;
        let ts = lex(source).unwrap();
        assert_eq!(ts.iter().filter(|t| t.kind == Kind::String).count(), 2);
        assert_eq!(ts.iter().filter(|t| t.kind == Kind::Plus).count(), 2);
    }
    #[test]
    fn reports_unclosed_string() {
        assert!(lex("string s = \"oops").is_err());
    }
}
