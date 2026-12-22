use crate::error::{LuaRustError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Ident,
    Number,
    Str,
    Char,
    Lifetime,
    Punct,
    Newline,
    Comment,
    Shebang,
    Eof,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub text: String,
    /// 1-based line of the first character.
    pub line: usize,
    /// 1-based column of the first character.
    pub col: usize,
    /// Length in characters (approximate for multi-line tokens).
    pub len: usize,
}

impl Token {
    pub fn synthetic(kind: TokenKind, text: impl Into<String>) -> Self {
        Self {
            kind,
            text: text.into(),
            line: 0,
            col: 0,
            len: 0,
        }
    }

    pub fn is_punct(&self, s: &str) -> bool {
        self.kind == TokenKind::Punct && self.text == s
    }

    pub fn is_ident(&self, s: &str) -> bool {
        self.kind == TokenKind::Ident && self.text == s
    }

    pub fn is_eof(&self) -> bool {
        self.kind == TokenKind::Eof
    }
}

/// Tokenize LuaRust source. Comments are preserved as tokens; whitespace other
/// than newlines is discarded. Newlines are significant at statement level.
pub fn lex(source: &str) -> Result<Vec<Token>> {
    let mut lexer = Lexer::new(source);
    lexer.run()
}

struct Lexer {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    col: usize,
}

impl Lexer {
    fn new(source: &str) -> Self {
        let mut chars: Vec<char> = source.chars().collect();
        if chars.first() == Some(&'\u{feff}') {
            chars.remove(0);
        }
        Self {
            chars,
            pos: 0,
            line: 1,
            col: 1,
        }
    }

    fn peek(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn text_between(&self, start: usize) -> String {
        self.chars[start..self.pos].iter().collect()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek(0)?;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(c)
    }

    fn starts_with(&self, s: &str) -> bool {
        s.chars()
            .enumerate()
            .all(|(i, c)| self.peek(i) == Some(c))
    }

    fn make_token(&self, kind: TokenKind, start: usize, line: usize, col: usize) -> Token {
        let text = self.text_between(start);
        let len = if line == self.line {
            (self.col - col).max(1)
        } else {
            text.chars().take_while(|c| *c != '\n').count().max(1)
        };
        Token {
            kind,
            text,
            line,
            col,
            len,
        }
    }

    fn run(&mut self) -> Result<Vec<Token>> {
        let mut tokens = Vec::new();
        if self.pos == 0
            && self.peek(0) == Some('#')
            && self.peek(1) == Some('!')
            && self.peek(2) != Some('[')
        {
            let start = self.pos;
            let line = self.line;
            let col = self.col;
            while let Some(ch) = self.peek(0) {
                if ch == '\n' || ch == '\r' {
                    break;
                }
                self.bump();
            }
            tokens.push(self.make_token(TokenKind::Shebang, start, line, col));
        }
        while let Some(c) = self.peek(0) {
            let start = self.pos;
            let line = self.line;
            let col = self.col;

            if c == '\r' || c == '\n' {
                if c == '\r' && self.peek(1) == Some('\n') {
                    // Emit a single newline token for CRLF.
                    self.pos += 2;
                    self.line += 1;
                    self.col = 1;
                    tokens.push(Token {
                        kind: TokenKind::Newline,
                        text: "\n".to_string(),
                        line,
                        col,
                        len: 1,
                    });
                } else {
                    self.bump();
                    if c == '\r' {
                        self.line += 1;
                        self.col = 1;
                    }
                    tokens.push(Token {
                        kind: TokenKind::Newline,
                        text: "\n".to_string(),
                        line,
                        col,
                        len: 1,
                    });
                }
                continue;
            }

            if c == ' ' || c == '\t' || c == '\u{000b}' || c == '\u{000c}' {
                self.bump();
                continue;
            }

            // Comments: Lua (--, --[[ ]]) and Rust (//, /* */) styles.
            if c == '-' && self.peek(1) == Some('-') {
                self.lex_comment(start, line, col, LuaComment::LuaLine)?;
                tokens.push(self.make_token(TokenKind::Comment, start, line, col));
                continue;
            }
            if c == '/' && self.peek(1) == Some('/') {
                self.lex_comment(start, line, col, LuaComment::Line)?;
                tokens.push(self.make_token(TokenKind::Comment, start, line, col));
                continue;
            }
            if c == '/' && self.peek(1) == Some('*') {
                self.lex_block_comment(start, line, col)?;
                tokens.push(self.make_token(TokenKind::Comment, start, line, col));
                continue;
            }

            if c == '"' {
                self.lex_string(0, start, line, col)?;
                tokens.push(self.make_token(TokenKind::Str, start, line, col));
                continue;
            }

            if c == 'b' && self.peek(1) == Some('"')
                || c == 'c' && self.peek(1) == Some('"')
            {
                self.lex_string(1, start, line, col)?;
                tokens.push(self.make_token(TokenKind::Str, start, line, col));
                continue;
            }
            if c == 'b' && self.peek(1) == Some('\'') {
                self.lex_char_literal(1, start, line, col)?;
                tokens.push(self.make_token(TokenKind::Char, start, line, col));
                continue;
            }

            // Raw strings: r"..", r#".."#, br#".."#, cr#".."#.
            if c == 'r' {
                if let Some(hashes) = self.raw_string_hashes_at(1) {
                    self.lex_raw_string(1, hashes, start, line, col)?;
                    tokens.push(self.make_token(TokenKind::Str, start, line, col));
                    continue;
                }
            }
            if (c == 'b' || c == 'c') && self.peek(1) == Some('r') {
                if let Some(hashes) = self.raw_string_hashes_at(2) {
                    self.lex_raw_string(2, hashes, start, line, col)?;
                    tokens.push(self.make_token(TokenKind::Str, start, line, col));
                    continue;
                }
            }

            if c == '\'' {
                if self.char_literal_ahead() {
                    self.lex_char_literal(0, start, line, col)?;
                    tokens.push(self.make_token(TokenKind::Char, start, line, col));
                } else if self.single_quoted_lua_string_ahead(tokens.last()) {
                    let s = self.lex_single_quoted_string(line, col)?;
                    tokens.push(Token {
                        kind: TokenKind::Str,
                        text: s,
                        line,
                        col,
                        len: (self.col.saturating_sub(col)).max(1),
                    });
                } else {
                    self.lex_lifetime(start, line, col)?;
                    tokens.push(self.make_token(TokenKind::Lifetime, start, line, col));
                }
                continue;
            }

            // Raw identifier r#name.
            if c == 'r' && self.peek(1) == Some('#') && self.peek(2).is_some_and(is_ident_start) {
                self.bump();
                self.bump();
                while self.peek(0).is_some_and(is_ident_continue) {
                    self.bump();
                }
                tokens.push(self.make_token(TokenKind::Ident, start, line, col));
                continue;
            }

            if is_ident_start(c) {
                self.bump();
                while self.peek(0).is_some_and(is_ident_continue) {
                    self.bump();
                }
                tokens.push(self.make_token(TokenKind::Ident, start, line, col));
                continue;
            }

            if c.is_ascii_digit() {
                self.lex_number();
                tokens.push(self.make_token(TokenKind::Number, start, line, col));
                continue;
            }

            if let Some(punct) = self.match_punct() {
                for _ in 0..punct.chars().count() {
                    self.bump();
                }
                tokens.push(self.make_token(TokenKind::Punct, start, line, col));
                continue;
            }

            return Err(LuaRustError::at(
                format!("karakter tidak dikenal: '{}'", c),
                line,
                col,
                1,
            ));
        }

        tokens.push(Token {
            kind: TokenKind::Eof,
            text: String::new(),
            line: self.line,
            col: self.col,
            len: 0,
        });
        Ok(tokens)
    }

    fn lex_comment(&mut self, _start: usize, line: usize, col: usize, kind: LuaComment) -> Result<()> {
        match kind {
            LuaComment::LuaLine => {
                // Long comment: --[=*[ ... ]=*]
                if self.peek(2) == Some('[') {
                    let mut i = 3;
                    let mut level = 0;
                    while self.peek(i) == Some('=') {
                        level += 1;
                        i += 1;
                    }
                    if self.peek(i) == Some('[') {
                        for _ in 0..(i + 1) {
                            self.bump();
                        }
                        loop {
                            if self.peek(0).is_none() {
                                return Err(LuaRustError::at(
                                    "komentar blok tidak ditutup: tambahkan ]]",
                                    line,
                                    col,
                                    2,
                                ));
                            }
                            if self.peek(0) == Some(']') {
                                let mut j = 1;
                                let mut eq = 0;
                                while eq < level && self.peek(j) == Some('=') {
                                    eq += 1;
                                    j += 1;
                                }
                                if eq == level && self.peek(j) == Some(']') {
                                    for _ in 0..=j {
                                        self.bump();
                                    }
                                    return Ok(());
                                }
                            }
                            self.bump();
                        }
                    }
                }
                while let Some(ch) = self.peek(0) {
                    if ch == '\n' || ch == '\r' {
                        break;
                    }
                    self.bump();
                }
                Ok(())
            }
            LuaComment::Line => {
                while let Some(ch) = self.peek(0) {
                    if ch == '\n' || ch == '\r' {
                        break;
                    }
                    self.bump();
                }
                Ok(())
            }
        }
    }

    fn lex_block_comment(&mut self, _start: usize, line: usize, col: usize) -> Result<()> {
        // Rust block comments nest.
        let mut depth = 0usize;
        loop {
            if self.peek(0).is_none() {
                return Err(LuaRustError::at(
                    "komentar blok tidak ditutup: tambahkan */",
                    line,
                    col,
                    2,
                ));
            }
            if self.peek(0) == Some('/') && self.peek(1) == Some('*') {
                self.bump();
                self.bump();
                depth += 1;
            } else if self.peek(0) == Some('*') && self.peek(1) == Some('/') {
                self.bump();
                self.bump();
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Ok(());
                }
            } else {
                self.bump();
            }
        }
    }

    fn raw_string_hashes_at(&self, offset: usize) -> Option<usize> {
        let mut i = offset;
        let mut hashes = 0;
        while self.peek(i) == Some('#') {
            hashes += 1;
            i += 1;
        }
        if self.peek(i) == Some('"') {
            Some(hashes)
        } else {
            None
        }
    }

    fn lex_raw_string(
        &mut self,
        prefix_len: usize,
        hashes: usize,
        _start: usize,
        line: usize,
        col: usize,
    ) -> Result<()> {
        for _ in 0..prefix_len {
            self.bump();
        }
        for _ in 0..hashes {
            self.bump();
        }
        self.bump(); // opening quote
        loop {
            if self.peek(0).is_none() {
                return Err(LuaRustError::at(
                    "string mentah tidak ditutup",
                    line,
                    col,
                    1,
                ));
            }
            if self.peek(0) == Some('"') {
                let mut ok = true;
                for j in 0..hashes {
                    if self.peek(1 + j) != Some('#') {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    for _ in 0..(1 + hashes) {
                        self.bump();
                    }
                    return Ok(());
                }
            }
            self.bump();
        }
    }

    fn lex_string(
        &mut self,
        prefix_len: usize,
        _start: usize,
        line: usize,
        col: usize,
    ) -> Result<()> {
        for _ in 0..prefix_len {
            self.bump();
        }
        self.bump(); // opening quote
        loop {
            match self.peek(0) {
                None => {
                    return Err(LuaRustError::at("string tidak ditutup", line, col, 1));
                }
                Some('\\') => {
                    self.bump();
                    if self.peek(0).is_none() {
                        return Err(LuaRustError::at("string tidak ditutup", line, col, 1));
                    }
                    self.bump();
                }
                Some('"') => {
                    self.bump();
                    return Ok(());
                }
                Some(_) => {
                    self.bump();
                }
            }
        }
    }

    fn char_literal_ahead(&self) -> bool {
        // 'x' or '\...'
        if self.peek(1) == Some('\\') {
            return true;
        }
        match (self.peek(1), self.peek(2)) {
            (Some(_), Some('\'')) => true,
            _ => false,
        }
    }

    fn lex_char_literal(
        &mut self,
        prefix_len: usize,
        _start: usize,
        line: usize,
        col: usize,
    ) -> Result<()> {
        for _ in 0..prefix_len {
            self.bump();
        }
        self.bump(); // opening quote
        loop {
            match self.peek(0) {
                None => {
                    return Err(LuaRustError::at(
                        "literal karakter tidak ditutup",
                        line,
                        col,
                        1,
                    ));
                }
                Some('\\') => {
                    self.bump();
                    if self.peek(0).is_none() {
                        return Err(LuaRustError::at(
                            "literal karakter tidak ditutup",
                            line,
                            col,
                            1,
                        ));
                    }
                    self.bump();
                }
                Some('\n') | Some('\r') => {
                    return Err(LuaRustError::at(
                        "literal karakter tidak ditutup",
                        line,
                        col,
                        1,
                    ));
                }
                Some('\'') => {
                    self.bump();
                    return Ok(());
                }
                Some(_) => {
                    self.bump();
                }
            }
        }
    }

    fn single_quoted_lua_string_ahead(&self, prev: Option<&Token>) -> bool {
        // Never treat Rust lifetimes like `&'a str` or `<'a, 'b>` as Lua strings.
        if let Some(p) = prev {
            if p.is_punct("&") || p.is_punct("<") {
                return false;
            }
        }
        // Empty single-quoted string '' is definitely Lua.
        if self.peek(1) == Some('\'') {
            return true;
        }
        let mut i = 1usize;
        while let Some(ch) = self.peek(i) {
            if ch == '\n' || ch == '\r' {
                return false;
            }
            if ch == '\\' {
                i += 2;
                continue;
            }
            if ch == '\'' {
                // Closing quote immediately followed by an ident char means lifetime pair, not string.
                return !self.peek(i + 1).is_some_and(is_ident_start);
            }
            i += 1;
        }
        false
    }

    fn lex_single_quoted_string(&mut self, line: usize, col: usize) -> Result<String> {
        self.bump(); // opening '
        let mut out = String::with_capacity(16);
        out.push('"');
        loop {
            match self.peek(0) {
                None | Some('\n') | Some('\r') => {
                    return Err(LuaRustError::at("string tidak ditutup", line, col, 1));
                }
                Some('\\') => {
                    self.bump();
                    match self.peek(0) {
                        Some('\'') => {
                            self.bump();
                            out.push('\'');
                        }
                        Some('"') => {
                            self.bump();
                            out.push_str("\\\"");
                        }
                        Some(esc) => {
                            self.bump();
                            out.push('\\');
                            out.push(esc);
                        }
                        None => return Err(LuaRustError::at("string tidak ditutup", line, col, 1)),
                    }
                }
                Some('"') => {
                    self.bump();
                    out.push_str("\\\"");
                }
                Some('\'') => {
                    self.bump();
                    out.push('"');
                    return Ok(out);
                }
                Some(ch) => {
                    self.bump();
                    out.push(ch);
                }
            }
        }
    }

    fn lex_lifetime(&mut self, _start: usize, line: usize, col: usize) -> Result<()> {
        self.bump(); // '
        if !self.peek(0).is_some_and(is_ident_start) {
            return Err(LuaRustError::at(
                "lifetime tidak valid setelah tanda '",
                line,
                col,
                1,
            ));
        }
        while self.peek(0).is_some_and(is_ident_continue) {
            self.bump();
        }
        Ok(())
    }

    fn lex_number(&mut self) {
        let mut last = '\0';
        while let Some(ch) = self.peek(0) {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                last = ch;
                self.bump();
            } else if ch == '.' && self.peek(1).is_some_and(|d| d.is_ascii_digit()) {
                last = '.';
                self.bump();
            } else if (ch == '+' || ch == '-') && (last == 'e' || last == 'E') {
                last = ch;
                self.bump();
            } else {
                break;
            }
        }
    }

    fn match_punct(&self) -> Option<&'static str> {
        const PUNCTS: &[&str] = &[
            "<<=", ">>=", "..=", "...", "::", "->", "=>", "==", "!=", "<=", ">=", "&&", "||",
            "<<", ">>", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "..", "~=", "+", "-", "*",
            "/", "%", "=", "<", ">", "!", "&", "|", "^", "~", "?", ".", ",", ";", ":", "(", ")",
            "[", "]", "{", "}", "#", "@", "$", "\\",
        ];
        PUNCTS.iter().copied().find(|p| self.starts_with(p))
    }
}

enum LuaComment {
    LuaLine,
    Line,
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(src).unwrap().into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn lexes_basic_tokens() {
        let toks = lex("local x = 0..=10 -- hi\n").unwrap();
        let texts: Vec<_> = toks
            .iter()
            .filter(|t| t.kind != TokenKind::Eof)
            .map(|t| t.text.as_str())
            .collect();
        assert_eq!(
            texts,
            vec!["local", "x", "=", "0", "..=", "10", "-- hi", "\n"]
        );
    }

    #[test]
    fn lexes_strings_chars_lifetimes_and_raw_strings() {
        assert_eq!(
            kinds(r###" "a\"b" 'x' '\n' 'a let 'b r#"raw"# br##"x"## "###),
            vec![
                TokenKind::Str,
                TokenKind::Char,
                TokenKind::Char,
                TokenKind::Lifetime,
                TokenKind::Ident,
                TokenKind::Lifetime,
                TokenKind::Str,
                TokenKind::Str,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn lexes_lua_block_comment() {
        let toks = lex("--[[ hello\nworld ]] local x").unwrap();
        assert_eq!(toks[0].kind, TokenKind::Comment);
        assert_eq!(toks[1].text, "local");
        assert_eq!(toks[1].line, 2);
    }

    #[test]
    fn reports_unclosed_string() {
        let err = lex("\"abc").unwrap_err();
        assert!(err.message.contains("tidak ditutup"));
    }
}
