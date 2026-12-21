use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use quote::quote;
use syn::spanned::Spanned;
use syn::{
    Attribute, BinOp, Block, Expr, Fields, FnArg, ForeignItem, Generics, ImplItem, Item,
    ReturnType, Signature, Stmt, TraitItem, Visibility,
};

use crate::error::{LuaRustError, Result};
use crate::fmt::{format_token_stream, Mode};

pub fn convert(source: &str) -> Result<String> {
    let file = crate::parse_rust_file(source)?;
    let comments = extract_comments(source);
    let source_lines: Vec<String> = source.lines().map(str::to_string).collect();
    let mut converter = Converter {
        out: String::new(),
        indent: 0,
        source_lines,
        comments,
        comment_idx: 0,
    };
    converter.emit_file(&file)?;
    // Validate that the generated LuaRust parses and lowers back to valid Rust syntax.
    let luars = converter.out;
    let tokens = crate::lexer::lex(&luars)?;
    let program = crate::parser::parse(tokens)?;
    let rust = crate::codegen::generate(&program);
    crate::validate_rust_syntax(&rust, "hasil terjemahan balik ke Rust")?;
    Ok(luars)
}

#[derive(Debug, Clone)]
struct RsComment {
    /// 1-based start line in source.
    line: usize,
    /// Raw comment text (`//...` or `/*...*/`).
    text: String,
    /// True for doc comments (`///`, `//!`, `/**`, `/*!`).
    is_doc: bool,
}

struct Converter {
    out: String,
    indent: usize,
    source_lines: Vec<String>,
    comments: Vec<RsComment>,
    comment_idx: usize,
}

impl Converter {
    fn line(&mut self, text: &str) {
        if !text.is_empty() {
            for _ in 0..self.indent {
                self.out.push_str("    ");
            }
            self.out.push_str(text);
        }
        self.out.push('\n');
    }

    fn emit_comment(&mut self, c: &RsComment) {
        let converted = format_rs_comment(c);
        for (i, part) in converted.lines().enumerate() {
            if i == 0 {
                self.line(part);
            } else if part.is_empty() {
                self.out.push('\n');
            } else {
                for _ in 0..self.indent {
                    self.out.push_str("    ");
                }
                self.out.push_str(part);
                self.out.push('\n');
            }
        }
    }

    fn flush_comments_before(&mut self, line: usize) {
        while let Some(c) = self.comments.get(self.comment_idx).cloned() {
            if c.line < line {
                self.comment_idx += 1;
                self.emit_comment(&c);
            } else {
                break;
            }
        }
    }

    fn flush_comments_through(&mut self, line: usize) {
        while let Some(c) = self.comments.get(self.comment_idx).cloned() {
            if c.line <= line {
                self.comment_idx += 1;
                self.emit_comment(&c);
            } else {
                break;
            }
        }
    }

    fn flush_remaining_comments(&mut self) {
        while let Some(c) = self.comments.get(self.comment_idx).cloned() {
            self.comment_idx += 1;
            self.emit_comment(&c);
        }
    }

    fn span_starts_with_comment(&self, span: Span) -> bool {
        let start = span.start();
        if start.line == 0 {
            return false;
        }
        let Some(line) = self.source_lines.get(start.line - 1) else {
            return false;
        };
        let rest: String = line.chars().skip(start.column).collect();
        rest.starts_with("//") || rest.starts_with("/*")
    }

    fn emit_attrs(&mut self, attrs: &[Attribute]) -> Result<()> {
        for attr in attrs {
            // Doc comments (`///`, `//!`, `/** */`, `/*! */`) are emitted verbatim
            // from the raw comment stream instead of `#[doc = "..."]`.
            if attr.path().is_ident("doc") && self.span_starts_with_comment(attr.span()) {
                continue;
            }
            self.flush_comments_before(attr.span().start().line);
            let s = format_ts(quote!(#attr), Mode::Type);
            if s.is_empty() {
                return Err(unsupported(attr.span(), "atribut kosong"));
            }
            self.line(&s);
        }
        Ok(())
    }

    fn emit_file(&mut self, file: &syn::File) -> Result<()> {
        if let Some(shebang) = &file.shebang {
            self.line(shebang);
        }
        self.emit_attrs(&file.attrs)?;
        for item in &file.items {
            self.emit_item(item)?;
        }
        self.flush_remaining_comments();
        Ok(())
    }

    fn emit_item(&mut self, item: &Item) -> Result<()> {
        self.flush_comments_before(item.span().start().line);
        let end_line = item.span().end().line;
        let res = match item {
            Item::Fn(f) => self.emit_fn(&f.attrs, &f.vis, false, &f.sig, Some(&f.block)),
            Item::Struct(s) => self.emit_struct(s),
            Item::Enum(e) => self.emit_enum(e),
            Item::Union(u) => self.emit_union(u),
            Item::Impl(i) => self.emit_impl(i),
            Item::Trait(t) => self.emit_trait(t),
            Item::TraitAlias(t) => self.emit_trait_alias(t),
            Item::Mod(m) => self.emit_mod(m),
            Item::ForeignMod(fm) => self.emit_foreign_mod(fm),
            Item::ExternCrate(ec) => {
                self.emit_attrs(&ec.attrs)?;
                let vis = render_vis(&ec.vis);
                let ident = &ec.ident;
                let rename = match &ec.rename {
                    Some((_, as_name)) => format!(" as {}", as_name),
                    None => String::new(),
                };
                self.line(&format!("{}extern crate {}{};", vis, ident, rename));
                Ok(())
            }
            Item::Use(u) => self.emit_use(&u.attrs, &u.vis, &u.leading_colon, &u.tree),
            Item::Const(c) => {
                self.emit_attrs(&c.attrs)?;
                let vis = render_vis(&c.vis);
                let ident = &c.ident;
                let generics = format_generics(&c.generics);
                let cty = &c.ty;
                let ty = format_ts(quote!(#cty), Mode::Type);
                let expr = self.inline_expr(&c.expr)?;
                self.line(&format!(
                    "{}const {}{}: {} = {};",
                    vis, ident, generics, ty, expr
                ));
                Ok(())
            }
            Item::Static(s) => {
                self.emit_attrs(&s.attrs)?;
                let vis = render_vis(&s.vis);
                let mutability = &s.mutability;
                let ident = &s.ident;
                let target = format_ts(quote!(#mutability #ident), Mode::Type);
                let sty = &s.ty;
                let ty = format_ts(quote!(#sty), Mode::Type);
                let expr = self.inline_expr(&s.expr)?;
                self.line(&format!(
                    "{}static {}: {} = {};",
                    vis, target, ty, expr
                ));
                Ok(())
            }
            Item::Type(t) => {
                self.emit_attrs(&t.attrs)?;
                let vis = render_vis(&t.vis);
                let ident = &t.ident;
                let generics = format_generics(&t.generics);
                let tty = &t.ty;
                let ty = format_ts(quote!(#tty), Mode::Type);
                self.line(&format!("{}type {}{} = {};", vis, ident, generics, ty));
                Ok(())
            }
            Item::Macro(m) => {
                self.emit_attrs(&m.attrs)?;
                if let Some(ident) = &m.ident {
                    let (open, close) = match m.mac.delimiter {
                        syn::MacroDelimiter::Brace(_) => ('{', '}'),
                        syn::MacroDelimiter::Paren(_) => ('(', ')'),
                        syn::MacroDelimiter::Bracket(_) => ('[', ']'),
                    };
                    let body = format_ts(m.mac.tokens.clone(), Mode::Expr);
                    let semi = if open == '{' { "" } else { ";" };
                    self.line(&format!(
                        "macro_rules! {} {}{}{}{}",
                        ident, open, body, close, semi
                    ));
                } else {
                    let mm = &m.mac;
                    let mac = format_ts(quote!(#mm), Mode::Expr);
                    self.line(&format!("{};", mac));
                }
                Ok(())
            }
            Item::Verbatim(ts) => {
                let s = format_ts(ts.clone(), Mode::Type);
                self.line(&s);
                Ok(())
            }
            other => Err(unsupported(
                other.span(),
                "item Rust ini",
            )),
        };
        res?;
        if !matches!(
            item,
            Item::Fn(_)
                | Item::Struct(_)
                | Item::Enum(_)
                | Item::Union(_)
                | Item::Impl(_)
                | Item::Trait(_)
                | Item::Mod(_)
                | Item::ForeignMod(_)
        ) {
            self.flush_comments_through(end_line);
        }
        Ok(())
    }

    fn emit_fn(
        &mut self,
        attrs: &[Attribute],
        vis: &Visibility,
        defaultness: bool,
        sig: &Signature,
        body: Option<&Block>,
    ) -> Result<()> {
        self.emit_attrs(attrs)?;
        let vis = render_vis(vis);
        let ident = &sig.ident;
        let generics = generics_without_where(&sig.generics);
        let header = format_ts(quote!(#ident #generics), Mode::Type);

        let mut params = Vec::new();
        for arg in &sig.inputs {
            let rendered = match arg {
                FnArg::Receiver(r) => format_ts(quote!(#r), Mode::Type),
                FnArg::Typed(t) => format_ts(quote!(#t), Mode::Type),
            };
            params.push(rendered);
        }
        if let Some(variadic) = &sig.variadic {
            params.push(format_ts(quote!(#variadic), Mode::Type));
        }
        let params = params.join(", ");

        let mut suffix_parts = Vec::new();
        if let ReturnType::Type(_, ty) = &sig.output {
            suffix_parts.push(format!("-> {}", format_ts(quote!(#ty), Mode::Type)));
        }
        if let Some(where_clause) = &sig.generics.where_clause {
            suffix_parts.push(format_ts(quote!(#where_clause), Mode::Type));
        }
        let suffix = if suffix_parts.is_empty() {
            String::new()
        } else {
            format!(" {}", suffix_parts.join(" "))
        };

        let default_kw = if defaultness { "default " } else { "" };
        let async_kw = if sig.asyncness.is_some() { "async " } else { "" };
        let const_kw = if sig.constness.is_some() { "const " } else { "" };
        let unsafe_kw = if sig.unsafety.is_some() { "unsafe " } else { "" };
        let abi_kw = match &sig.abi {
            Some(abi) => format!("{} ", format_ts(quote!(#abi), Mode::Type)),
            None => String::new(),
        };
        let signature = format!(
            "{}{}{}{}{}{}function {}({}){}",
            vis, default_kw, const_kw, async_kw, unsafe_kw, abi_kw, header, params, suffix
        );

        match body {
            None => {
                self.line(&format!("{};", signature));
                self.flush_comments_through(sig.span().end().line);
                Ok(())
            }
            Some(block) => {
                self.line(&signature);
                self.indent += 1;
                self.emit_fn_body(&block.stmts)?;
                self.flush_comments_before(block.brace_token.span.close().end().line);
                self.indent -= 1;
                self.line("end");
                Ok(())
            }
        }
    }

    fn emit_fn_body(&mut self, stmts: &[Stmt]) -> Result<()> {
        self.emit_tail_stmts(stmts)
    }

    /// Emit statements where the last expression is the value of the block.
    /// Non-structured tail expressions become explicit `return` statements;
    /// LuaRust control-flow blocks emit without a trailing semicolon so the
    /// generated Rust keeps them in tail position.
    fn emit_tail_stmts(&mut self, stmts: &[Stmt]) -> Result<()> {
        let Some((last, rest)) = stmts.split_last() else {
            return Ok(());
        };
        for stmt in rest {
            self.emit_stmt(stmt)?;
        }
        match last {
            Stmt::Expr(expr, None) => {
                self.flush_comments_before(expr.span().start().line);
                self.emit_tail_expr(expr)?;
                if !is_block_expr(expr) {
                    self.flush_comments_through(expr.span().end().line);
                }
                Ok(())
            }
            other => self.emit_stmt(other),
        }
    }

    fn emit_tail_expr(&mut self, expr: &Expr) -> Result<()> {
        match expr {
            Expr::If(e) => self.emit_if(e, true),
            Expr::Match(e) => self.emit_match(e, true),
            Expr::Block(b) if b.attrs.is_empty() => {
                let lbl = format_label(&b.label);
                self.line(&format!("{}do", lbl));
                self.indent += 1;
                self.emit_tail_stmts(&b.block.stmts)?;
                self.flush_comments_before(b.block.brace_token.span.close().end().line);
                self.indent -= 1;
                self.line("end");
                Ok(())
            }
            Expr::Unsafe(u) if u.attrs.is_empty() => {
                self.line("unsafe do");
                self.indent += 1;
                self.emit_tail_stmts(&u.block.stmts)?;
                self.flush_comments_before(u.block.brace_token.span.close().end().line);
                self.indent -= 1;
                self.line("end");
                Ok(())
            }
            Expr::Async(a) if a.attrs.is_empty() => {
                let kw = if a.capture.is_some() {
                    "async move do"
                } else {
                    "async do"
                };
                self.line(kw);
                self.indent += 1;
                self.emit_tail_stmts(&a.block.stmts)?;
                self.flush_comments_before(a.block.brace_token.span.close().end().line);
                self.indent -= 1;
                self.line("end");
                Ok(())
            }
            Expr::Const(c) if c.attrs.is_empty() => {
                self.line("const do");
                self.indent += 1;
                self.emit_tail_stmts(&c.block.stmts)?;
                self.flush_comments_before(c.block.brace_token.span.close().end().line);
                self.indent -= 1;
                self.line("end");
                Ok(())
            }
            Expr::Loop(e) => self.emit_loop(e),
            Expr::Return(_)
            | Expr::Break(_)
            | Expr::Continue(_)
            | Expr::Assign(_)
            | Expr::While(_)
            | Expr::ForLoop(_) => self.emit_expr_stmt(expr),
            Expr::Binary(b) if assign_binop(&b.op).is_some() => self.emit_expr_stmt(expr),
            other => {
                let s = self.inline_expr(other)?;
                self.line(&format!("return {};", s));
                Ok(())
            }
        }
    }

    fn emit_branch_stmts(&mut self, stmts: &[Stmt], tail: bool) -> Result<()> {
        if tail {
            self.emit_tail_stmts(stmts)
        } else {
            self.emit_block_stmts(stmts)
        }
    }

    fn emit_block_stmts(&mut self, stmts: &[Stmt]) -> Result<()> {
        for stmt in stmts {
            self.emit_stmt(stmt)?;
        }
        Ok(())
    }

    fn emit_stmt(&mut self, stmt: &Stmt) -> Result<()> {
        self.flush_comments_before(stmt.span().start().line);
        let end_line = stmt.span().end().line;
        match stmt {
            Stmt::Local(local) => {
                self.emit_attrs(&local.attrs)?;
                if let Some(init) = &local.init {
                    let lpat = &local.pat;
                    let pat = format_ts(quote!(#lpat), Mode::Type);
                    let value = self.inline_expr(&init.expr)?;
                    if let Some((_, diverge)) = &init.diverge {
                        self.line(&format!("local {} = {} else", pat, value));
                        self.indent += 1;
                        match &**diverge {
                            Expr::Block(b) => {
                                self.emit_block_stmts(&b.block.stmts)?;
                                self.flush_comments_before(b.block.brace_token.span.close().end().line);
                            }
                            other => {
                                self.emit_expr_stmt(other)?;
                            }
                        }
                        self.indent -= 1;
                        self.line("end");
                    } else {
                        self.line(&format!("local {} = {};", pat, value));
                        self.flush_comments_through(end_line);
                    }
                } else {
                    let lpat = &local.pat;
                    let pat = format_ts(quote!(#lpat), Mode::Type);
                    self.line(&format!("local {};", pat));
                    self.flush_comments_through(end_line);
                }
                Ok(())
            }
            Stmt::Item(item) => self.emit_item(item),
            Stmt::Expr(expr, _) => {
                self.emit_expr_stmt(expr)?;
                if !is_block_expr(expr) {
                    self.flush_comments_through(end_line);
                }
                Ok(())
            }
            Stmt::Macro(mac) => {
                self.emit_attrs(&mac.attrs)?;
                let mac_mac = &mac.mac;
                let s = format_ts(quote!(#mac_mac), Mode::Expr);
                self.line(&format!("{};", s));
                self.flush_comments_through(end_line);
                Ok(())
            }
        }
    }

    fn emit_expr_stmt(&mut self, expr: &Expr) -> Result<()> {
        match expr {
            Expr::If(e) => self.emit_if(e, false),
            Expr::While(e) => self.emit_while(e),
            Expr::ForLoop(e) => self.emit_for(e),
            Expr::Loop(e) => self.emit_loop(e),
            Expr::Match(e) => self.emit_match(e, false),
            Expr::Block(b) => self.emit_bare_block(b),
            Expr::Unsafe(u) => self.emit_unsafe_block(u),
            Expr::Async(a) => {
                let kw = if a.capture.is_some() {
                    "async move do"
                } else {
                    "async do"
                };
                self.line(kw);
                self.indent += 1;
                self.emit_block_stmts(&a.block.stmts)?;
                self.flush_comments_before(a.block.brace_token.span.close().end().line);
                self.indent -= 1;
                self.line("end");
                Ok(())
            }
            Expr::Const(c) => {
                self.line("const do");
                self.indent += 1;
                self.emit_block_stmts(&c.block.stmts)?;
                self.flush_comments_before(c.block.brace_token.span.close().end().line);
                self.indent -= 1;
                self.line("end");
                Ok(())
            }
            Expr::Assign(a) => {
                let left = self.inline_expr(&a.left)?;
                let right = self.inline_expr(&a.right)?;
                self.line(&format!("{} = {};", left, right));
                Ok(())
            }
            Expr::Binary(b) => {
                if let Some(op) = assign_binop(&b.op) {
                    let left = self.inline_expr(&b.left)?;
                    let right = self.inline_expr(&b.right)?;
                    self.line(&format!("{} {} {};", left, op, right));
                    Ok(())
                } else {
                    let s = self.inline_expr(expr)?;
                    self.line(&format!("{};", s));
                    Ok(())
                }
            }
            Expr::Return(r) => {
                match &r.expr {
                    Some(value) => {
                        let v = self.inline_expr(value)?;
                        self.line(&format!("return {};", v));
                    }
                    None => self.line("return;"),
                }
                Ok(())
            }
            Expr::Break(b) => {
                let label = b
                    .label
                    .as_ref()
                    .map(|l| format!(" {}", format_ts(quote!(#l), Mode::Expr)))
                    .unwrap_or_default();
                if let Some(value) = &b.expr {
                    let v = self.inline_expr(value)?;
                    self.line(&format!("break{} {};", label, v));
                } else {
                    self.line(&format!("break{};", label));
                }
                Ok(())
            }
            Expr::Continue(c) => {
                let label = c
                    .label
                    .as_ref()
                    .map(|l| format!(" {}", format_ts(quote!(#l), Mode::Expr)))
                    .unwrap_or_default();
                self.line(&format!("continue{};", label));
                Ok(())
            }
            other => {
                let s = self.inline_expr(other)?;
                self.line(&format!("{};", s));
                Ok(())
            }
        }
    }

    fn emit_if(&mut self, e: &syn::ExprIf, tail: bool) -> Result<()> {
        self.emit_attrs(&e.attrs)?;
        let cond = self.inline_expr(&e.cond)?;
        self.line(&format!("if {} then", cond));
        self.indent += 1;
        self.emit_branch_stmts(&e.then_branch.stmts, tail)?;
        self.flush_comments_before(e.then_branch.brace_token.span.close().end().line);
        self.indent -= 1;

        let mut current = &e.else_branch;
        while let Some((_, else_expr)) = current {
            match &**else_expr {
                Expr::If(nested) if nested.attrs.is_empty() => {
                    let cond = self.inline_expr(&nested.cond)?;
                    self.line(&format!("elseif {} then", cond));
                    self.indent += 1;
                    self.emit_branch_stmts(&nested.then_branch.stmts, tail)?;
                    self.flush_comments_before(
                        nested.then_branch.brace_token.span.close().end().line,
                    );
                    self.indent -= 1;
                    current = &nested.else_branch;
                }
                Expr::If(nested) => {
                    self.line("else");
                    self.indent += 1;
                    self.emit_if(nested, tail)?;
                    self.indent -= 1;
                    break;
                }
                Expr::Block(block) => {
                    self.line("else");
                    self.indent += 1;
                    if block.label.is_some() {
                        let lbl = format_label(&block.label);
                        self.line(&format!("{}do", lbl));
                        self.indent += 1;
                        self.emit_branch_stmts(&block.block.stmts, tail)?;
                        self.flush_comments_before(
                            block.block.brace_token.span.close().end().line,
                        );
                        self.indent -= 1;
                        self.line("end");
                    } else {
                        self.emit_branch_stmts(&block.block.stmts, tail)?;
                        self.flush_comments_before(
                            block.block.brace_token.span.close().end().line,
                        );
                    }
                    self.indent -= 1;
                    break;
                }
                other => {
                    self.line("else");
                    self.indent += 1;
                    if tail {
                        self.emit_tail_expr(other)?;
                    } else {
                        self.emit_expr_stmt(other)?;
                    }
                    self.indent -= 1;
                    break;
                }
            }
        }
        self.line("end");
        Ok(())
    }

    fn emit_while(&mut self, e: &syn::ExprWhile) -> Result<()> {
        self.emit_attrs(&e.attrs)?;
        let lbl = format_label(&e.label);
        let cond = self.inline_expr(&e.cond)?;
        self.line(&format!("{}while {} do", lbl, cond));
        self.indent += 1;
        self.emit_block_stmts(&e.body.stmts)?;
        self.flush_comments_before(e.body.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_for(&mut self, e: &syn::ExprForLoop) -> Result<()> {
        self.emit_attrs(&e.attrs)?;
        let lbl = format_label(&e.label);
        let epat = &e.pat;
        let pat = format_ts(quote!(#epat), Mode::Type);
        let iter = self.inline_expr(&e.expr)?;
        self.line(&format!("{}for {} in {} do", lbl, pat, iter));
        self.indent += 1;
        self.emit_block_stmts(&e.body.stmts)?;
        self.flush_comments_before(e.body.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_loop(&mut self, e: &syn::ExprLoop) -> Result<()> {
        self.emit_attrs(&e.attrs)?;
        let lbl = format_label(&e.label);
        self.line(&format!("{}loop do", lbl));
        self.indent += 1;
        self.emit_block_stmts(&e.body.stmts)?;
        self.flush_comments_before(e.body.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_match(&mut self, e: &syn::ExprMatch, tail: bool) -> Result<()> {
        self.emit_attrs(&e.attrs)?;
        let scrutinee = self.inline_expr(&e.expr)?;
        self.line(&format!("match {} do", scrutinee));
        self.indent += 1;
        for arm in &e.arms {
            self.flush_comments_before(arm.span().start().line);
            let guard = match &arm.guard {
                Some((_, g)) => quote!(if #g),
                None => TokenStream::new(),
            };
            let attrs = &arm.attrs;
            let pat = &arm.pat;
            let pattern = format_ts(quote!(#(#attrs)* #pat #guard), Mode::Type);
            let block_arm = match &*arm.body {
                Expr::Block(block) if block.attrs.is_empty() && block.label.is_none() => {
                    if tail || !block_has_tail(&block.block) {
                        Some(block)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(block) = block_arm {
                self.line(&format!("{} => do", pattern));
                self.indent += 1;
                if tail {
                    self.emit_tail_stmts(&block.block.stmts)?;
                } else {
                    self.emit_block_stmts(&block.block.stmts)?;
                }
                self.flush_comments_before(block.block.brace_token.span.close().end().line);
                self.indent -= 1;
                self.line("end");
            } else {
                let body = self.inline_expr(&arm.body)?;
                self.line(&format!("{} => {},", pattern, body));
                self.flush_comments_through(arm.span().end().line);
            }
        }
        self.flush_comments_before(e.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_bare_block(&mut self, b: &syn::ExprBlock) -> Result<()> {
        if !b.attrs.is_empty() {
            let s = format_ts(quote!(#b), Mode::Expr);
            self.line(&format!("{};", s));
            return Ok(());
        }
        let lbl = format_label(&b.label);
        self.line(&format!("{}do", lbl));
        self.indent += 1;
        self.emit_block_stmts(&b.block.stmts)?;
        self.flush_comments_before(b.block.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_unsafe_block(&mut self, u: &syn::ExprUnsafe) -> Result<()> {
        if !u.attrs.is_empty() {
            let s = format_ts(quote!(#u), Mode::Expr);
            self.line(&format!("{};", s));
            return Ok(());
        }
        self.line("unsafe do");
        self.indent += 1;
        self.emit_block_stmts(&u.block.stmts)?;
        self.flush_comments_before(u.block.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_struct(&mut self, s: &syn::ItemStruct) -> Result<()> {
        self.emit_attrs(&s.attrs)?;
        let vis = render_vis(&s.vis);
        let ident = &s.ident;
        let generics = generics_without_where(&s.generics);
        let where_clause = s.generics.where_clause.as_ref();
        match &s.fields {
            Fields::Named(fields) => {
                let header = format_ts(quote!(#ident #generics #where_clause), Mode::Type);
                self.line(&format!("{}struct {}", vis, header));
                self.indent += 1;
                for field in &fields.named {
                    self.flush_comments_before(field.span().start().line);
                    self.emit_attrs(&field.attrs)?;
                    let fvis = render_vis(&field.vis);
                    let fident = field.ident.as_ref().unwrap();
                    let fty = &field.ty;
                    let ty = format_ts(quote!(#fty), Mode::Type);
                    self.line(&format!("{}{}: {},", fvis, fident, ty));
                    self.flush_comments_through(field.span().end().line);
                }
                self.flush_comments_before(fields.brace_token.span.close().end().line);
                self.indent -= 1;
                self.line("end");
                Ok(())
            }
            Fields::Unnamed(fields) => {
                let header = format_ts(
                    quote!(#ident #generics #fields #where_clause),
                    Mode::Type,
                );
                self.line(&format!("{}struct {};", vis, header));
                self.flush_comments_through(s.span().end().line);
                Ok(())
            }
            Fields::Unit => {
                let header = format_ts(quote!(#ident #generics #where_clause), Mode::Type);
                self.line(&format!("{}struct {};", vis, header));
                self.flush_comments_through(s.span().end().line);
                Ok(())
            }
        }
    }

    fn emit_union(&mut self, u: &syn::ItemUnion) -> Result<()> {
        self.emit_attrs(&u.attrs)?;
        let vis = render_vis(&u.vis);
        let ident = &u.ident;
        let generics = generics_without_where(&u.generics);
        let where_clause = u.generics.where_clause.as_ref();
        let header = format_ts(quote!(#ident #generics #where_clause), Mode::Type);
        self.line(&format!("{}union {}", vis, header));
        self.indent += 1;
        for field in &u.fields.named {
            self.flush_comments_before(field.span().start().line);
            self.emit_attrs(&field.attrs)?;
            let fvis = render_vis(&field.vis);
            let fident = field.ident.as_ref().unwrap();
            let fty = &field.ty;
            let ty = format_ts(quote!(#fty), Mode::Type);
            self.line(&format!("{}{}: {},", fvis, fident, ty));
            self.flush_comments_through(field.span().end().line);
        }
        self.flush_comments_before(u.fields.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_enum(&mut self, e: &syn::ItemEnum) -> Result<()> {
        self.emit_attrs(&e.attrs)?;
        let vis = render_vis(&e.vis);
        let ident = &e.ident;
        let generics = generics_without_where(&e.generics);
        let where_clause = e.generics.where_clause.as_ref();
        let header = format_ts(quote!(#ident #generics #where_clause), Mode::Type);
        self.line(&format!("{}enum {}", vis, header));
        self.indent += 1;
        for variant in &e.variants {
            self.flush_comments_before(variant.span().start().line);
            self.emit_attrs(&variant.attrs)?;
            let vident = &variant.ident;
            let vfields = &variant.fields;
            let mut vts = quote!(#vident #vfields);
            if let Some((_, expr)) = &variant.discriminant {
                vts.extend(quote!(= #expr));
            }
            let v = format_ts(vts, Mode::Type);
            self.line(&format!("{},", v));
            self.flush_comments_through(variant.span().end().line);
        }
        self.flush_comments_before(e.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_impl(&mut self, item: &syn::ItemImpl) -> Result<()> {
        self.emit_attrs(&item.attrs)?;
        let default_kw = if item.defaultness.is_some() {
            "default "
        } else {
            ""
        };
        let unsafe_kw = if item.unsafety.is_some() {
            "unsafe "
        } else {
            ""
        };
        let generics = generics_without_where(&item.generics);
        let where_clause = item.generics.where_clause.as_ref();
        let self_ty = &item.self_ty;
        let header = match &item.trait_ {
            Some((neg, path, _)) => {
                if let Some(not) = neg {
                    format_ts(quote!(#generics #not #path for #self_ty #where_clause), Mode::Type)
                } else {
                    format_ts(quote!(#generics #path for #self_ty #where_clause), Mode::Type)
                }
            }
            None => format_ts(quote!(#generics #self_ty #where_clause), Mode::Type),
        };
        self.line(&format!("{}{}impl {}", default_kw, unsafe_kw, header));
        self.indent += 1;
        for impl_item in &item.items {
            self.flush_comments_before(impl_item.span().start().line);
            self.emit_impl_item(impl_item)?;
        }
        self.flush_comments_before(item.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_impl_item(&mut self, item: &ImplItem) -> Result<()> {
        match item {
            ImplItem::Fn(f) => self.emit_fn(
                &f.attrs,
                &f.vis,
                f.defaultness.is_some(),
                &f.sig,
                Some(&f.block),
            ),
            ImplItem::Const(c) => {
                self.emit_attrs(&c.attrs)?;
                let vis = render_vis(&c.vis);
                let default_kw = if c.defaultness.is_some() {
                    "default "
                } else {
                    ""
                };
                let ident = &c.ident;
                let generics = format_generics(&c.generics);
                let cty = &c.ty;
                let ty = format_ts(quote!(#cty), Mode::Type);
                let expr = self.inline_expr(&c.expr)?;
                self.line(&format!(
                    "{}{}const {}{}: {} = {};",
                    vis, default_kw, ident, generics, ty, expr
                ));
                self.flush_comments_through(c.span().end().line);
                Ok(())
            }
            ImplItem::Type(t) => {
                self.emit_attrs(&t.attrs)?;
                let vis = render_vis(&t.vis);
                let default_kw = if t.defaultness.is_some() {
                    "default "
                } else {
                    ""
                };
                let ident = &t.ident;
                let generics = format_generics(&t.generics);
                let tty = &t.ty;
                let ty = format_ts(quote!(#tty), Mode::Type);
                self.line(&format!(
                    "{}{}type {}{} = {};",
                    vis, default_kw, ident, generics, ty
                ));
                self.flush_comments_through(t.span().end().line);
                Ok(())
            }
            ImplItem::Macro(m) => {
                self.emit_attrs(&m.attrs)?;
                let mm = &m.mac;
                let s = format_ts(quote!(#mm), Mode::Expr);
                self.line(&format!("{};", s));
                self.flush_comments_through(m.span().end().line);
                Ok(())
            }
            ImplItem::Verbatim(ts) => {
                let s = format_ts(ts.clone(), Mode::Type);
                self.line(&s);
                Ok(())
            }
            other => Err(unsupported(other.span(), "item di dalam impl ini")),
        }
    }

    fn emit_trait(&mut self, item: &syn::ItemTrait) -> Result<()> {
        self.emit_attrs(&item.attrs)?;
        let vis = render_vis(&item.vis);
        let unsafe_kw = if item.unsafety.is_some() {
            "unsafe "
        } else {
            ""
        };
        let auto_kw = if item.auto_token.is_some() {
            "auto "
        } else {
            ""
        };
        let ident = &item.ident;
        let generics = generics_without_where(&item.generics);
        let mut header_ts = quote!(#ident #generics);
        if item.colon_token.is_some() {
            let bounds = &item.supertraits;
            header_ts.extend(quote!(: #bounds));
        }
        if let Some(where_clause) = &item.generics.where_clause {
            header_ts.extend(quote!(#where_clause));
        }
        let header = format_ts(header_ts, Mode::Type);
        self.line(&format!("{}{}{}trait {}", vis, unsafe_kw, auto_kw, header));
        self.indent += 1;
        for trait_item in &item.items {
            self.flush_comments_before(trait_item.span().start().line);
            self.emit_trait_item(trait_item)?;
        }
        self.flush_comments_before(item.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_trait_alias(&mut self, item: &syn::ItemTraitAlias) -> Result<()> {
        self.emit_attrs(&item.attrs)?;
        let vis = render_vis(&item.vis);
        let ident = &item.ident;
        let generics = &item.generics;
        let bounds = &item.bounds;
        let header = format_ts(quote!(#ident #generics = #bounds), Mode::Type);
        self.line(&format!("{}trait {};", vis, header));
        Ok(())
    }

    fn emit_trait_item(&mut self, item: &TraitItem) -> Result<()> {
        match item {
            TraitItem::Fn(f) => {
                self.emit_fn(&f.attrs, &Visibility::Inherited, false, &f.sig, f.default.as_ref())
            }
            TraitItem::Const(c) => {
                self.emit_attrs(&c.attrs)?;
                let ident = &c.ident;
                let generics = format_generics(&c.generics);
                let cty = &c.ty;
                let ty = format_ts(quote!(#cty), Mode::Type);
                if let Some((_, expr)) = &c.default {
                    let value = self.inline_expr(expr)?;
                    self.line(&format!("const {}{}: {} = {};", ident, generics, ty, value));
                } else {
                    self.line(&format!("const {}{}: {};", ident, generics, ty));
                }
                self.flush_comments_through(c.span().end().line);
                Ok(())
            }
            TraitItem::Type(t) => {
                self.emit_attrs(&t.attrs)?;
                let ident = &t.ident;
                let generics = format_generics(&t.generics);
                let mut s = format!("type {}{}", ident, generics);
                if t.colon_token.is_some() {
                    let bounds = &t.bounds;
                    s.push_str(&format!(": {}", format_ts(quote!(#bounds), Mode::Type)));
                }
                if let Some((_, ty)) = &t.default {
                    s.push_str(&format!(" = {}", format_ts(quote!(#ty), Mode::Type)));
                }
                s.push(';');
                self.line(&s);
                self.flush_comments_through(t.span().end().line);
                Ok(())
            }
            TraitItem::Macro(m) => {
                self.emit_attrs(&m.attrs)?;
                let mm = &m.mac;
                let s = format_ts(quote!(#mm), Mode::Expr);
                self.line(&format!("{};", s));
                self.flush_comments_through(m.span().end().line);
                Ok(())
            }
            TraitItem::Verbatim(ts) => {
                let s = format_ts(ts.clone(), Mode::Type);
                self.line(&s);
                Ok(())
            }
            other => Err(unsupported(other.span(), "item trait ini")),
        }
    }

    fn emit_foreign_mod(&mut self, fm: &syn::ItemForeignMod) -> Result<()> {
        self.emit_attrs(&fm.attrs)?;
        let unsafe_kw = if fm.unsafety.is_some() {
            "unsafe "
        } else {
            ""
        };
        let abi = &fm.abi;
        let abi_str = format_ts(quote!(#abi), Mode::Type);
        self.line(&format!("{}{}", unsafe_kw, abi_str));
        self.indent += 1;
        for item in &fm.items {
            self.flush_comments_before(item.span().start().line);
            self.emit_foreign_item(item)?;
        }
        self.flush_comments_before(fm.brace_token.span.close().end().line);
        self.indent -= 1;
        self.line("end");
        Ok(())
    }

    fn emit_foreign_item(&mut self, item: &ForeignItem) -> Result<()> {
        match item {
            ForeignItem::Fn(f) => self.emit_fn(&f.attrs, &f.vis, false, &f.sig, None),
            ForeignItem::Static(s) => {
                self.emit_attrs(&s.attrs)?;
                let vis = render_vis(&s.vis);
                let mutability = &s.mutability;
                let ident = &s.ident;
                let target = format_ts(quote!(#mutability #ident), Mode::Type);
                let sty = &s.ty;
                let ty = format_ts(quote!(#sty), Mode::Type);
                self.line(&format!("{}static {}: {};", vis, target, ty));
                self.flush_comments_through(s.span().end().line);
                Ok(())
            }
            ForeignItem::Type(t) => {
                self.emit_attrs(&t.attrs)?;
                let vis = render_vis(&t.vis);
                let ident = &t.ident;
                let generics = format_generics(&t.generics);
                self.line(&format!("{}type {}{};", vis, ident, generics));
                self.flush_comments_through(t.span().end().line);
                Ok(())
            }
            ForeignItem::Macro(m) => {
                self.emit_attrs(&m.attrs)?;
                let mm = &m.mac;
                let s = format_ts(quote!(#mm), Mode::Expr);
                self.line(&format!("{};", s));
                self.flush_comments_through(m.span().end().line);
                Ok(())
            }
            ForeignItem::Verbatim(ts) => {
                let s = format_ts(ts.clone(), Mode::Type);
                self.line(&s);
                Ok(())
            }
            other => Err(unsupported(other.span(), "item di dalam extern ini")),
        }
    }

    fn emit_mod(&mut self, m: &syn::ItemMod) -> Result<()> {
        self.emit_attrs(&m.attrs)?;
        let vis = render_vis(&m.vis);
        let unsafe_kw = if m.unsafety.is_some() {
            "unsafe "
        } else {
            ""
        };
        let ident = &m.ident;
        if let Some((brace, items)) = &m.content {
            self.line(&format!("{}{}mod {}", vis, unsafe_kw, ident));
            self.indent += 1;
            for item in items {
                self.emit_item(item)?;
            }
            self.flush_comments_before(brace.span.close().end().line);
            self.indent -= 1;
            self.line("end");
        } else {
            self.line(&format!("{}{}mod {};", vis, unsafe_kw, ident));
            self.flush_comments_through(m.span().end().line);
        }
        Ok(())
    }

    fn emit_use(
        &mut self,
        attrs: &[Attribute],
        vis: &Visibility,
        leading_colon: &Option<syn::Token![::]>,
        tree: &syn::UseTree,
    ) -> Result<()> {
        self.emit_attrs(attrs)?;
        let vis = render_vis(vis);
        let tree = format_ts(quote!(#leading_colon #tree), Mode::Type);
        self.line(&format!("{}use {};", vis, tree));
        Ok(())
    }

    /// Render an expression as an inline Rust-compatible LuaRust expression.
    /// Control-flow expressions are wrapped in parentheses so the line-oriented
    /// LuaRust parser keeps them together as one expression.
    fn inline_expr(&self, expr: &Expr) -> Result<String> {
        let ts = quote!(#expr);
        let needs_parens = stream_contains_control_kw(&ts);
        let raw = format_token_stream(ts, Mode::Expr);
        if raw.is_empty() {
            return Err(unsupported(expr.span(), "ekspresi kosong"));
        }
        if needs_parens {
            Ok(format!("({})", raw))
        } else {
            Ok(raw)
        }
    }
}

fn stream_contains_control_kw(ts: &TokenStream) -> bool {
    ts.clone().into_iter().any(|tt| match tt {
        TokenTree::Ident(ident) => matches!(
            ident.to_string().as_str(),
            "if" | "else"
                | "match"
                | "loop"
                | "while"
                | "for"
                | "return"
                | "break"
                | "continue"
                | "let"
        ),
        TokenTree::Group(g) if g.delimiter() == Delimiter::None => {
            stream_contains_control_kw(&g.stream())
        }
        _ => false,
    })
}

fn is_block_expr(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::If(_)
            | Expr::While(_)
            | Expr::ForLoop(_)
            | Expr::Loop(_)
            | Expr::Match(_)
            | Expr::Block(_)
            | Expr::Unsafe(_)
    )
}

fn format_label(label: &Option<syn::Label>) -> String {
    match label {
        Some(l) => {
            let name = &l.name;
            format!("{}: ", format_ts(quote!(#name), Mode::Expr))
        }
        None => String::new(),
    }
}

fn format_ts(ts: TokenStream, mode: Mode) -> String {
    format_token_stream(ts, mode)
}

fn render_vis(vis: &Visibility) -> String {
    let s = format_ts(quote!(#vis), Mode::Type);
    if s.is_empty() {
        String::new()
    } else {
        format!("{} ", s)
    }
}

fn generics_without_where(generics: &Generics) -> Generics {
    let mut g = generics.clone();
    g.where_clause = None;
    g
}

fn assign_binop(op: &BinOp) -> Option<&'static str> {
    match op {
        BinOp::AddAssign(_) => Some("+="),
        BinOp::SubAssign(_) => Some("-="),
        BinOp::MulAssign(_) => Some("*="),
        BinOp::DivAssign(_) => Some("/="),
        BinOp::RemAssign(_) => Some("%="),
        BinOp::BitXorAssign(_) => Some("^="),
        BinOp::BitAndAssign(_) => Some("&="),
        BinOp::BitOrAssign(_) => Some("|="),
        BinOp::ShlAssign(_) => Some("<<="),
        BinOp::ShrAssign(_) => Some(">>="),
        _ => None,
    }
}

fn block_has_tail(block: &Block) -> bool {
    matches!(block.stmts.last(), Some(Stmt::Expr(_, None)))
}

fn unsupported(span: Span, what: &str) -> LuaRustError {
    let start = span.start();
    let line = if start.line == 0 { 1 } else { start.line };
    let col = start.column + 1;
    LuaRustError::at(
        format!("belum didukung oleh LuaRust: {}", what),
        line,
        col,
        1,
    )
    .with_help("sederhanakan konstruksi tersebut atau tulis bagian itu sebagai ekspresi Rust di dalam tanda kurung")
}

fn format_generics(generics: &Generics) -> String {
    format_ts(quote!(#generics), Mode::Type)
}

fn format_rs_comment(c: &RsComment) -> String {
    if c.is_doc {
        return c.text.clone();
    }
    if let Some(rest) = c.text.strip_prefix("//") {
        return format!("--{}", rest);
    }
    if let Some(body) = c.text.strip_prefix("/*").and_then(|s| s.strip_suffix("*/")) {
        let mut level = 0usize;
        loop {
            let eq = "=".repeat(level);
            let close = format!("]{}]", eq);
            let conflicts_end = level == 0 && body.ends_with(']');
            if !conflicts_end && !body.contains(&close) {
                return format!("--[{}[{}]{}]", eq, body, eq);
            }
            level += 1;
        }
    }
    c.text.clone()
}

fn extract_comments(source: &str) -> Vec<RsComment> {
    let chars: Vec<char> = source.chars().collect();
    let len = chars.len();
    let mut pos = 0usize;
    let mut line = 1usize;
    let mut comments = Vec::new();

    // Skip UTF-8 BOM.
    if chars.first() == Some(&'\u{feff}') {
        pos = 1;
    }

    // Skip shebang on line 1.
    if pos + 2 <= len && chars[pos] == '#' && chars[pos + 1] == '!' && chars.get(pos + 2) != Some(&'[') {
        while pos < len && chars[pos] != '\n' && chars[pos] != '\r' {
            pos += 1;
        }
    }

    while pos < len {
        let c = chars[pos];
        if c == '\r' {
            pos += 1;
            if pos < len && chars[pos] == '\n' {
                pos += 1;
            }
            line += 1;
            continue;
        }
        if c == '\n' {
            pos += 1;
            line += 1;
            continue;
        }

        // Line comment: // ...
        if c == '/' && pos + 1 < len && chars[pos + 1] == '/' {
            let start = pos;
            let start_line = line;
            pos += 2;
            while pos < len && chars[pos] != '\n' && chars[pos] != '\r' {
                pos += 1;
            }
            let text: String = chars[start..pos].iter().collect();
            let is_doc = (text.starts_with("///") && !text.starts_with("////"))
                || text.starts_with("//!");
            comments.push(RsComment {
                line: start_line,
                text,
                is_doc,
            });
            continue;
        }

        // Block comment: /* ... */ (supports nesting)
        if c == '/' && pos + 1 < len && chars[pos + 1] == '*' {
            let start = pos;
            let start_line = line;
            let mut depth = 1usize;
            pos += 2;
            while pos < len && depth > 0 {
                if chars[pos] == '\n' {
                    line += 1;
                    pos += 1;
                } else if chars[pos] == '\r' {
                    pos += 1;
                    if pos < len && chars[pos] == '\n' {
                        pos += 1;
                    }
                    line += 1;
                } else if chars[pos] == '/' && pos + 1 < len && chars[pos + 1] == '*' {
                    depth += 1;
                    pos += 2;
                } else if chars[pos] == '*' && pos + 1 < len && chars[pos + 1] == '/' {
                    depth -= 1;
                    pos += 2;
                } else {
                    pos += 1;
                }
            }
            let text: String = chars[start..pos].iter().collect();
            let is_doc = (text.starts_with("/**")
                && !text.starts_with("/***")
                && text != "/**/")
                || text.starts_with("/*!");
            comments.push(RsComment {
                line: start_line,
                text,
                is_doc,
            });
            continue;
        }

        // Raw string: r"...", r#"..."#, br#"..."#, cr#"..."#
        let raw_prefix = if c == 'r' {
            Some(1)
        } else if (c == 'b' || c == 'c') && chars.get(pos + 1) == Some(&'r') {
            Some(2)
        } else {
            None
        };
        if let Some(off) = raw_prefix {
            let mut i = pos + off;
            let mut hashes = 0usize;
            while i < len && chars[i] == '#' {
                hashes += 1;
                i += 1;
            }
            if chars.get(i) == Some(&'"') {
                pos = i + 1;
                while pos < len {
                    if chars[pos] == '\n' {
                        line += 1;
                        pos += 1;
                        continue;
                    }
                    if chars[pos] == '"' {
                        let ok = (0..hashes).all(|h| chars.get(pos + 1 + h) == Some(&'#'));
                        if ok {
                            pos += 1 + hashes;
                            break;
                        }
                    }
                    pos += 1;
                }
                continue;
            }
        }

        // Normal, byte, or C string: "...", b"...", c"..."
        let str_prefix = if c == '"' {
            Some(1)
        } else if (c == 'b' || c == 'c') && chars.get(pos + 1) == Some(&'"') {
            Some(2)
        } else {
            None
        };
        if let Some(off) = str_prefix {
            pos += off;
            while pos < len {
                if chars[pos] == '\\' {
                    pos += 1;
                    if pos < len {
                        if chars[pos] == '\n' {
                            line += 1;
                        }
                        pos += 1;
                    }
                    continue;
                }
                if chars[pos] == '\n' {
                    line += 1;
                }
                if chars[pos] == '"' {
                    pos += 1;
                    break;
                }
                pos += 1;
            }
            continue;
        }

        // Char literal: 'x' or '\...' (avoid treating lifetimes like `'a` as strings).
        if c == '\'' || (c == 'b' && chars.get(pos + 1) == Some(&'\'')) {
            let q = if c == '\'' { pos } else { pos + 1 };
            let is_char = chars.get(q + 1) == Some(&'\\') || chars.get(q + 2) == Some(&'\'');
            if is_char {
                pos = q + 1;
                while pos < len {
                    if chars[pos] == '\\' {
                        pos += 2;
                        continue;
                    }
                    if chars[pos] == '\'' {
                        pos += 1;
                        break;
                    }
                    pos += 1;
                }
                continue;
            }
        }

        pos += 1;
    }

    comments
}
