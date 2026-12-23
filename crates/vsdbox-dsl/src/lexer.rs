use vsdbox_abi::Diagnostic;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub line: usize,
    pub col: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Literals & identifiers
    Ident(String),
    Int(i32),
    Float(f32),
    Str(String),

    // Punctuation
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Colon,
    Comma,
    Dot,
    DotDot,
    Pipe,
    At,
    Arrow,    // ->
    FatArrow, // =>
    Eq,       // =
    EqEq,     // ==
    NotEq,    // !=
    Lt,       // <
    LtEq,     // <=
    Gt,       // >
    GtEq,     // >=
    AndAnd,   // &&
    OrOr,     // ||
    Bang,     // !
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Semi,

    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub fn tokenize(src: &str) -> Result<Vec<Token>, Diagnostic> {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut col = 1usize;
    let mut tokens = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];
        // Whitespace
        if b == b' ' || b == b'\t' || b == b'\r' {
            i += 1;
            col += 1;
            continue;
        }
        if b == b'\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        // Line comment
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        let span = Span { line, col };

        // String literal
        if b == b'"' {
            i += 1;
            col += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < bytes.len() {
                let c = bytes[i];
                if c == b'"' {
                    i += 1;
                    col += 1;
                    closed = true;
                    break;
                }
                if c == b'\\' && i + 1 < bytes.len() {
                    let next = bytes[i + 1];
                    match next {
                        b'n' => s.push('\n'),
                        b't' => s.push('\t'),
                        b'"' => s.push('"'),
                        b'\\' => s.push('\\'),
                        other => s.push(other as char),
                    }
                    i += 2;
                    col += 2;
                    continue;
                }
                if c == b'\n' {
                    break;
                }
                let ch = src[i..].chars().next().unwrap();
                s.push(ch);
                i += ch.len_utf8();
                col += 1;
            }
            if !closed {
                return Err(Diagnostic::error(
                    "E_UNTERMINATED_STRING",
                    "unterminated string literal",
                    Some(span.line),
                    Some(span.col),
                    Some("Close the string literal with '\"' before the end of line".to_string()),
                ));
            }
            tokens.push(Token { kind: TokenKind::Str(s), span });
            continue;
        }

        // Number literal (int or float)
        if b.is_ascii_digit() {
            let start = i;
            let mut is_float = false;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
                col += 1;
            }
            if i < bytes.len() && bytes[i] == b'.' && !(i + 1 < bytes.len() && bytes[i + 1] == b'.') {
                is_float = true;
                i += 1;
                col += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                    col += 1;
                }
            }
            let text = &src[start..i];
            if is_float {
                let val: f32 = text.parse().map_err(|_| {
                    Diagnostic::error(
                        "E_BAD_NUMBER",
                        format!("invalid float literal '{}'", text),
                        Some(span.line),
                        Some(span.col),
                        None,
                    )
                })?;
                tokens.push(Token { kind: TokenKind::Float(val), span });
            } else {
                let val: i32 = text.parse().map_err(|_| {
                    Diagnostic::error(
                        "E_BAD_NUMBER",
                        format!("invalid integer literal '{}'", text),
                        Some(span.line),
                        Some(span.col),
                        None,
                    )
                })?;
                tokens.push(Token { kind: TokenKind::Int(val), span });
            }
            continue;
        }

        // Identifier / keyword
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Ident(src[start..i].to_string()),
                span,
            });
            continue;
        }

        // Two-character tokens
        let two = if i + 1 < bytes.len() { Some((b, bytes[i + 1])) } else { None };
        let matched_two = match two {
            Some((b'.', b'.')) => Some(TokenKind::DotDot),
            Some((b'-', b'>')) => Some(TokenKind::Arrow),
            Some((b'=', b'>')) => Some(TokenKind::FatArrow),
            Some((b'=', b'=')) => Some(TokenKind::EqEq),
            Some((b'!', b'=')) => Some(TokenKind::NotEq),
            Some((b'<', b'=')) => Some(TokenKind::LtEq),
            Some((b'>', b'=')) => Some(TokenKind::GtEq),
            Some((b'&', b'&')) => Some(TokenKind::AndAnd),
            Some((b'|', b'|')) => Some(TokenKind::OrOr),
            _ => None,
        };
        if let Some(kind) = matched_two {
            tokens.push(Token { kind, span });
            i += 2;
            col += 2;
            continue;
        }

        // Single-character tokens
        let kind = match b {
            b'{' => TokenKind::LBrace,
            b'}' => TokenKind::RBrace,
            b'(' => TokenKind::LParen,
            b')' => TokenKind::RParen,
            b'[' => TokenKind::LBracket,
            b']' => TokenKind::RBracket,
            b':' => TokenKind::Colon,
            b',' => TokenKind::Comma,
            b'.' => TokenKind::Dot,
            b'|' => TokenKind::Pipe,
            b'@' => TokenKind::At,
            b'=' => TokenKind::Eq,
            b'<' => TokenKind::Lt,
            b'>' => TokenKind::Gt,
            b'!' => TokenKind::Bang,
            b'+' => TokenKind::Plus,
            b'-' => TokenKind::Minus,
            b'*' => TokenKind::Star,
            b'/' => TokenKind::Slash,
            b'%' => TokenKind::Percent,
            b';' => TokenKind::Semi,
            other => {
                return Err(Diagnostic::error(
                    "E_UNEXPECTED_CHAR",
                    format!("unexpected character '{}'", other as char),
                    Some(span.line),
                    Some(span.col),
                    Some("Remove or escape this character".to_string()),
                ));
            }
        };
        tokens.push(Token { kind, span });
        i += 1;
        col += 1;
    }

    tokens.push(Token {
        kind: TokenKind::Eof,
        span: Span { line, col },
    });
    Ok(tokens)
}
