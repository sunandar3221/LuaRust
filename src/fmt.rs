use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};

use crate::lexer::{Token, TokenKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Rust expression formatting: `<` and `>` are spaced as comparisons.
    Expr,
    /// Rust type/header formatting: `<` and `>` are tight for generics.
    Type,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Word(String),
    Op(String),
}

impl Piece {
    fn text(&self) -> &str {
        match self {
            Piece::Word(s) | Piece::Op(s) => s,
        }
    }
}

/// Render a `proc_macro2::TokenStream` as readable single-line Rust.
pub fn format_token_stream(ts: TokenStream, mode: Mode) -> String {
    let mut pieces = Vec::new();
    flatten_stream(ts, &mut pieces);
    join_pieces(&pieces, mode)
}

/// Render lexed LuaRust tokens as Rust, translating Lua operator aliases.
pub fn format_luars_tokens(tokens: &[Token], mode: Mode) -> String {
    let mut pieces = Vec::new();
    for tok in tokens {
        match tok.kind {
            TokenKind::Ident => match tok.text.as_str() {
                "and" => pieces.push(Piece::Op("&&".into())),
                "or" => pieces.push(Piece::Op("||".into())),
                "not" => pieces.push(Piece::Op("!".into())),
                _ => pieces.push(Piece::Word(tok.text.clone())),
            },
            TokenKind::Punct => {
                let text = if tok.text == "~=" {
                    "!=".to_string()
                } else {
                    tok.text.clone()
                };
                pieces.push(Piece::Op(text));
            }
            TokenKind::Number
            | TokenKind::Str
            | TokenKind::Char
            | TokenKind::Lifetime => pieces.push(Piece::Word(tok.text.clone())),
            TokenKind::Newline | TokenKind::Comment | TokenKind::Shebang | TokenKind::Eof => {}
        }
    }
    join_pieces(&pieces, mode)
}

/// Render lexed tokens as raw Rust without translating Lua operator aliases.
/// Used for `macro_rules!` bodies where tokens must be preserved verbatim.
pub fn format_raw_tokens(tokens: &[Token], mode: Mode) -> String {
    let mut pieces = Vec::new();
    for tok in tokens {
        match tok.kind {
            TokenKind::Ident
            | TokenKind::Number
            | TokenKind::Str
            | TokenKind::Char
            | TokenKind::Lifetime => pieces.push(Piece::Word(tok.text.clone())),
            TokenKind::Punct => pieces.push(Piece::Op(tok.text.clone())),
            TokenKind::Newline | TokenKind::Comment | TokenKind::Shebang | TokenKind::Eof => {}
        }
    }
    join_pieces(&pieces, mode)
}

fn flatten_stream(ts: TokenStream, out: &mut Vec<Piece>) {
    let mut iter = ts.into_iter().peekable();
    while let Some(tt) = iter.next() {
        match tt {
            TokenTree::Ident(ident) => out.push(Piece::Word(ident.to_string())),
            TokenTree::Literal(lit) => out.push(Piece::Word(lit.to_string())),
            TokenTree::Group(group) => {
                let (open, close) = match group.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Brace => ("{", "}"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::None => ("", ""),
                };
                if !open.is_empty() {
                    out.push(Piece::Op(open.to_string()));
                }
                flatten_stream(group.stream(), out);
                if !close.is_empty() {
                    out.push(Piece::Op(close.to_string()));
                }
            }
            TokenTree::Punct(punct) => {
                let mut text = String::new();
                text.push(punct.as_char());
                let mut spacing = punct.spacing();
                while spacing == Spacing::Joint {
                    match iter.peek() {
                        Some(TokenTree::Punct(next)) => {
                            text.push(next.as_char());
                            spacing = next.spacing();
                            iter.next();
                        }
                        _ => break,
                    }
                }
                out.push(Piece::Op(text));
            }
        }
    }
}

fn is_control_word(word: &str) -> bool {
    matches!(
        word,
        "if" | "else"
            | "while"
            | "for"
            | "in"
            | "match"
            | "return"
            | "let"
            | "mut"
            | "ref"
            | "as"
            | "move"
            | "where"
            | "const"
            | "static"
            | "type"
            | "struct"
            | "enum"
            | "trait"
            | "loop"
            | "break"
            | "continue"
            | "unsafe"
            | "async"
            | "await"
            | "extern"
            | "use"
            | "mod"
            | "crate"
            | "super"
            | "self"
            | "Self"
    )
}

fn is_tight_op(op: &str) -> bool {
    matches!(
        op,
        "," | ";" | ":" | "::" | "." | ".." | "..=" | "..." | "?" | "#"
    )
}

fn no_space_before(prev: &Piece, cur: &Piece, mode: Mode) -> bool {
    match cur {
        Piece::Op(op) => {
            if matches!(op.as_str(), ")" | "]" | "}") || is_tight_op(op) {
                return true;
            }
            if op == "!" {
                return match prev {
                    Piece::Word(w) => !is_control_word(w),
                    Piece::Op(p) => matches!(p.as_str(), "(" | "[" | "{" | "," | ";" | "=" | "=>"),
                };
            }
            if mode == Mode::Type && !op.is_empty() && op.bytes().all(|b| b == b'>') {
                return true;
            }
            match op.as_str() {
                "(" => match prev {
                    Piece::Word(w) => !is_control_word(w),
                    Piece::Op(p) => {
                        matches!(p.as_str(), "!" | ")" | "]" | "?")
                            || (mode == Mode::Type && p == ">")
                    }
                },
                "[" => match prev {
                    Piece::Word(_) => true,
                    Piece::Op(p) => matches!(p.as_str(), "!" | ")" | "]" | "#"),
                },
                "{" => match prev {
                    Piece::Op(p) => matches!(p.as_str(), "::" | "!" | "(" | "["),
                    Piece::Word(_) => false,
                },
                "<" | ">" | ">>" if mode == Mode::Type => true,
                _ => false,
            }
        }
        Piece::Word(_) => match prev {
            Piece::Op(p) => matches!(
                p.as_str(),
                "(" | "[" | "." | "::" | ".." | "..=" | "..." | "#" | "'" | "$"
            ) || (mode == Mode::Type && p == "<"),
            Piece::Word(_) => false,
        },
    }
}

fn no_space_after(prev: &Piece, cur: &Piece, mode: Mode) -> bool {
    match prev {
        Piece::Op(op) => {
            if matches!(op.as_str(), "(" | "[" | "." | "::" | ".." | "..=" | "..." | "#" | "'" | "$") {
                return true;
            }
            if op == "!" {
                return true;
            }
            if mode == Mode::Type && op == "<" {
                return true;
            }
            if op == "{" {
                return matches!(cur, Piece::Op(c) if c == "}");
            }
            false
        }
        Piece::Word(_) => false,
    }
}

fn is_unary_ref_before(pieces: &[Piece], amp_index: usize) -> bool {
    if amp_index == 0 {
        return true;
    }
    match &pieces[amp_index - 1] {
        Piece::Op(p) => matches!(
            p.as_str(),
            "(" | "[" | "{" | "," | ";" | ":" | "::" | "->" | "=" | "=>" | "!" | "&" | "&&"
                | "||" | "<" | ">" | "+" | "-" | "*" | "/" | "?" | "|"
        ),
        Piece::Word(w) => is_control_word(w),
    }
}

fn join_pieces(pieces: &[Piece], mode: Mode) -> String {
    let mut out = String::new();
    for (i, cur) in pieces.iter().enumerate() {
        if i > 0 {
            let prev = &pieces[i - 1];
            let unary_ref = matches!(prev, Piece::Op(op) if op == "&")
                && is_unary_ref_before(pieces, i - 1)
                && !matches!(cur, Piece::Op(c) if c.starts_with('&'));
            if !unary_ref && !no_space_before(prev, cur, mode) && !no_space_after(prev, cur, mode) {
                out.push(' ');
            }
        }
        out.push_str(cur.text());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use quote::quote;

    #[test]
    fn formats_simple_rust() {
        let s = format_token_stream(quote!(use std::collections::HashMap;), Mode::Type);
        assert_eq!(s, "use std::collections::HashMap;");
        let s = format_token_stream(quote!(println!("hi {}", x)), Mode::Expr);
        assert_eq!(s, "println!(\"hi {}\", x)");
        let s = format_token_stream(quote!(let x: Vec<i64> = vec![1, 2, 3];), Mode::Type);
        assert_eq!(s, "let x: Vec<i64> = vec![1, 2, 3];");
        let s = format_token_stream(quote!(a < b && c > d), Mode::Expr);
        assert_eq!(s, "a < b && c > d");
    }

    #[test]
    fn formats_lifetimes_and_attrs() {
        let s = format_token_stream(quote!(fn f<'a>(x: &'a str) -> &'a str), Mode::Type);
        assert_eq!(s, "fn f<'a>(x: &'a str) -> &'a str");
        let s = format_token_stream(quote!(a & b), Mode::Expr);
        assert_eq!(s, "a & b");
        let s = format_token_stream(quote!(fn g(x: &mut Vec<Vec<i64>>) -> &i32), Mode::Type);
        assert_eq!(s, "fn g(x: &mut Vec<Vec<i64>>) -> &i32");
        let s = format_token_stream(quote!(fn r(x: &&str)), Mode::Type);
        assert_eq!(s, "fn r(x: && str)");
        let s = format_token_stream(quote!(#[derive(Debug, Clone)]), Mode::Type);
        assert_eq!(s, "#[derive(Debug, Clone)]");
    }
}
