use crate::ast::*;
use crate::error::{LuaRustError, Result};
use crate::fmt::{format_luars_tokens, Mode};
use crate::lexer::{Token, TokenKind};

const BASE_STOP_WORDS: [&str; 3] = ["end", "else", "elseif"];

const SUFFIX_STOP_WORDS: [&str; 10] = [
    "return",
    "end",
    "local",
    "if",
    "while",
    "loop",
    "match",
    "break",
    "continue",
    "function",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanMode {
    /// Stop at an unescaped newline. Good for headers and declarations.
    Line,
    /// Allow newlines when the expression clearly continues.
    Expr,
}

pub fn parse(tokens: Vec<Token>) -> Result<Program> {
    let mut parser = Parser { tokens, pos: 0 };
    parser.parse_program()
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn raw(&self) -> &Token {
        &self.tokens[self.pos.min(self.tokens.len() - 1)]
    }

    fn sig_index(&self) -> usize {
        let mut i = self.pos;
        while i < self.tokens.len()
            && matches!(self.tokens[i].kind, TokenKind::Newline | TokenKind::Comment)
        {
            i += 1;
        }
        i.min(self.tokens.len() - 1)
    }

    fn skip_newlines(&mut self) {
        while self.raw().kind == TokenKind::Newline {
            self.pos += 1;
        }
    }

    fn skip_trivia(&mut self) {
        while matches!(self.raw().kind, TokenKind::Newline | TokenKind::Comment) {
            self.pos += 1;
        }
    }

    fn kw_after_current(&self, kw: &str) -> bool {
        let mut i = self.pos + 1;
        while i < self.tokens.len()
            && matches!(self.tokens[i].kind, TokenKind::Newline | TokenKind::Comment)
        {
            i += 1;
        }
        i < self.tokens.len() && self.tokens[i].is_ident(kw)
    }

    fn expect_kw(&mut self, kw: &str, context: &str) -> Result<()> {
        self.skip_trivia();
        if self.raw().is_ident(kw) {
            self.pos += 1;
            Ok(())
        } else {
            let what = if context.is_empty() {
                format!("'{}'", kw)
            } else {
                format!("'{}' {}", kw, context)
            };
            Err(self.expected(&what))
        }
    }

    fn expected(&self, what: &str) -> LuaRustError {
        let tok = self.raw();
        LuaRustError::at(
            format!("diharapkan {}, ditemukan {}", what, describe(tok)),
            tok.line,
            tok.col,
            tok.len.max(1),
        )
    }

    fn missing_end(&self, construct: &str, start_line: usize) -> LuaRustError {
        let tok = self.raw();
        LuaRustError::at(
            format!(
                "diharapkan 'end' untuk menutup {} yang dimulai di baris {}, ditemukan {}",
                construct,
                start_line,
                describe(tok)
            ),
            tok.line,
            tok.col,
            tok.len.max(1),
        )
        .with_help("setiap blok harus ditutup dengan 'end'")
    }

    fn expect_end(&mut self, construct: &str, start_line: usize) -> Result<()> {
        if self.raw().is_ident("end") {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.missing_end(construct, start_line))
        }
    }

    fn parse_program(&mut self) -> Result<Program> {
        let mut stmts = Vec::new();
        loop {
            self.skip_newlines();
            let tok = self.raw().clone();
            match tok.kind {
                TokenKind::Eof => break,
                TokenKind::Shebang => {
                    self.pos += 1;
                    stmts.push(Stmt::Shebang(tok.text));
                }
                TokenKind::Comment => {
                    self.pos += 1;
                    stmts.push(Stmt::Comment(tok.text));
                }
                _ => {
                    let stmt = self.parse_stmt()?;
                    self.finish_stmt()?;
                    stmts.push(stmt);
                }
            }
        }
        Ok(Program { stmts })
    }

    fn parse_block(&mut self, stop: &[&str]) -> Result<Vec<Stmt>> {
        let mut stmts = Vec::new();
        loop {
            self.skip_newlines();
            let tok = self.raw().clone();
            match tok.kind {
                TokenKind::Eof => break,
                TokenKind::Comment => {
                    self.pos += 1;
                    stmts.push(Stmt::Comment(tok.text));
                }
                TokenKind::Ident if stop.iter().any(|k| *k == tok.text) => break,
                _ => {
                    let stmt = self.parse_stmt()?;
                    self.finish_stmt()?;
                    stmts.push(stmt);
                }
            }
        }
        Ok(stmts)
    }

    fn finish_stmt(&mut self) -> Result<()> {
        let mut had_semi = false;
        if self.raw().is_punct(";") {
            self.pos += 1;
            had_semi = true;
        }
        if self.raw().kind == TokenKind::Comment {
            self.pos += 1;
        }
        if had_semi {
            return Ok(());
        }
        let tok = self.raw().clone();
        match tok.kind {
            TokenKind::Newline | TokenKind::Eof => Ok(()),
            TokenKind::Ident if matches!(tok.text.as_str(), "end" | "else" | "elseif") => Ok(()),
            _ => Err(LuaRustError::at(
                format!(
                    "diharapkan baris baru atau ';' setelah pernyataan, ditemukan {}",
                    describe(&tok)
                ),
                tok.line,
                tok.col,
                tok.len.max(1),
            )
            .with_help("letakkan pernyataan berikutnya di baris baru atau pisahkan dengan ';'")),
        }
    }

    fn parse_stmt(&mut self) -> Result<Stmt> {
        let tok = self.raw().clone();
        if tok.is_punct("#") {
            let toks = self.scan(ScanMode::Line, &[], &[])?;
            if toks.is_empty() {
                return Err(self.expected("atribut"));
            }
            return Ok(Stmt::Attribute(toks));
        }
        // Labeled loop or block: `'label: loop/while/for/do ... end`
        if tok.kind == TokenKind::Lifetime {
            let saved = self.pos;
            let label = tok.text.clone();
            self.pos += 1;
            if self.raw().is_punct(":") {
                self.pos += 1;
                self.skip_trivia();
                match self.raw().text.as_str() {
                    "loop" if self.raw().kind == TokenKind::Ident => {
                        return self.parse_loop(Some(label));
                    }
                    "while" if self.raw().kind == TokenKind::Ident => {
                        return self.parse_while(Some(label));
                    }
                    "for" if self.raw().kind == TokenKind::Ident => {
                        return self.parse_for(Some(label));
                    }
                    "do" if self.raw().kind == TokenKind::Ident => {
                        return self.parse_do_block(Some(label), false, false, false, false);
                    }
                    _ => {}
                }
            }
            self.pos = saved;
            return self.parse_expr_or_assign();
        }
        if tok.kind != TokenKind::Ident {
            return self.parse_expr_or_assign();
        }
        match tok.text.as_str() {
            "local" => {
                self.pos += 1;
                self.parse_local()
            }
            "macro_rules" if self.tokens.get(self.pos + 1).is_some_and(|t| t.is_punct("!")) => {
                self.parse_macro_rules()
            }
            "unsafe" if self.kw_after_current("do") => {
                self.pos += 1;
                self.parse_do_block(None, true, false, false, false)
            }
            "async" if self.kw_after_current("do") => {
                self.pos += 1;
                self.parse_do_block(None, false, true, false, false)
            }
            "async" if self.kw_after_current("move") => {
                let saved = self.pos;
                self.pos += 1;
                self.skip_trivia();
                if self.raw().is_ident("move") && self.kw_after_current("do") {
                    self.pos += 1;
                    self.parse_do_block(None, false, true, true, false)
                } else {
                    self.pos = saved;
                    self.parse_expr_or_assign()
                }
            }
            "const" if self.kw_after_current("do") => {
                self.pos += 1;
                self.parse_do_block(None, false, false, false, true)
            }
            "pub" | "default" | "unsafe" | "auto" | "extern" | "async" | "const" => {
                if let Some(stmt) = self.try_parse_item_with_modifiers()? {
                    Ok(stmt)
                } else {
                    self.parse_expr_or_assign()
                }
            }
            "function" => {
                self.pos += 1;
                self.parse_function(ItemModifiers::default())
            }
            "struct" => {
                self.pos += 1;
                self.parse_struct(String::new())
            }
            "enum" => {
                self.pos += 1;
                self.parse_enum(String::new())
            }
            "union" if self.tokens.get(self.pos + 1).is_some_and(|t| t.kind == TokenKind::Ident) => {
                self.pos += 1;
                self.parse_union(String::new())
            }
            "impl" => {
                self.pos += 1;
                self.parse_impl(false, false)
            }
            "trait" => {
                self.pos += 1;
                self.parse_trait(ItemModifiers::default())
            }
            "mod" => {
                self.pos += 1;
                self.parse_mod(String::new(), false)
            }
            "use" => {
                self.pos += 1;
                self.parse_use(String::new())
            }
            "static" | "type" => {
                let kw = tok.text.clone();
                self.parse_raw_decl(&kw, String::new())
            }
            "if" => self.parse_if(),
            "while" => self.parse_while(None),
            "for" => self.parse_for(None),
            "loop" => self.parse_loop(None),
            "match" => self.parse_match(),
            "do" => self.parse_do_block(None, false, false, false, false),
            "return" => self.parse_return(),
            "break" => self.parse_break_continue(true),
            "continue" => self.parse_break_continue(false),
            "repeat" => self.parse_repeat(),
            "let" => Err(LuaRustError::at(
                "gunakan 'local' sebagai ganti 'let'",
                tok.line,
                tok.col,
                tok.len,
            )
            .with_help("contoh: local x = 10")),
            "fn" => Err(LuaRustError::at(
                "gunakan 'function' sebagai ganti 'fn'",
                tok.line,
                tok.col,
                tok.len,
            )
            .with_help("contoh: function tambah(a: i64, b: i64) -> i64 ... end")),
            "end" | "else" | "elseif" | "then" | "until" => Err(LuaRustError::at(
                format!("keyword '{}' tanpa blok yang sesuai", tok.text),
                tok.line,
                tok.col,
                tok.len,
            )),
            _ => self.parse_expr_or_assign(),
        }
    }

    fn try_parse_item_with_modifiers(&mut self) -> Result<Option<Stmt>> {
        let saved = self.pos;
        let mut mods = ItemModifiers::default();

        if self.raw().is_ident("pub") {
            mods.vis = self.parse_visibility()?;
            self.skip_trivia();
        }

        loop {
            let tok = self.raw().clone();
            if tok.kind != TokenKind::Ident {
                break;
            }
            match tok.text.as_str() {
                "default" if !mods.defaultness => {
                    mods.defaultness = true;
                    self.pos += 1;
                    self.skip_trivia();
                }
                "const" if !mods.constness => {
                    if self.kw_after_current("function")
                        || self.kw_after_current("unsafe")
                        || self.kw_after_current("extern")
                    {
                        mods.constness = true;
                        self.pos += 1;
                        self.skip_trivia();
                    } else {
                        break;
                    }
                }
                "async" if !mods.asyncness => {
                    if self.kw_after_current("function") {
                        mods.asyncness = true;
                        self.pos += 1;
                        self.skip_trivia();
                    } else {
                        break;
                    }
                }
                "unsafe" if !mods.unsafety => {
                    mods.unsafety = true;
                    self.pos += 1;
                    self.skip_trivia();
                }
                "auto" if !mods.auto => {
                    if self.kw_after_current("trait") {
                        mods.auto = true;
                        self.pos += 1;
                        self.skip_trivia();
                    } else {
                        break;
                    }
                }
                "extern" if mods.abi.is_none() => {
                    self.pos += 1;
                    // `extern crate ...;`
                    if self.raw().is_ident("crate") {
                        self.pos += 1;
                        let tokens = self.scan(ScanMode::Line, &[], &[])?;
                        let prefix = format!("{}extern crate", mods.vis);
                        return Ok(Some(Stmt::RawDecl { prefix, tokens }));
                    }
                    let mut abi = "extern".to_string();
                    if self.raw().kind == TokenKind::Str {
                        abi = format!("extern {}", self.raw().text);
                        self.pos += 1;
                    }
                    mods.abi = Some(abi);
                    // Only stay in item-modifier mode for `extern ["ABI"] function` on the
                    // same line; a newline or `do` starts an `extern` block.
                    if matches!(self.raw().kind, TokenKind::Newline | TokenKind::Comment)
                        || self.raw().is_ident("do")
                    {
                        return self.parse_foreign_mod(mods.unsafety, mods.abi).map(Some);
                    }
                }
                _ => break,
            }
        }

        let tok = self.raw().clone();
        if tok.kind == TokenKind::Ident {
            match tok.text.as_str() {
                "function" => {
                    self.pos += 1;
                    return self.parse_function(mods).map(Some);
                }
                "impl" => {
                    self.pos += 1;
                    return self.parse_impl(mods.defaultness, mods.unsafety).map(Some);
                }
                "trait" => {
                    self.pos += 1;
                    return self.parse_trait(mods).map(Some);
                }
                "mod" => {
                    self.pos += 1;
                    return self.parse_mod(mods.vis, mods.unsafety).map(Some);
                }
                "struct" => {
                    self.pos += 1;
                    return self.parse_struct(mods.vis).map(Some);
                }
                "enum" => {
                    self.pos += 1;
                    return self.parse_enum(mods.vis).map(Some);
                }
                "union" => {
                    self.pos += 1;
                    return self.parse_union(mods.vis).map(Some);
                }
                "use" => {
                    self.pos += 1;
                    return self.parse_use(mods.vis).map(Some);
                }
                "const" | "static" | "type" => {
                    let kw = tok.text.clone();
                    let prefix = if mods.defaultness {
                        format!("{}default ", mods.vis)
                    } else {
                        mods.vis
                    };
                    return self.parse_raw_decl(&kw, prefix).map(Some);
                }
                "do" if mods.abi.is_some() => {
                    return self.parse_foreign_mod(mods.unsafety, mods.abi).map(Some);
                }
                _ => {}
            }
        }

        if mods.abi.is_some() {
            return self.parse_foreign_mod(mods.unsafety, mods.abi).map(Some);
        }

        // Backtrack so expressions like `unsafe { ... }`, `async { ... }`, or `default` work.
        self.pos = saved;
        Ok(None)
    }

    fn parse_foreign_mod(&mut self, unsafety: bool, abi: Option<String>) -> Result<Stmt> {
        let start_line = self.raw().line;
        if self.raw().is_ident("do") {
            self.pos += 1;
        }
        self.skip_newlines();
        let body = self.parse_block(&["end"])?;
        self.expect_end("extern", start_line)?;
        Ok(Stmt::ForeignMod {
            unsafety,
            abi,
            body,
        })
    }

    fn parse_macro_rules(&mut self) -> Result<Stmt> {
        self.pos += 1; // macro_rules
        if !self.raw().is_punct("!") {
            return Err(self.expected("'!' setelah macro_rules"));
        }
        self.pos += 1;
        let name = self.raw().clone();
        if name.kind != TokenKind::Ident {
            return Err(self.expected("nama makro setelah macro_rules!"));
        }
        self.pos += 1;
        let open_tok = self.raw().clone();
        let (open, close) = match open_tok.text.as_str() {
            "{" => ('{', '}'),
            "(" => ('(', ')'),
            "[" => ('[', ']'),
            _ => return Err(self.expected("'{', '(' atau '[' setelah nama macro_rules!")),
        };
        let body = self.collect_group_contents()?;
        if open != '{' && self.raw().is_punct(";") {
            self.pos += 1;
        }
        Ok(Stmt::MacroRules {
            name,
            open,
            close,
            body,
        })
    }

    fn parse_visibility(&mut self) -> Result<String> {
        self.expect_kw("pub", "")?;
        if self.raw().is_punct("(") {
            let contents = self.collect_group_contents()?;
            let formatted = format_luars_tokens(&contents, Mode::Type);
            Ok(format!("pub({}) ", formatted))
        } else {
            Ok("pub ".to_string())
        }
    }

    fn parse_function(&mut self, mods: ItemModifiers) -> Result<Stmt> {
        let start_line = self.raw().line;
        let header = self.scan(ScanMode::Line, &[], &["("])?;
        if header.is_empty() {
            return Err(self.expected("nama function"));
        }
        if !self.raw().is_punct("(") {
            return Err(self.expected("'(' setelah nama function"));
        }
        let params = self.collect_group_contents()?;

        // A return type / where clause may be on the same line or on the next line.
        let mut suffix = Vec::new();
        let suffix_starts = |tok: &Token| tok.is_punct("->") || tok.is_ident("where");
        let has_suffix_here = suffix_starts(self.raw()) || {
            let next = self.sig_index();
            suffix_starts(&self.tokens[next])
        };
        if has_suffix_here {
            if !suffix_starts(self.raw()) {
                self.skip_trivia();
            }
            suffix = self.scan(ScanMode::Line, &SUFFIX_STOP_WORDS, &[])?;
            if suffix.is_empty() {
                return Err(self.expected("tipe kembalian setelah '->'"));
            }
        }

        self.skip_newlines();
        if self.raw().is_punct(";") {
            self.pos += 1;
            return Ok(Stmt::Function {
                vis: mods.vis,
                defaultness: mods.defaultness,
                constness: mods.constness,
                asyncness: mods.asyncness,
                unsafety: mods.unsafety,
                abi: mods.abi,
                header,
                params,
                suffix,
                body: None,
            });
        }

        let body = self.parse_block(&["end"])?;
        self.expect_end("function", start_line)?;
        Ok(Stmt::Function {
            vis: mods.vis,
            defaultness: mods.defaultness,
            constness: mods.constness,
            asyncness: mods.asyncness,
            unsafety: mods.unsafety,
            abi: mods.abi,
            header,
            params,
            suffix,
            body: Some(body),
        })
    }

    fn parse_local(&mut self) -> Result<Stmt> {
        let start_line = self.raw().line;
        if self.raw().is_ident("function") {
            self.pos += 1;
            return self.parse_function(ItemModifiers::default());
        }
        let left = self.scan(ScanMode::Line, &[], &["="])?;
        if left.is_empty() {
            return Err(self.expected("nama variabel atau pola setelah 'local'"));
        }
        if self.raw().is_punct("=") {
            self.pos += 1;
            self.skip_trivia();
            let tokens = self.collect_expr_nonempty(&[], &[], "ekspresi setelah '='")?;
            let else_body = if self.raw().is_ident("else") {
                self.pos += 1;
                let block = self.parse_block(&["end"])?;
                self.expect_end("local ... else", start_line)?;
                Some(block)
            } else {
                None
            };
            Ok(Stmt::Local {
                left,
                init: Some(Expr { tokens }),
                else_body,
            })
        } else {
            Ok(Stmt::Local {
                left,
                init: None,
                else_body: None,
            })
        }
    }

    fn parse_use(&mut self, vis: String) -> Result<Stmt> {
        let tree = self.scan(ScanMode::Line, &[], &[])?;
        if tree.is_empty() {
            return Err(self.expected("path setelah 'use'"));
        }
        Ok(Stmt::Use { vis, tree })
    }

    fn parse_raw_decl(&mut self, keyword: &str, vis: String) -> Result<Stmt> {
        self.expect_kw(keyword, "")?;
        let tokens = self.scan(ScanMode::Line, &[], &[])?;
        if tokens.is_empty() {
            return Err(self.expected(&format!("isi deklarasi '{}'", keyword)));
        }
        let prefix = format!("{}{}", vis, keyword);
        Ok(Stmt::RawDecl { prefix, tokens })
    }

    fn parse_struct(&mut self, vis: String) -> Result<Stmt> {
        let start_line = self.raw().line;
        let header = self.scan(ScanMode::Line, &[], &[])?;
        if header.is_empty() {
            return Err(self.expected("nama struct"));
        }
        if self.raw().is_punct(";") {
            self.pos += 1;
            return Ok(Stmt::Struct {
                vis,
                header,
                kind: StructKind::Tuple,
            });
        }
        if header.iter().any(|t| t.is_punct("(")) {
            let tok = self.raw();
            return Err(LuaRustError::at(
                "struct tuple harus diakhiri dengan ';'",
                tok.line,
                tok.col,
                tok.len.max(1),
            )
            .with_help("contoh: struct Titik(f64, f64);"));
        }
        self.skip_trivia();
        if self.raw().is_ident("end") {
            self.pos += 1;
            return Ok(Stmt::Struct {
                vis,
                header,
                kind: StructKind::Unit,
            });
        }
        let members = self.parse_members(start_line, "struct")?;
        Ok(Stmt::Struct {
            vis,
            header,
            kind: StructKind::Named(members),
        })
    }

    fn parse_enum(&mut self, vis: String) -> Result<Stmt> {
        let start_line = self.raw().line;
        let header = self.scan(ScanMode::Line, &[], &[])?;
        if header.is_empty() {
            return Err(self.expected("nama enum"));
        }
        if self.raw().is_punct(";") {
            let tok = self.raw().clone();
            return Err(LuaRustError::at(
                "enum harus memiliki blok yang ditutup 'end'",
                tok.line,
                tok.col,
                tok.len,
            ));
        }
        let members = self.parse_members(start_line, "enum")?;
        Ok(Stmt::Enum {
            vis,
            header,
            members,
        })
    }

    fn parse_union(&mut self, vis: String) -> Result<Stmt> {
        let start_line = self.raw().line;
        let header = self.scan(ScanMode::Line, &[], &[])?;
        if header.is_empty() {
            return Err(self.expected("nama union"));
        }
        let members = self.parse_members(start_line, "union")?;
        Ok(Stmt::Union {
            vis,
            header,
            members,
        })
    }

    fn parse_members(&mut self, start_line: usize, construct: &str) -> Result<Vec<Member>> {
        let mut members = Vec::new();
        loop {
            self.skip_newlines();
            let tok = self.raw().clone();
            if tok.kind == TokenKind::Comment {
                self.pos += 1;
                members.push(Member {
                    tokens: vec![tok],
                    is_attribute: false,
                    is_comment: true,
                });
                continue;
            }
            if tok.is_ident("end") {
                self.pos += 1;
                break;
            }
            if tok.kind == TokenKind::Eof {
                return Err(self.missing_end(construct, start_line));
            }
            let is_attribute = tok.is_punct("#");
            let toks = self.scan(ScanMode::Line, &[], &[])?;
            if toks.is_empty() {
                return Err(self.expected("field atau varian"));
            }
            if self.raw().is_punct(";") {
                self.pos += 1;
            }
            if self.raw().kind == TokenKind::Comment {
                self.pos += 1;
            }
            let after = self.raw().clone();
            if !(matches!(after.kind, TokenKind::Newline | TokenKind::Eof)
                || after.is_ident("end"))
            {
                return Err(LuaRustError::at(
                    format!(
                        "diharapkan baris baru setelah field/varian, ditemukan {}",
                        describe(&after)
                    ),
                    after.line,
                    after.col,
                    after.len.max(1),
                ));
            }
            members.push(Member {
                tokens: toks,
                is_attribute,
                is_comment: false,
            });
        }
        Ok(members)
    }

    fn parse_impl(&mut self, defaultness: bool, unsafety: bool) -> Result<Stmt> {
        let start_line = self.raw().line;
        let header = self.scan(ScanMode::Line, &["do"], &[])?;
        if header.is_empty() {
            return Err(self.expected("header impl"));
        }
        if self.raw().is_ident("do") {
            self.pos += 1;
        }
        self.skip_newlines();
        let body = self.parse_block(&["end"])?;
        self.expect_end("impl", start_line)?;
        Ok(Stmt::Impl {
            defaultness,
            unsafety,
            header,
            body,
        })
    }

    fn parse_trait(&mut self, mods: ItemModifiers) -> Result<Stmt> {
        let start_line = self.raw().line;
        let header = self.scan(ScanMode::Line, &["do"], &[])?;
        if header.is_empty() {
            return Err(self.expected("nama trait"));
        }
        if self.raw().is_punct(";") {
            self.pos += 1;
            return Ok(Stmt::Trait {
                vis: mods.vis,
                unsafety: mods.unsafety,
                auto: mods.auto,
                header,
                body: None,
            });
        }
        if self.raw().is_ident("do") {
            self.pos += 1;
        }
        self.skip_newlines();
        let body = self.parse_block(&["end"])?;
        self.expect_end("trait", start_line)?;
        Ok(Stmt::Trait {
            vis: mods.vis,
            unsafety: mods.unsafety,
            auto: mods.auto,
            header,
            body: Some(body),
        })
    }

    fn parse_mod(&mut self, vis: String, unsafety: bool) -> Result<Stmt> {
        let start_line = self.raw().line;
        let header = self.scan(ScanMode::Line, &["do"], &[])?;
        if header.is_empty() {
            return Err(self.expected("nama mod"));
        }
        if self.raw().is_punct(";") {
            self.pos += 1;
            return Ok(Stmt::Mod {
                vis,
                unsafety,
                header,
                body: None,
            });
        }
        if self.raw().is_ident("do") {
            self.pos += 1;
        }
        self.skip_newlines();
        let body = self.parse_block(&["end"])?;
        self.expect_end("mod", start_line)?;
        Ok(Stmt::Mod {
            vis,
            unsafety,
            header,
            body: Some(body),
        })
    }

    fn parse_if(&mut self) -> Result<Stmt> {
        let start_line = self.raw().line;
        self.pos += 1;
        let cond = self.collect_expr_nonempty(&["then"], &[], "kondisi setelah 'if'")?;
        self.expect_kw("then", "setelah kondisi if")?;
        let then_body = self.parse_block(&["elseif", "else", "end"])?;
        let mut elifs = Vec::new();
        let mut else_body = None;

        loop {
            let tok = self.raw().clone();
            if tok.is_ident("elseif") {
                self.pos += 1;
                let cond =
                    self.collect_expr_nonempty(&["then"], &[], "kondisi setelah 'elseif'")?;
                self.expect_kw("then", "setelah kondisi elseif")?;
                let body = self.parse_block(&["elseif", "else", "end"])?;
                elifs.push((Expr { tokens: cond }, body));
            } else if tok.is_ident("else") {
                self.pos += 1;
                let body = self.parse_block(&["end"])?;
                else_body = Some(body);
                self.expect_end("if", start_line)?;
                break;
            } else if tok.is_ident("end") {
                self.pos += 1;
                break;
            } else {
                return Err(self.missing_end("if", start_line));
            }
        }

        Ok(Stmt::If {
            cond: Expr { tokens: cond },
            then_body,
            elifs,
            else_body,
        })
    }

    fn parse_while(&mut self, label: Option<String>) -> Result<Stmt> {
        let start_line = self.raw().line;
        self.pos += 1;
        let cond = self.collect_expr_nonempty(&["do"], &[], "kondisi setelah 'while'")?;
        self.expect_kw("do", "setelah kondisi while")?;
        let body = self.parse_block(&["end"])?;
        self.expect_end("while", start_line)?;
        Ok(Stmt::While {
            label,
            cond: Expr { tokens: cond },
            body,
        })
    }

    fn parse_for(&mut self, label: Option<String>) -> Result<Stmt> {
        let start_line = self.raw().line;
        self.pos += 1;
        let var = self.scan(ScanMode::Line, &["in"], &["="])?;
        if var.is_empty() {
            return Err(self.expected("variabel atau pola setelah 'for'"));
        }
        if self.raw().is_punct("=") {
            self.pos += 1;
            self.skip_trivia();
            let start = self.collect_expr_nonempty(&[], &[","], "nilai awal for")?;
            if !self.raw().is_punct(",") {
                return Err(self.expected("',' di antara batas for"));
            }
            self.pos += 1;
            self.skip_trivia();
            let end = self.collect_expr_nonempty(&["do"], &[","], "nilai akhir for")?;
            let step = if self.raw().is_punct(",") {
                self.pos += 1;
                self.skip_trivia();
                let step_toks = self.collect_expr_nonempty(&["do"], &[], "step for")?;
                Some(Expr { tokens: step_toks })
            } else {
                None
            };
            self.expect_kw("do", "setelah batas for")?;
            let body = self.parse_block(&["end"])?;
            self.expect_end("for", start_line)?;
            Ok(Stmt::ForRange {
                label,
                var,
                start: Expr { tokens: start },
                end: Expr { tokens: end },
                step,
                body,
            })
        } else if self.raw().is_ident("in") {
            self.pos += 1;
            self.skip_trivia();
            let iter = self.collect_expr_nonempty(&["do"], &[], "iterable setelah 'in'")?;
            self.expect_kw("do", "setelah iterable for")?;
            let body = self.parse_block(&["end"])?;
            self.expect_end("for", start_line)?;
            Ok(Stmt::ForIn {
                label,
                var,
                iter: Expr { tokens: iter },
                body,
            })
        } else {
            Err(self
                .expected("'=' atau 'in' setelah variabel for")
                .with_help("contoh: `for i = 0, 10 do` atau `for x in daftar do`"))
        }
    }

    fn parse_loop(&mut self, label: Option<String>) -> Result<Stmt> {
        let start_line = self.raw().line;
        self.pos += 1;
        if self.raw().is_ident("do") {
            self.pos += 1;
        }
        self.skip_newlines();
        let body = self.parse_block(&["end"])?;
        self.expect_end("loop", start_line)?;
        Ok(Stmt::Loop { label, body })
    }

    fn parse_match(&mut self) -> Result<Stmt> {
        let start_line = self.raw().line;
        self.pos += 1;
        let scrutinee = self.collect_expr_nonempty(&["do"], &[], "nilai setelah 'match'")?;
        self.expect_kw("do", "setelah nilai match")?;
        let mut arms = Vec::new();

        loop {
            self.skip_newlines();
            let tok = self.raw().clone();
            if tok.kind == TokenKind::Comment {
                self.pos += 1;
                arms.push(MatchEntry::Comment(tok.text));
                continue;
            }
            if tok.is_ident("end") {
                self.pos += 1;
                break;
            }
            if tok.kind == TokenKind::Eof {
                return Err(self.missing_end("match", start_line));
            }
            let arm_line = tok.line;
            let pattern = self.scan(ScanMode::Expr, &[], &["=>"])?;
            if pattern.is_empty() {
                return Err(self.expected("pola match"));
            }
            self.skip_trivia();
            if !self.raw().is_punct("=>") {
                return Err(self.expected("'=>' setelah pola match"));
            }
            self.pos += 1;
            self.skip_trivia();

            let body = if self.raw().is_ident("do") {
                self.pos += 1;
                let block = self.parse_block(&["end"])?;
                self.expect_end("match arm", arm_line)?;
                let mut had_comma = false;
                if self.raw().is_punct(",") {
                    self.pos += 1;
                    had_comma = true;
                }
                if self.raw().kind == TokenKind::Comment {
                    self.pos += 1;
                }
                let after = self.raw().clone();
                if !had_comma
                    && !(matches!(after.kind, TokenKind::Newline | TokenKind::Eof)
                        || after.is_ident("end"))
                {
                    return Err(LuaRustError::at(
                        format!(
                            "diharapkan baris baru, ',' atau 'end' setelah arm match, ditemukan {}",
                            describe(&after)
                        ),
                        after.line,
                        after.col,
                        after.len.max(1),
                    ));
                }
                MatchBody::Block(block)
            } else {
                let toks = self.collect_expr_nonempty(&["end"], &[","], "ekspresi arm match")?;
                let expr = Expr { tokens: toks };
                let mut had_comma = false;
                if self.raw().is_punct(",") {
                    self.pos += 1;
                    had_comma = true;
                }
                if self.raw().kind == TokenKind::Comment {
                    self.pos += 1;
                }
                let after = self.raw().clone();
                if !had_comma
                    && !(matches!(after.kind, TokenKind::Newline | TokenKind::Eof)
                        || after.is_ident("end"))
                {
                    return Err(LuaRustError::at(
                        format!(
                            "diharapkan koma, baris baru, atau 'end' setelah arm match, ditemukan {}",
                            describe(&after)
                        ),
                        after.line,
                        after.col,
                        after.len.max(1),
                    ));
                }
                MatchBody::Expr(expr)
            };
            arms.push(MatchEntry::Arm(MatchArm { pattern, body }));
        }

        Ok(Stmt::Match {
            scrutinee: Expr {
                tokens: scrutinee,
            },
            arms,
        })
    }

    fn parse_repeat(&mut self) -> Result<Stmt> {
        let start_line = self.raw().line;
        self.pos += 1;
        self.skip_newlines();
        let body = self.parse_block(&["until"])?;
        if !self.raw().is_ident("until") {
            return Err(self.expected("'until' untuk menutup repeat"));
        }
        self.pos += 1;
        self.skip_trivia();
        let until = self.collect_expr_nonempty(&[], &[], "kondisi setelah 'until'")?;
        let _ = start_line;
        Ok(Stmt::Repeat {
            body,
            until: Expr { tokens: until },
        })
    }

    fn parse_do_block(
        &mut self,
        label: Option<String>,
        unsafety: bool,
        asyncness: bool,
        mov: bool,
        constness: bool,
    ) -> Result<Stmt> {
        let start_line = self.raw().line;
        self.pos += 1;
        self.skip_newlines();
        let body = self.parse_block(&["end"])?;
        self.expect_end("do", start_line)?;
        Ok(Stmt::Block {
            label,
            unsafety,
            asyncness,
            mov,
            constness,
            body,
        })
    }

    fn parse_return(&mut self) -> Result<Stmt> {
        self.pos += 1;
        if self.current_ends_statement() {
            return Ok(Stmt::Return(None));
        }
        let tokens = self.collect_expr_nonempty(&[], &[], "nilai return")?;
        Ok(Stmt::Return(Some(Expr { tokens })))
    }

    fn parse_break_continue(&mut self, is_break: bool) -> Result<Stmt> {
        self.pos += 1;
        let value = if self.current_ends_statement() {
            None
        } else {
            let tokens = self.collect_expr_nonempty(&[], &[], "nilai setelah break/continue")?;
            Some(Expr { tokens })
        };
        if is_break {
            Ok(Stmt::Break(value))
        } else {
            Ok(Stmt::Continue(value))
        }
    }

    fn current_ends_statement(&self) -> bool {
        let tok = self.raw();
        matches!(tok.kind, TokenKind::Newline | TokenKind::Comment | TokenKind::Eof)
            || tok.is_punct(";")
            || tok.is_ident("end")
            || tok.is_ident("else")
            || tok.is_ident("elseif")
    }

    fn parse_expr_or_assign(&mut self) -> Result<Stmt> {
        let tokens = self.collect_expr_nonempty(&[], &[], "pernyataan")?;
        let mut depth = 0i32;
        let mut assign: Option<usize> = None;
        for (i, tok) in tokens.iter().enumerate() {
            if tok.kind == TokenKind::Punct {
                match tok.text.as_str() {
                    "(" | "[" | "{" => depth += 1,
                    ")" | "]" | "}" => depth -= 1,
                    _ => {}
                }
            }
            if depth == 0 && tok.kind == TokenKind::Punct && is_assign_op(&tok.text) {
                assign = Some(i);
                break;
            }
        }
        if let Some(i) = assign {
            let target = &tokens[..i];
            let op = tokens[i].text.clone();
            let value = &tokens[i + 1..];
            if target.is_empty() {
                return Err(LuaRustError::at(
                    "sisi kiri assignment kosong",
                    tokens[i].line,
                    tokens[i].col,
                    tokens[i].len,
                ));
            }
            if value.is_empty() {
                return Err(LuaRustError::at(
                    format!("diharapkan ekspresi setelah '{}'", op),
                    tokens[i].line,
                    tokens[i].col,
                    tokens[i].len.max(1),
                ));
            }
            Ok(Stmt::Assign {
                target: target.to_vec(),
                op,
                value: Expr {
                    tokens: value.to_vec(),
                },
            })
        } else {
            Ok(Stmt::Expr(Expr { tokens }))
        }
    }

    fn collect_expr_nonempty(
        &mut self,
        stop_words: &[&str],
        stop_puncts: &[&str],
        context: &str,
    ) -> Result<Vec<Token>> {
        let mut stops: Vec<&str> = BASE_STOP_WORDS.to_vec();
        stops.extend_from_slice(stop_words);
        let tokens = self.scan(ScanMode::Expr, &stops, stop_puncts)?;
        if tokens.is_empty() {
            return Err(self.expected(context));
        }
        Ok(tokens)
    }

    /// Collect the contents between a matching pair of delimiters. The current
    /// token must be the opening delimiter; both delimiters are consumed.
    fn collect_group_contents(&mut self) -> Result<Vec<Token>> {
        let open = self.raw().clone();
        let close = match open.text.as_str() {
            "(" => ")",
            "[" => "]",
            "{" => "}",
            _ => return Err(self.expected("tanda pembuka grup")),
        };
        self.pos += 1;
        let mut stack: Vec<(String, Token)> = vec![(close.to_string(), open.clone())];
        let mut out = Vec::new();
        loop {
            let tok = self.raw().clone();
            if tok.kind == TokenKind::Eof {
                return Err(unclosed_error(&open, close));
            }
            if matches!(tok.kind, TokenKind::Newline | TokenKind::Comment) {
                self.pos += 1;
                continue;
            }
            if tok.kind == TokenKind::Punct {
                if let Some((expected, _)) = stack.last() {
                    if tok.text == *expected {
                        stack.pop();
                        self.pos += 1;
                        if stack.is_empty() {
                            return Ok(out);
                        }
                        out.push(tok);
                        continue;
                    }
                }
                if is_open(&tok.text) {
                    stack.push((closer_for(&tok.text).to_string(), tok.clone()));
                    self.pos += 1;
                    out.push(tok);
                    continue;
                }
                if is_close(&tok.text) {
                    let (expected, opened) = stack.last().unwrap();
                    return Err(LuaRustError::at(
                        format!(
                            "tanda '{}' tidak cocok: diharapkan '{}' untuk '{}' di baris {}",
                            tok.text, expected, opened.text, opened.line
                        ),
                        tok.line,
                        tok.col,
                        tok.len.max(1),
                    ));
                }
            }
            self.pos += 1;
            out.push(tok);
        }
    }

    fn scan(
        &mut self,
        mode: ScanMode,
        stop_words: &[&str],
        stop_puncts: &[&str],
    ) -> Result<Vec<Token>> {
        let mut out: Vec<Token> = Vec::new();
        let mut stack: Vec<(String, Token)> = Vec::new();
        let mut fn_depth = 0usize;
        loop {
            let tok = self.raw().clone();
            match tok.kind {
                TokenKind::Eof => break,
                TokenKind::Newline => {
                    if stack.is_empty() && fn_depth == 0 {
                        if mode == ScanMode::Line {
                            break;
                        }
                        if !(expr_incomplete(&out) || self.next_line_continues()) {
                            break;
                        }
                    }
                    self.pos += 1;
                    if fn_depth > 0 {
                        out.push(tok);
                    }
                    continue;
                }
                TokenKind::Comment => {
                    if stack.is_empty() && fn_depth == 0 && mode == ScanMode::Line {
                        break;
                    }
                    self.pos += 1;
                    continue;
                }
                _ => {}
            }

            if stack.is_empty() && fn_depth == 0 {
                if tok.kind == TokenKind::Punct
                    && (tok.text == ";" || stop_puncts.iter().any(|s| *s == tok.text))
                {
                    break;
                }
                if tok.kind == TokenKind::Ident && stop_words.iter().any(|s| *s == tok.text) {
                    break;
                }
            }

            // Track anonymous Lua `function(...) ... end` inside expressions so inner
            // keywords and `end` stay part of the expression.
            if mode == ScanMode::Expr && tok.kind == TokenKind::Ident {
                if tok.text == "function" {
                    fn_depth += 1;
                } else if fn_depth > 0 {
                    match tok.text.as_str() {
                        "if" | "do" | "while" | "for" | "loop" => fn_depth += 1,
                        "end" => fn_depth -= 1,
                        _ => {}
                    }
                }
            }

            if tok.kind == TokenKind::Punct {
                if is_open(&tok.text) {
                    stack.push((closer_for(&tok.text).to_string(), tok.clone()));
                    self.pos += 1;
                    out.push(tok);
                    continue;
                }
                if is_close(&tok.text) {
                    match stack.last() {
                        Some((expected, _)) if *expected == tok.text => {
                            stack.pop();
                            self.pos += 1;
                            out.push(tok);
                            continue;
                        }
                        Some((expected, opened)) => {
                            return Err(LuaRustError::at(
                                format!(
                                    "tanda '{}' tidak cocok: diharapkan '{}' untuk '{}' di baris {}",
                                    tok.text, expected, opened.text, opened.line
                                ),
                                tok.line,
                                tok.col,
                                tok.len.max(1),
                            ));
                        }
                        None => {
                            return Err(LuaRustError::at(
                                format!("tanda '{}' tanpa pasangan", tok.text),
                                tok.line,
                                tok.col,
                                tok.len.max(1),
                            ));
                        }
                    }
                }
            }

            self.pos += 1;
            out.push(tok);
        }
        if let Some((expected, opened)) = stack.last() {
            return Err(unclosed_error(opened, expected));
        }
        Ok(out)
    }

    fn next_line_continues(&self) -> bool {
        // Current token is a newline. Look at the next significant token.
        let mut i = self.pos + 1;
        while i < self.tokens.len()
            && matches!(self.tokens[i].kind, TokenKind::Newline | TokenKind::Comment)
        {
            i += 1;
        }
        let tok = &self.tokens[i.min(self.tokens.len() - 1)];
        match tok.kind {
            TokenKind::Punct => matches!(
                tok.text.as_str(),
                "." | "+" | "-" | "*" | "/" | "%" | "&&" | "||" | "&" | "|" | "^" | "<<" | ">>"
                    | "==" | "!=" | "<" | ">" | "<=" | ">="
            ),
            TokenKind::Ident => tok.text == "as",
            _ => false,
        }
    }
}

fn expr_incomplete(tokens: &[Token]) -> bool {
    let Some(last) = tokens.last() else {
        return false;
    };
    match last.kind {
        TokenKind::Punct => matches!(
            last.text.as_str(),
            "+" | "-"
                | "*"
                | "/"
                | "%"
                | "&&"
                | "||"
                | "&"
                | "|"
                | "^"
                | "<<"
                | ">>"
                | "=="
                | "!="
                | "<"
                | ">"
                | "<="
                | ">="
                | "="
                | "+="
                | "-="
                | "*="
                | "/="
                | "%="
                | "&="
                | "|="
                | "^="
                | "<<="
                | ">>="
                | "."
                | "::"
                | "->"
                | "=>"
                | ".."
                | "..="
                | "!"
                | "~="
        ),
        TokenKind::Ident => matches!(last.text.as_str(), "and" | "or" | "not" | "as"),
        _ => false,
    }
}

fn is_assign_op(text: &str) -> bool {
    matches!(
        text,
        "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>="
    )
}

fn is_open(text: &str) -> bool {
    matches!(text, "(" | "[" | "{")
}

fn is_close(text: &str) -> bool {
    matches!(text, ")" | "]" | "}")
}

fn closer_for(open: &str) -> &'static str {
    match open {
        "(" => ")",
        "[" => "]",
        "{" => "}",
        _ => "",
    }
}

fn unclosed_error(open: &Token, expected: &str) -> LuaRustError {
    LuaRustError::at(
        format!(
            "tanda '{}' di baris {} belum ditutup dengan '{}'",
            open.text, open.line, expected
        ),
        open.line,
        open.col,
        open.len.max(1),
    )
    .with_help(format!("tambahkan '{}' untuk menutup '{}'", expected, open.text))
}

#[derive(Debug, Default)]
struct ItemModifiers {
    vis: String,
    defaultness: bool,
    constness: bool,
    asyncness: bool,
    unsafety: bool,
    auto: bool,
    abi: Option<String>,
}

fn describe(tok: &Token) -> String {
    match tok.kind {
        TokenKind::Eof => "akhir file".to_string(),
        TokenKind::Newline => "baris baru".to_string(),
        TokenKind::Comment => "komentar".to_string(),
        _ => format!("'{}'", tok.text),
    }
}
