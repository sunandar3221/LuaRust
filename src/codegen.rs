use std::collections::HashSet;

use crate::ast::*;
use crate::fmt::{format_luars_tokens, format_raw_tokens, Mode};
use crate::lexer::{Token, TokenKind};

/// Generate Rust source from a LuaRust AST.
pub fn generate(program: &Program) -> String {
    let mut user_fns = HashSet::new();
    let mut has_main = false;
    let mut has_top_exec = false;

    for stmt in &program.stmts {
        if let Stmt::Function { header, .. } = stmt {
            if let Some(first) = header.first() {
                if first.kind == TokenKind::Ident {
                    user_fns.insert(first.text.clone());
                    if first.text == "main" {
                        has_main = true;
                    }
                }
            }
        } else if is_exec_stmt(stmt) {
            has_top_exec = true;
        }
    }

    let mut cg = Codegen {
        out: String::new(),
        indent: 0,
        uses_lua_rt: false,
        user_fns,
        mut_vars: HashSet::new(),
        lua_vars: HashSet::new(),
    };

    if !has_main && has_top_exec {
        let mut items = Vec::new();
        let mut execs = Vec::new();
        let mut pending_comments = Vec::new();

        for stmt in &program.stmts {
            match stmt {
                Stmt::Comment(_) => pending_comments.push(stmt),
                s if is_exec_stmt(s) => {
                    execs.append(&mut pending_comments);
                    execs.push(s);
                }
                s => {
                    items.append(&mut pending_comments);
                    items.push(s);
                }
            }
        }
        execs.append(&mut pending_comments);

        for stmt in items {
            cg.emit_stmt(stmt);
        }

        let prev_mut = std::mem::take(&mut cg.mut_vars);
        let prev_lua = std::mem::take(&mut cg.lua_vars);
        collect_scope_info_refs(&execs, &mut cg.mut_vars, &mut cg.lua_vars);

        if !cg.out.is_empty() && !cg.out.ends_with("\n\n") {
            cg.out.push('\n');
        }
        cg.line("fn main() {");
        cg.indent += 1;
        for stmt in execs {
            cg.emit_stmt(stmt);
        }
        cg.indent -= 1;
        cg.line("}");

        cg.mut_vars = prev_mut;
        cg.lua_vars = prev_lua;
    } else {
        cg.emit_stmts(&program.stmts);
    }

    if cg.uses_lua_rt {
        if !cg.out.is_empty() && !cg.out.ends_with("\n\n") {
            cg.out.push('\n');
        }
        cg.out.push_str(LUA_RUNTIME);
    }

    if !cg.out.ends_with('\n') && !cg.out.is_empty() {
        cg.out.push('\n');
    }
    cg.out
}

fn is_exec_stmt(stmt: &Stmt) -> bool {
    matches!(
        stmt,
        Stmt::Local { .. }
            | Stmt::Assign { .. }
            | Stmt::Expr(_)
            | Stmt::Return(_)
            | Stmt::Break(_)
            | Stmt::Continue(_)
            | Stmt::If { .. }
            | Stmt::While { .. }
            | Stmt::ForRange { .. }
            | Stmt::ForIn { .. }
            | Stmt::Loop { .. }
            | Stmt::Repeat { .. }
            | Stmt::Match { .. }
            | Stmt::Block { .. }
    )
}

fn collect_scope_info(stmts: &[Stmt], mut_vars: &mut HashSet<String>, lua_vars: &mut HashSet<String>) {
    for stmt in stmts {
        collect_stmt_info(stmt, mut_vars, lua_vars);
    }
}

fn collect_scope_info_refs(stmts: &[&Stmt], mut_vars: &mut HashSet<String>, lua_vars: &mut HashSet<String>) {
    for stmt in stmts {
        collect_stmt_info(stmt, mut_vars, lua_vars);
    }
}

fn collect_stmt_info(stmt: &Stmt, mut_vars: &mut HashSet<String>, lua_vars: &mut HashSet<String>) {
    match stmt {
        Stmt::Assign { target, value, .. } => {
            if has_top_level_comma(target) && !target.first().is_some_and(|t| t.is_punct("(")) {
                for part in split_top_level_comma(target) {
                    if let Some(first) = part.first() {
                        if first.kind == TokenKind::Ident && first.text != "_" {
                            mut_vars.insert(first.text.clone());
                        }
                    }
                }
            } else if let Some(first) = target.first() {
                if first.kind == TokenKind::Ident {
                    mut_vars.insert(first.text.clone());
                    if is_lua_val_expr(&value.tokens) {
                        lua_vars.insert(first.text.clone());
                    }
                }
            }
        }
        Stmt::Local { left, init, else_body } => {
            if let Some(name) = simple_local_name(left) {
                if let Some(expr) = init {
                    if is_lua_val_expr(&expr.tokens) {
                        lua_vars.insert(name);
                    }
                }
            }
            if let Some(block) = else_body {
                collect_scope_info(block, mut_vars, lua_vars);
            }
        }
        Stmt::If {
            then_body,
            elifs,
            else_body,
            ..
        } => {
            collect_scope_info(then_body, mut_vars, lua_vars);
            for (_, body) in elifs {
                collect_scope_info(body, mut_vars, lua_vars);
            }
            if let Some(body) = else_body {
                collect_scope_info(body, mut_vars, lua_vars);
            }
        }
        Stmt::While { body, .. }
        | Stmt::ForRange { body, .. }
        | Stmt::ForIn { body, .. }
        | Stmt::Loop { body, .. }
        | Stmt::Repeat { body, .. }
        | Stmt::Block { body, .. } => {
            collect_scope_info(body, mut_vars, lua_vars);
        }
        Stmt::Match { arms, .. } => {
            for entry in arms {
                if let MatchEntry::Arm(arm) = entry {
                    if let MatchBody::Block(block) = &arm.body {
                        collect_scope_info(block, mut_vars, lua_vars);
                    }
                }
            }
        }
        _ => {}
    }
}

fn simple_local_name(left: &[Token]) -> Option<String> {
    if left.len() == 1 && left[0].kind == TokenKind::Ident && left[0].text != "_" {
        Some(left[0].text.clone())
    } else {
        None
    }
}

fn is_lua_val_expr(tokens: &[Token]) -> bool {
    if tokens.len() == 1 && tokens[0].is_ident("nil") {
        return true;
    }
    if tokens.len() >= 3 && tokens[0].is_ident("tonumber") && tokens[1].is_punct("(") {
        return true;
    }
    false
}

struct Codegen {
    out: String,
    indent: usize,
    uses_lua_rt: bool,
    user_fns: HashSet<String>,
    mut_vars: HashSet<String>,
    lua_vars: HashSet<String>,
}

impl Codegen {
    fn line(&mut self, text: &str) {
        if !text.is_empty() {
            for _ in 0..self.indent {
                self.out.push_str("    ");
            }
            self.out.push_str(text);
        }
        self.out.push('\n');
    }

    fn comment(&mut self, text: &str) {
        let converted = convert_comment(text);
        for (i, line) in converted.lines().enumerate() {
            if i == 0 {
                self.line(line);
            } else if line.is_empty() {
                self.out.push('\n');
            } else {
                for _ in 0..self.indent {
                    self.out.push_str("    ");
                }
                self.out.push_str(line);
                self.out.push('\n');
            }
        }
    }

    fn emit_stmts(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            self.emit_stmt(stmt);
        }
    }

    fn emit_fn_body(&mut self, stmts: &[Stmt]) {
        let prev_mut = std::mem::take(&mut self.mut_vars);
        let prev_lua = std::mem::take(&mut self.lua_vars);
        collect_scope_info(stmts, &mut self.mut_vars, &mut self.lua_vars);
        self.emit_stmts(stmts);
        self.mut_vars = prev_mut;
        self.lua_vars = prev_lua;
    }

    fn emit_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Shebang(text) => self.line(text),
            Stmt::Comment(text) => self.comment(text),
            Stmt::Attribute(tokens) => {
                let s = format_luars_tokens(tokens, Mode::Type);
                self.line(&s);
            }
            Stmt::Use { vis, tree } => {
                let t = format_luars_tokens(tree, Mode::Type);
                self.line(&format!("{}use {};", vis, t));
            }
            Stmt::RawDecl { prefix, tokens } => {
                let t = format_luars_tokens(tokens, Mode::Type);
                self.line(&format!("{} {};", prefix, t));
            }
            Stmt::Struct { vis, header, kind } => {
                let h = format_luars_tokens(header, Mode::Type);
                match kind {
                    StructKind::Named(members) => {
                        self.line(&format!("{}struct {} {{", vis, h));
                        self.indent += 1;
                        self.emit_members(members);
                        self.indent -= 1;
                        self.line("}");
                    }
                    StructKind::Tuple | StructKind::Unit => {
                        self.line(&format!("{}struct {};", vis, h));
                    }
                }
            }
            Stmt::Enum {
                vis,
                header,
                members,
            } => {
                let h = format_luars_tokens(header, Mode::Type);
                self.line(&format!("{}enum {} {{", vis, h));
                self.indent += 1;
                self.emit_members(members);
                self.indent -= 1;
                self.line("}");
            }
            Stmt::Impl {
                defaultness,
                unsafety,
                header,
                body,
            } => {
                let h = format_luars_tokens(header, Mode::Type);
                let default_kw = if *defaultness { "default " } else { "" };
                let unsafe_kw = if *unsafety { "unsafe " } else { "" };
                self.line(&format!("{}{}impl {} {{", default_kw, unsafe_kw, h));
                self.indent += 1;
                self.emit_stmts(body);
                self.indent -= 1;
                self.line("}");
            }
            Stmt::Trait {
                vis,
                unsafety,
                auto,
                header,
                body,
            } => {
                let h = format_luars_tokens(header, Mode::Type);
                let unsafe_kw = if *unsafety { "unsafe " } else { "" };
                let auto_kw = if *auto { "auto " } else { "" };
                match body {
                    None => self.line(&format!("{}{}{}trait {};", vis, unsafe_kw, auto_kw, h)),
                    Some(body) => {
                        self.line(&format!("{}{}{}trait {} {{", vis, unsafe_kw, auto_kw, h));
                        self.indent += 1;
                        self.emit_stmts(body);
                        self.indent -= 1;
                        self.line("}");
                    }
                }
            }
            Stmt::Union {
                vis,
                header,
                members,
            } => {
                let h = format_luars_tokens(header, Mode::Type);
                self.line(&format!("{}union {} {{", vis, h));
                self.indent += 1;
                self.emit_members(members);
                self.indent -= 1;
                self.line("}");
            }
            Stmt::ForeignMod {
                unsafety,
                abi,
                body,
            } => {
                let unsafe_kw = if *unsafety { "unsafe " } else { "" };
                let abi_str = abi.as_deref().unwrap_or("extern");
                self.line(&format!("{}{} {{", unsafe_kw, abi_str));
                self.indent += 1;
                self.emit_stmts(body);
                self.indent -= 1;
                self.line("}");
            }
            Stmt::MacroRules {
                name,
                open,
                close,
                body,
            } => {
                let b = format_raw_tokens(body, Mode::Expr);
                let semi = if *open == '{' { "" } else { ";" };
                self.line(&format!(
                    "macro_rules! {} {}{}{}{}",
                    name.text, open, b, close, semi
                ));
            }
            Stmt::Mod {
                vis,
                unsafety,
                header,
                body,
            } => {
                let h = format_luars_tokens(header, Mode::Type);
                let unsafe_kw = if *unsafety { "unsafe " } else { "" };
                match body {
                    None => self.line(&format!("{}{}mod {};", vis, unsafe_kw, h)),
                    Some(body) => {
                        self.line(&format!("{}{}mod {} {{", vis, unsafe_kw, h));
                        self.indent += 1;
                        self.emit_stmts(body);
                        self.indent -= 1;
                        self.line("}");
                    }
                }
            }
            Stmt::Function {
                vis,
                defaultness,
                constness,
                asyncness,
                unsafety,
                abi,
                header,
                params,
                suffix,
                body,
            } => {
                let h = format_luars_tokens(header, Mode::Type);
                let p = format_luars_tokens(params, Mode::Type);
                let s = format_luars_tokens(suffix, Mode::Type);
                let default_kw = if *defaultness { "default " } else { "" };
                let const_kw = if *constness { "const " } else { "" };
                let async_kw = if *asyncness { "async " } else { "" };
                let unsafe_kw = if *unsafety { "unsafe " } else { "" };
                let abi_kw = match abi {
                    Some(a) => format!("{} ", a),
                    None => String::new(),
                };
                let suffix_part = if s.is_empty() {
                    String::new()
                } else {
                    format!(" {}", s)
                };
                let sig = format!(
                    "{}{}{}{}{}{}fn {}({}){}",
                    vis, default_kw, const_kw, async_kw, unsafe_kw, abi_kw, h, p, suffix_part
                );
                match body {
                    None => self.line(&format!("{};", sig)),
                    Some(body) => {
                        self.line(&format!("{} {{", sig));
                        self.indent += 1;
                        self.emit_fn_body(body);
                        self.indent -= 1;
                        self.line("}");
                    }
                }
            }
            Stmt::Local {
                left,
                init,
                else_body,
            } => {
                let mut l = format_luars_tokens(left, Mode::Type);
                let is_multi = has_top_level_comma(left) && !left.first().is_some_and(|t| t.is_punct("("));
                if is_multi {
                    let parts: Vec<String> = split_top_level_comma(left)
                        .into_iter()
                        .map(|p| {
                            let mut s = format_luars_tokens(p, Mode::Type);
                            if let Some(name) = simple_local_name(p) {
                                if self.mut_vars.contains(&name) {
                                    s = format!("mut {}", s);
                                }
                            }
                            s
                        })
                        .collect();
                    l = format!("({})", parts.join(", "));
                } else if let Some(name) = simple_local_name(left) {
                    if self.mut_vars.contains(&name) {
                        l = format!("mut {}", l);
                    }
                }
                match (init, else_body) {
                    (Some(expr), Some(block)) => {
                        let e = self.lower_tokens(&expr.tokens);
                        self.line(&format!("let {} = {} else {{", l, e));
                        self.indent += 1;
                        self.emit_stmts(block);
                        self.indent -= 1;
                        self.line("};");
                    }
                    (Some(expr), None) => {
                        let e = if is_multi && has_top_level_comma(&expr.tokens) && !expr.tokens.first().is_some_and(|t| t.is_punct("(")) {
                            let parts: Vec<String> = split_top_level_comma(&expr.tokens)
                                .into_iter()
                                .map(|p| self.lower_tokens(p))
                                .collect();
                            format!("({})", parts.join(", "))
                        } else {
                            self.lower_tokens(&expr.tokens)
                        };
                        self.line(&format!("let {} = {};", l, e));
                    }
                    (None, _) => self.line(&format!("let {};", l)),
                }
            }
            Stmt::Assign { target, op, value } => {
                let is_multi = op == "="
                    && has_top_level_comma(target)
                    && !target.first().is_some_and(|t| t.is_punct("("));
                if is_multi {
                    let t_parts: Vec<String> = split_top_level_comma(target)
                        .into_iter()
                        .map(|p| format_luars_tokens(p, Mode::Expr))
                        .collect();
                    let v_parts: Vec<String> = split_top_level_comma(&value.tokens)
                        .into_iter()
                        .map(|p| self.lower_tokens(p))
                        .collect();
                    self.line(&format!("({}) = ({});", t_parts.join(", "), v_parts.join(", ")));
                } else {
                    let t = format_luars_tokens(target, Mode::Expr);
                    let v = self.lower_tokens(&value.tokens);
                    self.line(&format!("{} {} {};", t, op, v));
                }
            }
            Stmt::Expr(expr) => {
                let e = self.lower_tokens(&expr.tokens);
                self.line(&format!("{};", e));
            }
            Stmt::Return(value) => match value {
                Some(expr) => {
                    let e = self.lower_tokens(&expr.tokens);
                    self.line(&format!("return {};", e));
                }
                None => self.line("return;"),
            },
            Stmt::Break(value) => match value {
                Some(expr) => {
                    let e = self.lower_tokens(&expr.tokens);
                    self.line(&format!("break {};", e));
                }
                None => self.line("break;"),
            },
            Stmt::Continue(value) => match value {
                Some(expr) => {
                    let e = self.lower_tokens(&expr.tokens);
                    self.line(&format!("continue {};", e));
                }
                None => self.line("continue;"),
            },
            Stmt::If {
                cond,
                then_body,
                elifs,
                else_body,
            } => {
                let c = self.lower_cond(&cond.tokens);
                self.line(&format!("if {} {{", c));
                self.indent += 1;
                self.emit_stmts(then_body);
                self.indent -= 1;
                for (cond, body) in elifs {
                    let ec = self.lower_cond(&cond.tokens);
                    self.line(&format!("}} else if {} {{", ec));
                    self.indent += 1;
                    self.emit_stmts(body);
                    self.indent -= 1;
                }
                if let Some(body) = else_body {
                    self.line("} else {");
                    self.indent += 1;
                    self.emit_stmts(body);
                    self.indent -= 1;
                }
                self.line("}");
            }
            Stmt::While { label, cond, body } => {
                let lbl = label_prefix(label);
                let c = self.lower_cond(&cond.tokens);
                self.line(&format!("{}while {} {{", lbl, c));
                self.indent += 1;
                self.emit_stmts(body);
                self.indent -= 1;
                self.line("}");
            }
            Stmt::ForRange {
                label,
                var,
                start,
                end,
                step,
                body,
            } => {
                let lbl = label_prefix(label);
                let v = format_luars_tokens(var, Mode::Type);
                let s = self.lower_tokens(&start.tokens);
                let e = self.lower_tokens(&end.tokens);
                if let Some(step_expr) = step {
                    let st = self.lower_tokens(&step_expr.tokens);
                    self.line("{");
                    self.indent += 1;
                    self.line(&format!("let mut {} = {};", v, s));
                    self.line(&format!("let __step = {};", st));
                    self.line(&format!("let __end = {};", e));
                    self.line(&format!(
                        "{}while (__step > 0 && {} <= __end) || (__step < 0 && {} >= __end) {{",
                        lbl, v, v
                    ));
                    self.indent += 1;
                    self.emit_stmts(body);
                    self.line(&format!("{} += __step;", v));
                    self.indent -= 1;
                    self.line("}");
                    self.indent -= 1;
                    self.line("}");
                } else {
                    self.line(&format!("{}for {} in {}..={} {{", lbl, v, s, e));
                    self.indent += 1;
                    self.emit_stmts(body);
                    self.indent -= 1;
                    self.line("}");
                }
            }
            Stmt::ForIn {
                label,
                var,
                iter,
                body,
            } => {
                let lbl = label_prefix(label);
                let v = format_luars_tokens(var, Mode::Type);
                let it = self.lower_tokens(&iter.tokens);
                self.line(&format!("{}{} in {} {{", lbl, format!("for {}", v), it));
                self.indent += 1;
                self.emit_stmts(body);
                self.indent -= 1;
                self.line("}");
            }
            Stmt::Loop { label, body } => {
                let lbl = label_prefix(label);
                self.line(&format!("{}loop {{", lbl));
                self.indent += 1;
                self.emit_stmts(body);
                self.indent -= 1;
                self.line("}");
            }
            Stmt::Repeat { body, until } => {
                self.line("loop {");
                self.indent += 1;
                self.emit_stmts(body);
                let cond = self.lower_cond(&until.tokens);
                self.line(&format!("if {} {{ break; }}", cond));
                self.indent -= 1;
                self.line("}");
            }
            Stmt::Match { scrutinee, arms } => {
                let sc = self.lower_tokens(&scrutinee.tokens);
                self.line(&format!("match {} {{", sc));
                self.indent += 1;
                for entry in arms {
                    match entry {
                        MatchEntry::Comment(text) => self.comment(text),
                        MatchEntry::Arm(arm) => {
                            let pat = format_luars_tokens(&arm.pattern, Mode::Expr);
                            match &arm.body {
                                MatchBody::Expr(expr) => {
                                    let e = self.lower_tokens(&expr.tokens);
                                    self.line(&format!("{} => {},", pat, e));
                                }
                                MatchBody::Block(block) => {
                                    self.line(&format!("{} => {{", pat));
                                    self.indent += 1;
                                    self.emit_stmts(block);
                                    self.indent -= 1;
                                    self.line("}");
                                }
                            }
                        }
                    }
                }
                self.indent -= 1;
                self.line("}");
            }
            Stmt::Block {
                label,
                unsafety,
                asyncness,
                mov,
                constness,
                body,
            } => {
                let lbl = label_prefix(label);
                let prefix = if *unsafety {
                    "unsafe "
                } else if *asyncness && *mov {
                    "async move "
                } else if *asyncness {
                    "async "
                } else if *constness {
                    "const "
                } else {
                    ""
                };
                self.line(&format!("{}{}{{", lbl, prefix));
                self.indent += 1;
                self.emit_stmts(body);
                self.indent -= 1;
                self.line("}");
            }
        }
    }

    fn emit_members(&mut self, members: &[Member]) {
        for member in members {
            if member.is_comment {
                if let Some(tok) = member.tokens.first() {
                    self.comment(&tok.text);
                }
                continue;
            }
            let s = format_luars_tokens(&member.tokens, Mode::Type);
            if member.is_attribute {
                self.line(&s);
            } else if s.ends_with(',') {
                self.line(&s);
            } else {
                self.line(&format!("{},", s));
            }
        }
    }

    fn lower_cond(&mut self, tokens: &[Token]) -> String {
        if tokens.first().is_some_and(|t| t.is_ident("local")) {
            let rest = self.lower_tokens(&tokens[1..]);
            return format!("let {}", rest);
        }
        if tokens.len() == 1
            && tokens[0].kind == TokenKind::Ident
            && self.lua_vars.contains(&tokens[0].text)
        {
            self.uses_lua_rt = true;
            return format!("__lua::truthy(&{})", tokens[0].text);
        }
        if tokens.len() == 2
            && tokens[0].is_ident("not")
            && tokens[1].kind == TokenKind::Ident
            && self.lua_vars.contains(&tokens[1].text)
        {
            self.uses_lua_rt = true;
            return format!("!__lua::truthy(&{})", tokens[1].text);
        }
        self.lower_tokens(tokens)
    }

    fn lower_tokens(&mut self, tokens: &[Token]) -> String {
        // String concatenation: `a .. b` when at least one operand contains a string literal.
        if let Some(parts) = split_top_level_concat(tokens) {
            if parts.iter().any(|p| contains_str_literal(p)) {
                let fmt_str = "{}".repeat(parts.len());
                let args: Vec<String> = parts.iter().map(|p| self.lower_tokens(p)).collect();
                return format!("format!(\"{}\", {})", fmt_str, args.join(", "));
            }
        }

        // Fast path: check if any Lua builtin / nil / nested group appears.
        let mut out = String::new();
        let mut rewritten = false;
        let mut i = 0usize;
        while i < tokens.len() {
            let tok = &tokens[i];
            let need_space = !out.is_empty()
                && needs_space_between(tokens.get(i.wrapping_sub(1)), tok);

            // `not <lua_var>`
            if tok.is_ident("not")
                && tokens
                    .get(i + 1)
                    .is_some_and(|t| t.kind == TokenKind::Ident && self.lua_vars.contains(&t.text))
            {
                if need_space {
                    out.push(' ');
                }
                self.uses_lua_rt = true;
                rewritten = true;
                out.push_str(&format!("!__lua::truthy(&{})", tokens[i + 1].text));
                i += 2;
                continue;
            }

            // Lua length operator: `#xs` -> `((xs).len() as i64)`
            if tok.is_punct("#")
                && tokens
                    .get(i + 1)
                    .is_some_and(|t| t.kind == TokenKind::Ident)
            {
                if need_space {
                    out.push(' ');
                }
                rewritten = true;
                out.push_str(&format!("(({}).len() as i64)", tokens[i + 1].text));
                i += 2;
                continue;
            }

            // `nil`
            if tok.is_ident("nil") {
                if need_space {
                    out.push(' ');
                }
                self.uses_lua_rt = true;
                rewritten = true;
                out.push_str("__lua::LuaVal::Nil");
                i += 1;
                continue;
            }

            // Two-ident dot builtin: `io.write(...)`, `io.read(...)`, `os.time(...)`, `math.*`
            if tok.kind == TokenKind::Ident
                && tokens.get(i + 1).is_some_and(|t| t.is_punct("."))
                && tokens.get(i + 2).is_some_and(|t| t.kind == TokenKind::Ident)
            {
                let ns = tok.text.as_str();
                let name = tokens[i + 2].text.as_str();
                if ns == "math" && name == "pi" {
                    if need_space {
                        out.push(' ');
                    }
                    rewritten = true;
                    out.push_str("std::f64::consts::PI");
                    i += 3;
                    continue;
                }
                if tokens.get(i + 3).is_some_and(|t| t.is_punct("(")) {
                    if let Some((args, end_idx)) = extract_paren_args(tokens, i + 3) {
                        if let Some(rendered) = self.lower_ns_call(ns, name, &args) {
                            if need_space {
                                out.push(' ');
                            }
                            rewritten = true;
                            out.push_str(&rendered);
                            i = end_idx + 1;
                            continue;
                        }
                    }
                }
            }

            // Single-ident builtin call: `print(...)`, `tostring(...)`, `tonumber(...)`
            if tok.kind == TokenKind::Ident
                && !self.user_fns.contains(&tok.text)
                && tokens.get(i + 1).is_some_and(|t| t.is_punct("("))
            {
                if let Some((args, end_idx)) = extract_paren_args(tokens, i + 1) {
                    if let Some(rendered) = self.lower_builtin_call(&tok.text, &args) {
                        if need_space {
                            out.push(' ');
                        }
                        rewritten = true;
                        out.push_str(&rendered);
                        i = end_idx + 1;
                        continue;
                    }
                }
            }

            // Recursively lower parenthesized groups `( ... )`
            if tok.is_punct("(") {
                if let Some(end_idx) = find_matching_delim(tokens, i, "(", ")") {
                    if need_space {
                        out.push(' ');
                    }
                    let inner_raw = format_luars_tokens(&tokens[i + 1..end_idx], Mode::Expr);
                    let inner = self.lower_tokens(&tokens[i + 1..end_idx]);
                    if inner != inner_raw {
                        rewritten = true;
                    }
                    out.push('(');
                    out.push_str(&inner);
                    out.push(')');
                    i = end_idx + 1;
                    continue;
                }
            }

            // Otherwise emit token via standard formatter.
            if need_space {
                out.push(' ');
            }
            match tok.kind {
                TokenKind::Ident => match tok.text.as_str() {
                    "and" => out.push_str("&&"),
                    "or" => out.push_str("||"),
                    "not" => out.push('!'),
                    _ => out.push_str(&tok.text),
                },
                TokenKind::Punct => {
                    if tok.text == "~=" {
                        out.push_str("!=");
                    } else {
                        out.push_str(&tok.text);
                    }
                }
                _ => out.push_str(&tok.text),
            }
            i += 1;
        }

        // If no special Lua syntax was rewritten, fall back to the exact `format_luars_tokens`
        // output so Rust spacing rules (generics, `&mut`, macros, etc.) stay identical.
        if !rewritten {
            return format_luars_tokens(tokens, Mode::Expr);
        }
        out
    }

    fn lower_builtin_call(&mut self, name: &str, args: &[&[Token]]) -> Option<String> {
        match name {
            "print" => {
                if args.is_empty() {
                    Some("println!()".to_string())
                } else {
                    let fmt_str = vec!["{}"; args.len()].join("\\t");
                    let lowered: Vec<String> = args.iter().map(|a| self.lower_tokens(a)).collect();
                    Some(format!("println!(\"{}\", {})", fmt_str, lowered.join(", ")))
                }
            }
            "tostring" if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("format!(\"{{}}\", {})", a))
            }
            "tonumber" if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::tonumber(&{})", a))
            }
            "assert" if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("assert!({})", a))
            }
            "assert" if args.len() == 2 => {
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("assert!({}, \"{{}}\", {})", a, b))
            }
            "error" if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("panic!(\"{{}}\", {})", a))
            }
            "dbg" if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("dbg!({})", a))
            }
            "eprint" => {
                if args.is_empty() {
                    Some("eprintln!()".to_string())
                } else {
                    let fmt_str = vec!["{}"; args.len()].join("\\t");
                    let lowered: Vec<String> = args.iter().map(|a| self.lower_tokens(a)).collect();
                    Some(format!("eprintln!(\"{}\", {})", fmt_str, lowered.join(", ")))
                }
            }
            _ => None,
        }
    }

    fn lower_ns_call(&mut self, ns: &str, name: &str, args: &[&[Token]]) -> Option<String> {
        match (ns, name) {
            ("io", "write") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::io_write({})", a))
            }
            ("io", "read") if args.is_empty() => {
                self.uses_lua_rt = true;
                Some("__lua::io_read()".to_string())
            }
            ("os", "time") if args.is_empty() => {
                self.uses_lua_rt = true;
                Some("__lua::os_time()".to_string())
            }
            ("math", "randomseed") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::math_randomseed({})", a))
            }
            ("math", "random") if args.is_empty() => {
                self.uses_lua_rt = true;
                Some("__lua::math_random_f64()".to_string())
            }
            ("math", "random") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::math_random_range(1, {})", a))
            }
            ("math", "random") if args.len() == 2 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("__lua::math_random_range({}, {})", a, b))
            }
            ("math", "floor") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("(({}) as f64).floor()", a))
            }
            ("math", "ceil") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("(({}) as f64).ceil()", a))
            }
            ("math", "sqrt") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("(({}) as f64).sqrt()", a))
            }
            ("math", "abs") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("({}).abs()", a))
            }
            ("math", "min") if args.len() == 2 => {
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("({}).min({})", a, b))
            }
            ("math", "max") if args.len() == 2 => {
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("({}).max({})", a, b))
            }
            ("math", "pow") if args.len() == 2 => {
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("(({}) as f64).powf(({}) as f64)", a, b))
            }
            ("string", "len") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("(({}).len() as i64)", a))
            }
            ("string", "upper") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("({}).to_uppercase()", a))
            }
            ("string", "lower") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("({}).to_lowercase()", a))
            }
            ("string", "rep") if args.len() == 2 => {
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("({}).repeat(({}) as usize)", a, b))
            }
            ("string", "reverse") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("({}).chars().rev().collect::<String>()", a))
            }
            // Rust filesystem stdlib: fs.*
            ("fs", "read") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::fs_read(&{})", a))
            }
            ("fs", "write") if args.len() == 2 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("__lua::fs_write(&{}, &{})", a, b))
            }
            ("fs", "append") if args.len() == 2 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("__lua::fs_append(&{}, &{})", a, b))
            }
            ("fs", "exists") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::fs_exists(&{})", a))
            }
            ("fs", "is_file") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::fs_is_file(&{})", a))
            }
            ("fs", "is_dir") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::fs_is_dir(&{})", a))
            }
            ("fs", "mkdir") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::fs_mkdir(&{})", a))
            }
            ("fs", "remove") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::fs_remove(&{})", a))
            }
            ("fs", "copy") if args.len() == 2 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("__lua::fs_copy(&{}, &{})", a, b))
            }
            ("fs", "list") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::fs_list(&{})", a))
            }
            // Rust concurrency: thread.*
            ("thread", "sleep") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::thread_sleep(({}) as u64)", a))
            }
            ("thread", "cpus") if args.is_empty() => {
                self.uses_lua_rt = true;
                Some("__lua::thread_cpus()".to_string())
            }
            ("thread", "spawn") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("std::thread::spawn({})", a))
            }
            // Rust environment: env.*
            ("env", "get") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::env_get(&{})", a))
            }
            ("env", "get_or") if args.len() == 2 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("__lua::env_get_or(&{}, &{})", a, b))
            }
            ("env", "set") if args.len() == 2 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("__lua::env_set(&{}, &{})", a, b))
            }
            ("env", "args") if args.is_empty() => {
                self.uses_lua_rt = true;
                Some("__lua::env_args()".to_string())
            }
            ("env", "cwd") if args.is_empty() => {
                self.uses_lua_rt = true;
                Some("__lua::env_cwd()".to_string())
            }
            ("env", "os") if args.is_empty() => Some("std::env::consts::OS".to_string()),
            ("env", "arch") if args.is_empty() => Some("std::env::consts::ARCH".to_string()),
            // Rust high-res time: time.*
            ("time", "now_ms") if args.is_empty() => {
                self.uses_lua_rt = true;
                Some("__lua::time_now_ms()".to_string())
            }
            ("time", "now_secs") if args.is_empty() => {
                self.uses_lua_rt = true;
                Some("__lua::os_time()".to_string())
            }
            ("time", "instant") if args.is_empty() => Some("std::time::Instant::now()".to_string()),
            ("time", "sleep") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::thread_sleep(({}) as u64)", a))
            }
            // Rust process: proc.*
            ("proc", "run") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::proc_run(&{})", a))
            }
            ("proc", "status") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::proc_status(&{})", a))
            }
            ("proc", "pid") if args.is_empty() => Some("(std::process::id() as i64)".to_string()),
            ("proc", "exit") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("std::process::exit(({}) as i32)", a))
            }
            // Rust networking: net.*
            ("net", "tcp_connect") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::net_tcp_connect(&{})", a))
            }
            ("net", "tcp_listen") if args.len() == 1 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                Some(format!("__lua::net_tcp_listen(&{})", a))
            }
            ("net", "http_get") if args.len() == 2 => {
                self.uses_lua_rt = true;
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("__lua::net_http_get(&{}, &{})", a, b))
            }
            // Rust memory helpers: mem.*
            ("mem", "size_of") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("(std::mem::size_of_val(&{}) as i64)", a))
            }
            ("mem", "swap") if args.len() == 2 => {
                let a = self.lower_tokens(args[0]);
                let b = self.lower_tokens(args[1]);
                Some(format!("std::mem::swap(&mut {}, &mut {})", a, b))
            }
            ("mem", "drop") if args.len() == 1 => {
                let a = self.lower_tokens(args[0]);
                Some(format!("std::mem::drop({})", a))
            }
            _ => None,
        }
    }
}

fn label_prefix(label: &Option<String>) -> String {
    match label {
        Some(l) => format!("{}: ", l),
        None => String::new(),
    }
}

fn split_top_level_comma(tokens: &[Token]) -> Vec<&[Token]> {
    let mut depth = 0i32;
    let mut angle_depth = 0i32;
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, tok) in tokens.iter().enumerate() {
        if tok.kind == TokenKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                "<" if depth == 0 => angle_depth += 1,
                ">" if depth == 0 && angle_depth > 0 => angle_depth -= 1,
                "," if depth == 0 && angle_depth == 0 => {
                    parts.push(&tokens[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    if start < tokens.len() {
        parts.push(&tokens[start..]);
    }
    parts
}

fn has_top_level_comma(tokens: &[Token]) -> bool {
    let mut depth = 0i32;
    let mut angle_depth = 0i32;
    for tok in tokens {
        if tok.kind == TokenKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                "<" if depth == 0 => angle_depth += 1,
                ">" if depth == 0 && angle_depth > 0 => angle_depth -= 1,
                "," if depth == 0 && angle_depth == 0 => return true,
                _ => {}
            }
        }
    }
    false
}

fn split_top_level_concat(tokens: &[Token]) -> Option<Vec<&[Token]>> {
    let mut depth = 0i32;
    let mut splits = Vec::new();
    for (i, tok) in tokens.iter().enumerate() {
        if tok.kind == TokenKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                ".." if depth == 0 => splits.push(i),
                _ => {}
            }
        }
    }
    if splits.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    let mut start = 0;
    for idx in splits {
        if idx > start {
            parts.push(&tokens[start..idx]);
        }
        start = idx + 1;
    }
    if start < tokens.len() {
        parts.push(&tokens[start..]);
    }
    if parts.len() >= 2 {
        Some(parts)
    } else {
        None
    }
}

fn contains_str_literal(tokens: &[Token]) -> bool {
    tokens.iter().any(|t| t.kind == TokenKind::Str)
}

fn find_matching_delim(tokens: &[Token], start: usize, open: &str, close: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, tok) in tokens.iter().enumerate().skip(start) {
        if tok.is_punct(open) {
            depth += 1;
        } else if tok.is_punct(close) {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn extract_paren_args(tokens: &[Token], open_idx: usize) -> Option<(Vec<&[Token]>, usize)> {
    let close_idx = find_matching_delim(tokens, open_idx, "(", ")")?;
    let inner = &tokens[open_idx + 1..close_idx];
    if inner.is_empty() {
        return Some((Vec::new(), close_idx));
    }
    let mut args = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (i, tok) in inner.iter().enumerate() {
        if tok.kind == TokenKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                "," if depth == 0 => {
                    args.push(&inner[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
    }
    args.push(&inner[start..]);
    Some((args, close_idx))
}

fn needs_space_between(prev: Option<&Token>, cur: &Token) -> bool {
    let Some(prev) = prev else {
        return false;
    };
    if prev.is_punct("(") || prev.is_punct("[") || prev.is_punct(".") || prev.is_punct("::") {
        return false;
    }
    if cur.is_punct(")")
        || cur.is_punct("]")
        || cur.is_punct(",")
        || cur.is_punct(";")
        || cur.is_punct(".")
        || cur.is_punct("::")
        || cur.is_punct("!")
        || cur.is_punct("?")
    {
        return false;
    }
    if cur.is_punct("(") && prev.kind == TokenKind::Ident && !matches!(prev.text.as_str(), "if" | "while" | "for" | "match" | "return" | "and" | "or" | "not") {
        return false;
    }
    true
}

const LUA_RUNTIME: &str = r#"#[allow(dead_code)]
mod __lua {
    use std::fmt;
    use std::io::{self, Write};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static RNG_STATE: AtomicU64 = AtomicU64::new(0x9e3779b97f4a7c15);

    #[derive(Debug, Clone)]
    pub enum LuaVal {
        Nil,
        Bool(bool),
        Int(i64),
        Float(f64),
        Str(String),
    }

    impl LuaVal {
        pub fn as_f64(&self) -> Option<f64> {
            match self {
                LuaVal::Int(n) => Some(*n as f64),
                LuaVal::Float(f) => Some(*f),
                _ => None,
            }
        }
    }

    impl fmt::Display for LuaVal {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                LuaVal::Nil => write!(f, "nil"),
                LuaVal::Bool(b) => write!(f, "{}", b),
                LuaVal::Int(n) => write!(f, "{}", n),
                LuaVal::Float(x) => write!(f, "{}", x),
                LuaVal::Str(s) => write!(f, "{}", s),
            }
        }
    }

    impl PartialEq for LuaVal {
        fn eq(&self, other: &Self) -> bool {
            match (self, other) {
                (LuaVal::Nil, LuaVal::Nil) => true,
                (LuaVal::Bool(a), LuaVal::Bool(b)) => a == b,
                (LuaVal::Int(a), LuaVal::Int(b)) => a == b,
                (LuaVal::Float(a), LuaVal::Float(b)) => a == b,
                (LuaVal::Int(a), LuaVal::Float(b)) => (*a as f64) == *b,
                (LuaVal::Float(a), LuaVal::Int(b)) => *a == (*b as f64),
                (LuaVal::Str(a), LuaVal::Str(b)) => a == b,
                _ => false,
            }
        }
    }

    impl PartialEq<i64> for LuaVal {
        fn eq(&self, other: &i64) -> bool {
            match self {
                LuaVal::Int(a) => a == other,
                LuaVal::Float(a) => *a == (*other as f64),
                _ => false,
            }
        }
    }

    impl PartialEq<f64> for LuaVal {
        fn eq(&self, other: &f64) -> bool {
            self.as_f64() == Some(*other)
        }
    }

    impl PartialOrd<i64> for LuaVal {
        fn partial_cmp(&self, other: &i64) -> Option<std::cmp::Ordering> {
            match self {
                LuaVal::Int(a) => a.partial_cmp(other),
                LuaVal::Float(a) => a.partial_cmp(&(*other as f64)),
                _ => None,
            }
        }
    }

    impl PartialOrd<f64> for LuaVal {
        fn partial_cmp(&self, other: &f64) -> Option<std::cmp::Ordering> {
            self.as_f64()?.partial_cmp(other)
        }
    }

    pub fn truthy(v: &LuaVal) -> bool {
        !matches!(v, LuaVal::Nil | LuaVal::Bool(false))
    }

    pub fn tonumber<T: fmt::Display>(v: &T) -> LuaVal {
        let s = v.to_string();
        let trimmed = s.trim();
        if let Ok(n) = trimmed.parse::<i64>() {
            LuaVal::Int(n)
        } else if let Ok(f) = trimmed.parse::<f64>() {
            LuaVal::Float(f)
        } else {
            LuaVal::Nil
        }
    }

    pub fn io_write<T: fmt::Display>(v: T) {
        print!("{}", v);
        let _ = io::stdout().flush();
    }

    pub fn io_read() -> String {
        let mut buf = String::new();
        let _ = io::stdin().read_line(&mut buf);
        while buf.ends_with('\n') || buf.ends_with('\r') {
            buf.pop();
        }
        buf
    }

    pub fn os_time() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    pub fn math_randomseed(seed: i64) {
        let s = if seed == 0 { 0x9e3779b97f4a7c15 } else { seed as u64 };
        RNG_STATE.store(s, Ordering::Relaxed);
    }

    fn next_u64() -> u64 {
        let mut x = RNG_STATE.load(Ordering::Relaxed);
        if x == 0 {
            x = 0x9e3779b97f4a7c15;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        RNG_STATE.store(x, Ordering::Relaxed);
        x.wrapping_mul(0x2545f4914f6cdd1d)
    }

    pub fn math_random_f64() -> f64 {
        (next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }

    pub fn math_random_range(min: i64, max: i64) -> i64 {
        if max <= min {
            return min;
        }
        let span = (max as i128 - min as i128 + 1) as u64;
        min + (next_u64() % span) as i64
    }

    pub fn fs_read<P: AsRef<str>>(path: &P) -> String {
        std::fs::read_to_string(path.as_ref()).unwrap_or_default()
    }

    pub fn fs_write<P: AsRef<str>, C: fmt::Display>(path: &P, content: &C) {
        let _ = std::fs::write(path.as_ref(), content.to_string());
    }

    pub fn fs_append<P: AsRef<str>, C: fmt::Display>(path: &P, content: &C) {
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path.as_ref())
        {
            let _ = write!(f, "{}", content);
        }
    }

    pub fn fs_exists<P: AsRef<str>>(path: &P) -> bool {
        std::path::Path::new(path.as_ref()).exists()
    }

    pub fn fs_is_file<P: AsRef<str>>(path: &P) -> bool {
        std::path::Path::new(path.as_ref()).is_file()
    }

    pub fn fs_is_dir<P: AsRef<str>>(path: &P) -> bool {
        std::path::Path::new(path.as_ref()).is_dir()
    }

    pub fn fs_mkdir<P: AsRef<str>>(path: &P) {
        let _ = std::fs::create_dir_all(path.as_ref());
    }

    pub fn fs_remove<P: AsRef<str>>(path: &P) {
        let p = std::path::Path::new(path.as_ref());
        if p.is_dir() {
            let _ = std::fs::remove_dir_all(p);
        } else {
            let _ = std::fs::remove_file(p);
        }
    }

    pub fn fs_copy<A: AsRef<str>, B: AsRef<str>>(src: &A, dst: &B) {
        let _ = std::fs::copy(src.as_ref(), dst.as_ref());
    }

    pub fn fs_list<P: AsRef<str>>(dir: &P) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir.as_ref()) {
            for entry in rd.flatten() {
                out.push(entry.file_name().to_string_lossy().to_string());
            }
        }
        out
    }

    pub fn thread_sleep(ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    pub fn thread_cpus() -> i64 {
        std::thread::available_parallelism()
            .map(|n| n.get() as i64)
            .unwrap_or(1)
    }

    pub fn env_get<K: AsRef<str>>(key: &K) -> Option<String> {
        std::env::var(key.as_ref()).ok()
    }

    pub fn env_get_or<K: AsRef<str>, D: fmt::Display>(key: &K, default: &D) -> String {
        std::env::var(key.as_ref()).unwrap_or_else(|_| default.to_string())
    }

    pub fn env_set<K: AsRef<str>, V: fmt::Display>(key: &K, val: &V) {
        std::env::set_var(key.as_ref(), val.to_string());
    }

    pub fn env_args() -> Vec<String> {
        std::env::args().collect()
    }

    pub fn env_cwd() -> String {
        std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    }

    pub fn time_now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    pub fn proc_run<C: AsRef<str>>(cmd: &C) -> String {
        let output = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", cmd.as_ref()])
                .output()
        } else {
            std::process::Command::new("sh")
                .args(["-c", cmd.as_ref()])
                .output()
        };
        output
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default()
    }

    pub fn proc_status<C: AsRef<str>>(cmd: &C) -> i32 {
        let status = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/C", cmd.as_ref()])
                .status()
        } else {
            std::process::Command::new("sh")
                .args(["-c", cmd.as_ref()])
                .status()
        };
        status.ok().and_then(|s| s.code()).unwrap_or(-1)
    }

    pub fn net_tcp_connect<A: AsRef<str>>(addr: &A) -> std::net::TcpStream {
        std::net::TcpStream::connect(addr.as_ref()).expect("net.tcp_connect gagal")
    }

    pub fn net_tcp_listen<A: AsRef<str>>(addr: &A) -> std::net::TcpListener {
        std::net::TcpListener::bind(addr.as_ref()).expect("net.tcp_listen gagal")
    }

    pub fn net_http_get<H: AsRef<str>, P: AsRef<str>>(host: &H, path: &P) -> String {
        use std::io::Read;
        let addr = if host.as_ref().contains(':') {
            host.as_ref().to_string()
        } else {
            format!("{}:80", host.as_ref())
        };
        let Ok(mut stream) = std::net::TcpStream::connect(&addr) else {
            return String::new();
        };
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            path.as_ref(),
            host.as_ref()
        );
        let _ = stream.write_all(req.as_bytes());
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        resp
    }
}
"#;

/// Convert Lua-style comments to Rust comments.
pub fn convert_comment(text: &str) -> String {
    if let Some(rest) = text.strip_prefix("--") {
        // Long comment: --[=*[ body ]=*]
        if let Some(after_bracket) = rest.strip_prefix('[') {
            let level = after_bracket.chars().take_while(|c| *c == '=').count();
            let after_eq = &after_bracket[level..];
            if let Some(body) = after_eq.strip_prefix('[') {
                let close = format!("]{}]", "=".repeat(level));
                if let Some(body) = body.strip_suffix(close.as_str()) {
                    return format!("/*{}*/", body);
                }
            }
        }
        return format!("//{}", rest);
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_comments() {
        assert_eq!(convert_comment("-- halo"), "// halo");
        assert_eq!(convert_comment("--[[ halo ]]"), "/* halo */");
        assert_eq!(convert_comment("--[=[ x ]=]"), "/* x */");
        assert_eq!(convert_comment("// halo"), "// halo");
    }
}
