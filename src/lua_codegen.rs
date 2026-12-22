use std::collections::HashSet;

use crate::ast::*;
use crate::lexer::{Token, TokenKind};

/// Returns true if the AST contains constructs that only exist in Rust.
pub fn has_rust_only_syntax(program: &Program) -> bool {
    program.stmts.iter().any(stmt_has_rust_only)
}

/// Returns true if the program is pure Lua that should be transpiled with the
/// dynamic `LuaVal` runtime instead of static Rust codegen.
pub fn needs_dynamic_lua(program: &Program) -> bool {
    if has_rust_only_syntax(program) {
        return false;
    }
    program.stmts.iter().any(stmt_needs_dynamic)
}

/// Returns true if a failed static Rust codegen attempt can safely fall back to
/// the dynamic Lua transpiler.
pub fn can_fallback_dynamic(program: &Program) -> bool {
    !has_rust_only_syntax(program)
}

fn stmt_has_rust_only(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Attribute(_)
        | Stmt::Use { .. }
        | Stmt::RawDecl { .. }
        | Stmt::Struct { .. }
        | Stmt::Enum { .. }
        | Stmt::Union { .. }
        | Stmt::Impl { .. }
        | Stmt::Trait { .. }
        | Stmt::ForeignMod { .. }
        | Stmt::MacroRules { .. }
        | Stmt::Mod { .. }
        | Stmt::Match { .. } => true,
        Stmt::Function {
            vis,
            defaultness,
            constness,
            asyncness,
            unsafety,
            abi,
            params,
            suffix,
            body,
            ..
        } => {
            !vis.is_empty()
                || *defaultness
                || *constness
                || *asyncness
                || *unsafety
                || abi.is_some()
                || !suffix.is_empty()
                || params.iter().any(|t| t.is_punct(":"))
                || body
                    .as_ref()
                    .is_some_and(|b| b.iter().any(stmt_has_rust_only))
        }
        Stmt::Local {
            left,
            init,
            else_body,
        } => {
            else_body.is_some()
                || left.iter().any(|t| t.is_punct(":"))
                || init.as_ref().is_some_and(|e| tokens_have_rust_only(&e.tokens))
        }
        Stmt::Assign { target, value, .. } => {
            tokens_have_rust_only(target) || tokens_have_rust_only(&value.tokens)
        }
        Stmt::Expr(e) => tokens_have_rust_only(&e.tokens),
        Stmt::Return(e) | Stmt::Break(e) | Stmt::Continue(e) => {
            e.as_ref().is_some_and(|x| tokens_have_rust_only(&x.tokens))
        }
        Stmt::If {
            cond,
            then_body,
            elifs,
            else_body,
        } => {
            cond.tokens.first().is_some_and(|t| t.is_ident("local"))
                || tokens_have_rust_only(&cond.tokens)
                || then_body.iter().any(stmt_has_rust_only)
                || elifs.iter().any(|(c, b)| {
                    c.tokens.first().is_some_and(|t| t.is_ident("local"))
                        || tokens_have_rust_only(&c.tokens)
                        || b.iter().any(stmt_has_rust_only)
                })
                || else_body
                    .as_ref()
                    .is_some_and(|b| b.iter().any(stmt_has_rust_only))
        }
        Stmt::While { cond, body, .. } => {
            cond.tokens.first().is_some_and(|t| t.is_ident("local"))
                || tokens_have_rust_only(&cond.tokens)
                || body.iter().any(stmt_has_rust_only)
        }
        Stmt::ForRange {
            start,
            end,
            step,
            body,
            ..
        } => {
            tokens_have_rust_only(&start.tokens)
                || tokens_have_rust_only(&end.tokens)
                || step.as_ref().is_some_and(|s| tokens_have_rust_only(&s.tokens))
                || body.iter().any(stmt_has_rust_only)
        }
        Stmt::ForIn { iter, body, .. } => {
            tokens_have_rust_only(&iter.tokens) || body.iter().any(stmt_has_rust_only)
        }
        Stmt::Loop { body, .. } => body.iter().any(stmt_has_rust_only),
        Stmt::Repeat { body, until } => {
            tokens_have_rust_only(&until.tokens) || body.iter().any(stmt_has_rust_only)
        }
        Stmt::Block {
            unsafety,
            asyncness,
            constness,
            body,
            ..
        } => *unsafety || *asyncness || *constness || body.iter().any(stmt_has_rust_only),
        Stmt::Shebang(_) | Stmt::Comment(_) => false,
    }
}

fn tokens_have_rust_only(tokens: &[Token]) -> bool {
    for (i, tok) in tokens.iter().enumerate() {
        if tok.is_punct("::") {
            return true;
        }
        // Macro call such as println!(...), vec![...], format!(...)
        if tok.is_punct("!")
            && i > 0
            && tokens[i - 1].kind == TokenKind::Ident
            && tokens
                .get(i + 1)
                .is_some_and(|n| n.is_punct("(") || n.is_punct("[") || n.is_punct("{"))
        {
            return true;
        }
        if tok.is_punct("&") && tokens.get(i + 1).is_some_and(|n| n.is_ident("mut")) {
            return true;
        }
    }
    false
}

fn stmt_needs_dynamic(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Function {
            header,
            params,
            suffix,
            body,
            ..
        } => {
            let untyped = suffix.is_empty() && !params.iter().any(|t| t.is_punct(":"));
            let has_main = header.len() == 1 && header[0].is_ident("main");
            let has_method = header.iter().any(|t| t.is_punct(".") || t.is_punct(":"));
            (untyped && !has_main)
                || has_method
                || body
                    .as_ref()
                    .is_some_and(|b| b.iter().any(stmt_needs_dynamic))
        }
        Stmt::Local { init, .. } => {
            init.is_none() || init.as_ref().is_some_and(|e| tokens_need_dynamic(&e.tokens))
        }
        Stmt::Assign { target, value, .. } => {
            target.iter().any(|t| t.is_punct("["))
                || target.iter().any(|t| t.is_punct("."))
                || tokens_need_dynamic(&value.tokens)
        }
        Stmt::Expr(e) => tokens_need_dynamic(&e.tokens),
        Stmt::Return(e) | Stmt::Break(e) | Stmt::Continue(e) => {
            e.as_ref().is_some_and(|x| tokens_need_dynamic(&x.tokens))
        }
        Stmt::If {
            cond,
            then_body,
            elifs,
            else_body,
        } => {
            tokens_need_dynamic(&cond.tokens)
                || then_body.iter().any(stmt_needs_dynamic)
                || elifs
                    .iter()
                    .any(|(c, b)| tokens_need_dynamic(&c.tokens) || b.iter().any(stmt_needs_dynamic))
                || else_body
                    .as_ref()
                    .is_some_and(|b| b.iter().any(stmt_needs_dynamic))
        }
        Stmt::While { cond, body, .. } => {
            tokens_need_dynamic(&cond.tokens) || body.iter().any(stmt_needs_dynamic)
        }
        Stmt::ForRange {
            start,
            end,
            step,
            body,
            ..
        } => {
            tokens_need_dynamic(&start.tokens)
                || tokens_need_dynamic(&end.tokens)
                || step.as_ref().is_some_and(|s| tokens_need_dynamic(&s.tokens))
                || body.iter().any(stmt_needs_dynamic)
        }
        Stmt::ForIn { iter, body, .. } => {
            tokens_need_dynamic(&iter.tokens) || body.iter().any(stmt_needs_dynamic)
        }
        Stmt::Loop { body, .. } | Stmt::Block { body, .. } => {
            body.iter().any(stmt_needs_dynamic)
        }
        Stmt::Repeat { body, until } => {
            tokens_need_dynamic(&until.tokens) || body.iter().any(stmt_needs_dynamic)
        }
        _ => false,
    }
}

fn tokens_need_dynamic(tokens: &[Token]) -> bool {
    for (i, tok) in tokens.iter().enumerate() {
        if tok.is_punct("{") {
            return true;
        }
        if tok.is_ident("function") {
            return true;
        }
        if matches!(
            tok.text.as_str(),
            "pairs" | "ipairs" | "pcall" | "rawget" | "rawset"
        ) && tok.kind == TokenKind::Ident
        {
            return true;
        }
        if tok.is_ident("type") && tokens.get(i + 1).is_some_and(|n| n.is_punct("(")) {
            return true;
        }
        if tok.is_ident("table") && tokens.get(i + 1).is_some_and(|n| n.is_punct(".")) {
            return true;
        }
        if tok.is_ident("string")
            && tokens.get(i + 1).is_some_and(|n| n.is_punct("."))
            && tokens.get(i + 2).is_some_and(|n| {
                matches!(
                    n.text.as_str(),
                    "format" | "sub" | "find" | "gsub" | "byte" | "char"
                )
            })
        {
            return true;
        }
        // Method call syntax `obj:method(`
        if tok.is_punct(":")
            && i > 0
            && tokens[i - 1].kind == TokenKind::Ident
            && tokens.get(i + 1).is_some_and(|n| n.kind == TokenKind::Ident)
            && tokens.get(i + 2).is_some_and(|n| n.is_punct("("))
        {
            return true;
        }
    }
    false
}

/// Generate standalone Rust source using the dynamic `LuaVal` runtime.
pub fn generate(program: &Program) -> String {
    let mut top_fns = HashSet::new();
    let mut plain_fns = Vec::new();
    let mut main_stmts = Vec::new();

    for stmt in &program.stmts {
        match stmt {
            Stmt::Function { header, .. }
                if header.len() == 1 && header[0].kind == TokenKind::Ident =>
            {
                top_fns.insert(header[0].text.clone());
                plain_fns.push(stmt);
            }
            Stmt::Shebang(_) => {}
            other => main_stmts.push(other),
        }
    }

    let mut cg = DynCodegen {
        out: String::new(),
        indent: 0,
        top_fns,
        scopes: vec![HashSet::new()],
        tmp_counter: 0,
    };

    cg.line("use __lua::LuaVal;");
    cg.line("");

    for f in plain_fns {
        cg.emit_top_fn(f);
        cg.line("");
    }

    cg.line("#[allow(dead_code, unused_mut, unused_variables, unused_parens, non_snake_case)]");
    cg.line("fn main() {");
    cg.indent += 1;
    cg.push_scope();
    for s in main_stmts {
        cg.emit_stmt(s);
    }
    cg.pop_scope();
    cg.indent -= 1;
    cg.line("}");
    cg.line("");
    cg.out.push_str(LUA_DYN_RUNTIME);
    if !cg.out.ends_with('\n') {
        cg.out.push('\n');
    }
    cg.out
}

struct DynCodegen {
    out: String,
    indent: usize,
    top_fns: HashSet<String>,
    scopes: Vec<HashSet<String>>,
    tmp_counter: usize,
}

impl DynCodegen {
    fn next_tmp(&mut self) -> String {
        self.tmp_counter += 1;
        format!("__tmp_{}", self.tmp_counter)
    }

    fn line(&mut self, text: &str) {
        if !text.is_empty() {
            for _ in 0..self.indent {
                self.out.push_str("    ");
            }
            self.out.push_str(text);
        }
        self.out.push('\n');
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashSet::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn declare(&mut self, name: &str) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string());
        }
    }

    fn is_declared(&self, name: &str) -> bool {
        self.scopes.iter().rev().any(|s| s.contains(name))
    }

    fn emit_top_fn(&mut self, stmt: &Stmt) {
        let Stmt::Function {
            header,
            params,
            body,
            ..
        } = stmt
        else {
            return;
        };
        let name = &header[0].text;
        let param_names = parse_param_names(params);
        let sig_params: Vec<String> = param_names
            .iter()
            .map(|p| format!("mut {}: LuaVal", p))
            .collect();
        self.line("#[allow(dead_code, unused_mut, unused_variables, unused_parens, non_snake_case)]");
        self.line(&format!("fn {}({}) -> LuaVal {{", name, sig_params.join(", ")));
        self.indent += 1;
        self.push_scope();
        for p in &param_names {
            self.declare(p);
        }
        if let Some(stmts) = body {
            for s in stmts {
                self.emit_stmt(s);
            }
            if !matches!(stmts.last(), Some(Stmt::Return(_))) {
                self.line("LuaVal::Nil");
            }
        } else {
            self.line("LuaVal::Nil");
        }
        self.pop_scope();
        self.indent -= 1;
        self.line("}");
    }

    fn emit_stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Comment(text) => {
                let c = crate::codegen::convert_comment(text);
                for part in c.lines() {
                    self.line(part);
                }
            }
            Stmt::Function {
                header,
                params,
                body,
                ..
            } => {
                // Local or table-method function `function foo(...)` or `function Obj:m(...)`
                let mut param_names = parse_param_names(params);
                let is_method = header.iter().any(|t| t.is_punct(":"));
                if is_method {
                    param_names.insert(0, "self_val".to_string());
                }
                let args_tmp = self.next_tmp();
                let mut closure_lines = Vec::new();
                for (idx, p) in param_names.iter().enumerate() {
                    let pname = if is_method && p == "self" {
                        "self_val"
                    } else {
                        p.as_str()
                    };
                    closure_lines.push(format!(
                        "let mut {}: LuaVal = {}.get({}).cloned().unwrap_or(LuaVal::Nil);",
                        pname, args_tmp, idx
                    ));
                }
                let body_code = self.render_closure_body(&param_names, body.as_deref().unwrap_or(&[]));
                let fn_expr = format!(
                    "LuaVal::func(move |{}| {{ {} {} }})",
                    args_tmp,
                    closure_lines.join(" "),
                    body_code
                );
                if header.len() == 1 && header[0].kind == TokenKind::Ident {
                    let name = &header[0].text;
                    self.declare(name);
                    self.line(&format!("let mut {}: LuaVal = {};", name, fn_expr));
                } else {
                    // `Obj.m` or `Obj:m`
                    let base = &header[0].text;
                    let key = header.last().map(|t| t.text.as_str()).unwrap_or("method");
                    self.line(&format!(
                        "__lua::set(&{}, LuaVal::from(\"{}\"), {});",
                        base, key, fn_expr
                    ));
                }
            }
            Stmt::Local { left, init, .. } => {
                let targets = split_top_level_comma(left);
                let values = init
                    .as_ref()
                    .map(|e| split_top_level_comma(&e.tokens))
                    .unwrap_or_default();
                let rendered_vals: Vec<String> = values
                    .iter()
                    .map(|v| self.eval_expr(v))
                    .collect();
                for (i, t) in targets.iter().enumerate() {
                    let name = t
                        .first()
                        .map(|tok| tok.text.as_str())
                        .unwrap_or("_");
                    let val = rendered_vals
                        .get(i)
                        .cloned()
                        .unwrap_or_else(|| "LuaVal::Nil".to_string());
                    if name == "_" {
                        self.line(&format!("let _ = {};", val));
                    } else {
                        self.declare(name);
                        self.line(&format!("let mut {}: LuaVal = {};", name, val));
                    }
                }
            }
            Stmt::Assign { target, op, value } => {
                let targets = split_top_level_comma(target);
                let values = split_top_level_comma(&value.tokens);
                if targets.len() > 1 {
                    let mut tmps = Vec::new();
                    for i in 0..targets.len() {
                        let tmp = self.next_tmp();
                        let val = values
                            .get(i)
                            .map(|v| self.eval_expr(v))
                            .unwrap_or_else(|| "LuaVal::Nil".to_string());
                        self.line(&format!("let {} = {};", tmp, val));
                        tmps.push(tmp);
                    }
                    for (t, tmp) in targets.iter().zip(tmps.into_iter()) {
                        self.emit_single_assign(t, "=", &tmp);
                    }
                } else {
                    let val = self.eval_expr(&value.tokens);
                    self.emit_single_assign(target, op, &val);
                }
            }
            Stmt::Expr(e) => {
                let expr = self.eval_expr(&e.tokens);
                self.line(&format!("let _ = {};", expr));
            }
            Stmt::Return(val) => match val {
                Some(e) => {
                    let expr = self.eval_expr(&e.tokens);
                    self.line(&format!("return {};", expr));
                }
                None => self.line("return LuaVal::Nil;"),
            },
            Stmt::Break(_) => self.line("break;"),
            Stmt::Continue(_) => self.line("continue;"),
            Stmt::If {
                cond,
                then_body,
                elifs,
                else_body,
            } => {
                let c = self.eval_expr(&cond.tokens);
                self.line(&format!("if __lua::truthy(&({})) {{", c));
                self.indent += 1;
                self.push_scope();
                for s in then_body {
                    self.emit_stmt(s);
                }
                self.pop_scope();
                self.indent -= 1;
                for (ec, eb) in elifs {
                    let ec_str = self.eval_expr(&ec.tokens);
                    self.line(&format!("}} else if __lua::truthy(&({})) {{", ec_str));
                    self.indent += 1;
                    self.push_scope();
                    for s in eb {
                        self.emit_stmt(s);
                    }
                    self.pop_scope();
                    self.indent -= 1;
                }
                if let Some(eb) = else_body {
                    self.line("} else {");
                    self.indent += 1;
                    self.push_scope();
                    for s in eb {
                        self.emit_stmt(s);
                    }
                    self.pop_scope();
                    self.indent -= 1;
                }
                self.line("}");
            }
            Stmt::While { cond, body, .. } => {
                let c = self.eval_expr(&cond.tokens);
                self.line(&format!("while __lua::truthy(&({})) {{", c));
                self.indent += 1;
                self.push_scope();
                for s in body {
                    self.emit_stmt(s);
                }
                self.pop_scope();
                self.indent -= 1;
                self.line("}");
            }
            Stmt::Repeat { body, until } => {
                self.line("loop {");
                self.indent += 1;
                self.push_scope();
                for s in body {
                    self.emit_stmt(s);
                }
                let u = self.eval_expr(&until.tokens);
                self.line(&format!("if __lua::truthy(&({})) {{ break; }}", u));
                self.pop_scope();
                self.indent -= 1;
                self.line("}");
            }
            Stmt::ForRange {
                var,
                start,
                end,
                step,
                body,
                ..
            } => {
                let v = var.first().map(|t| t.text.as_str()).unwrap_or("_i");
                let s = self.eval_expr(&start.tokens);
                let e = self.eval_expr(&end.tokens);
                let st = step
                    .as_ref()
                    .map(|x| self.eval_expr(&x.tokens))
                    .unwrap_or_else(|| "LuaVal::Int(1)".to_string());
                let cur = self.next_tmp();
                let end_t = self.next_tmp();
                let step_t = self.next_tmp();
                self.line("{");
                self.indent += 1;
                self.line(&format!("let mut {} = __lua::to_f64(&({}));", cur, s));
                self.line(&format!("let {} = __lua::to_f64(&({}));", end_t, e));
                self.line(&format!("let {} = __lua::to_f64(&({}));", step_t, st));
                self.line(&format!(
                    "while ({} > 0.0 && {} <= {}) || ({} < 0.0 && {} >= {}) {{",
                    step_t, cur, end_t, step_t, cur, end_t
                ));
                self.indent += 1;
                self.push_scope();
                self.declare(v);
                self.line(&format!("let mut {}: LuaVal = __lua::num_val({});", v, cur));
                for b in body {
                    self.emit_stmt(b);
                }
                self.pop_scope();
                self.line(&format!("{} += {};", cur, step_t));
                self.indent -= 1;
                self.line("}");
                self.indent -= 1;
                self.line("}");
            }
            Stmt::ForIn {
                var, iter, body, ..
            } => {
                let vars: Vec<&str> = split_top_level_comma(var)
                    .into_iter()
                    .filter_map(|p| p.first().map(|t| t.text.as_str()))
                    .collect();
                let iter_expr = self.eval_expr_for_in(&iter.tokens);
                if vars.len() >= 2 {
                    self.line(&format!(
                        "for (mut {}, mut {}) in {} {{",
                        vars[0], vars[1], iter_expr
                    ));
                    self.indent += 1;
                    self.push_scope();
                    self.declare(vars[0]);
                    self.declare(vars[1]);
                    for s in body {
                        self.emit_stmt(s);
                    }
                    self.pop_scope();
                    self.indent -= 1;
                    self.line("}");
                } else {
                    let v = vars.first().copied().unwrap_or("_");
                    self.line(&format!("for mut {} in {} {{", v, iter_expr));
                    self.indent += 1;
                    self.push_scope();
                    self.declare(v);
                    for s in body {
                        self.emit_stmt(s);
                    }
                    self.pop_scope();
                    self.indent -= 1;
                    self.line("}");
                }
            }
            Stmt::Loop { body, .. } => {
                self.line("loop {");
                self.indent += 1;
                self.push_scope();
                for s in body {
                    self.emit_stmt(s);
                }
                self.pop_scope();
                self.indent -= 1;
                self.line("}");
            }
            Stmt::Block { body, .. } => {
                self.line("{");
                self.indent += 1;
                self.push_scope();
                for s in body {
                    self.emit_stmt(s);
                }
                self.pop_scope();
                self.indent -= 1;
                self.line("}");
            }
            _ => {}
        }
    }

    fn emit_single_assign(&mut self, target: &[Token], op: &str, val_expr: &str) {
        if target.len() == 1 && target[0].kind == TokenKind::Ident {
            let name = &target[0].text;
            let rhs = match op {
                "+=" => format!("__lua::add(&{}, &({}))", name, val_expr),
                "-=" => format!("__lua::sub(&{}, &({}))", name, val_expr),
                "*=" => format!("__lua::mul(&{}, &({}))", name, val_expr),
                "/=" => format!("__lua::div(&{}, &({}))", name, val_expr),
                "%=" => format!("__lua::rem(&{}, &({}))", name, val_expr),
                _ => val_expr.to_string(),
            };
            if self.is_declared(name) {
                self.line(&format!("{} = {};", name, rhs));
            } else {
                self.declare(name);
                self.line(&format!("let mut {}: LuaVal = {};", name, rhs));
            }
            return;
        }
        // Table field / index assignment: `t.a.b = v` or `t[k] = v`
        if let Some((base_toks, key_expr)) = split_table_lvalue(target) {
            let base = self.eval_expr(base_toks);
            let key = match key_expr {
                LValKey::Field(name) => format!("LuaVal::from(\"{}\")", name),
                LValKey::Index(toks) => self.eval_expr(toks),
            };
            self.line(&format!("__lua::set(&{}, {}, {});", base, key, val_expr));
        }
    }

    fn render_closure_body(&mut self, params: &[String], body: &[Stmt]) -> String {
        let saved_out = std::mem::take(&mut self.out);
        let saved_indent = self.indent;
        self.indent = 0;
        self.push_scope();
        for p in params {
            self.declare(p);
        }
        for s in body {
            self.emit_stmt(s);
        }
        if !matches!(body.last(), Some(Stmt::Return(_))) {
            self.line("LuaVal::Nil");
        }
        self.pop_scope();
        let generated = std::mem::replace(&mut self.out, saved_out);
        self.indent = saved_indent;
        generated.replace('\n', " ")
    }

    fn eval_expr(&mut self, tokens: &[Token]) -> String {
        let mut p = ExprParser {
            cg: self,
            tokens,
            pos: 0,
        };
        p.parse_or()
    }

    fn eval_expr_for_in(&mut self, tokens: &[Token]) -> String {
        // Recognize `pairs(t)` and `ipairs(t)` directly.
        if tokens.len() >= 3
            && (tokens[0].is_ident("pairs") || tokens[0].is_ident("ipairs"))
            && tokens[1].is_punct("(")
        {
            if let Some(close) = find_matching(tokens, 1, "(", ")") {
                let inner = self.eval_expr(&tokens[2..close]);
                let fn_name = &tokens[0].text;
                return format!("__lua::{}(&({}))", fn_name, inner);
            }
        }
        let expr = self.eval_expr(tokens);
        format!("__lua::iter_vals(&({}))", expr)
    }
}

enum LValKey<'a> {
    Field(&'a str),
    Index(&'a [Token]),
}

fn split_table_lvalue<'a>(tokens: &'a [Token]) -> Option<(&'a [Token], LValKey<'a>)> {
    let mut depth = 0i32;
    let mut last_dot = None;
    let mut last_bracket = None;
    for (i, tok) in tokens.iter().enumerate() {
        if tok.kind == TokenKind::Punct {
            match tok.text.as_str() {
                "(" | "{" => depth += 1,
                ")" | "}" => depth -= 1,
                "[" => {
                    if depth == 0 {
                        last_bracket = Some(i);
                    }
                    depth += 1;
                }
                "]" => depth -= 1,
                "." if depth == 0 => last_dot = Some(i),
                _ => {}
            }
        }
    }
    match (last_dot, last_bracket) {
        (Some(d), Some(b)) if d > b => {
            let name = tokens.get(d + 1)?.text.as_str();
            Some((&tokens[..d], LValKey::Field(name)))
        }
        (_, Some(b)) => {
            let close = find_matching(tokens, b, "[", "]")?;
            Some((&tokens[..b], LValKey::Index(&tokens[b + 1..close])))
        }
        (Some(d), None) => {
            let name = tokens.get(d + 1)?.text.as_str();
            Some((&tokens[..d], LValKey::Field(name)))
        }
        (None, None) => None,
    }
}

fn parse_param_names(tokens: &[Token]) -> Vec<String> {
    let mut out = Vec::new();
    for part in split_top_level_comma(tokens) {
        if let Some(first) = part.first() {
            if first.kind == TokenKind::Ident {
                out.push(first.text.clone());
            }
        }
    }
    out
}

fn split_top_level_comma(tokens: &[Token]) -> Vec<&[Token]> {
    let mut depth = 0i32;
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, tok) in tokens.iter().enumerate() {
        if tok.kind == TokenKind::Punct {
            match tok.text.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                "," if depth == 0 => {
                    if i > start {
                        parts.push(&tokens[start..i]);
                    }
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

fn find_matching(tokens: &[Token], start: usize, open: &str, close: &str) -> Option<usize> {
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

struct ExprParser<'a, 'b> {
    cg: &'a mut DynCodegen,
    tokens: &'b [Token],
    pos: usize,
}

impl<'a, 'b> ExprParser<'a, 'b> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn bump(&mut self) -> Option<&Token> {
        let t = self.tokens.get(self.pos);
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn skip_newlines(&mut self) {
        while self
            .peek()
            .is_some_and(|t| matches!(t.kind, TokenKind::Newline | TokenKind::Comment))
        {
            self.pos += 1;
        }
    }

    fn parse_or(&mut self) -> String {
        let mut lhs = self.parse_and();
        loop {
            self.skip_newlines();
            if self.peek().is_some_and(|t| t.is_ident("or") || t.is_punct("||")) {
                self.bump();
                let rhs = self.parse_and();
                let tmp = self.cg.next_tmp();
                lhs = format!(
                    "{{ let {} = {}; if __lua::truthy(&{}) {{ {} }} else {{ {} }} }}",
                    tmp, lhs, tmp, tmp, rhs
                );
            } else {
                break;
            }
        }
        lhs
    }

    fn parse_and(&mut self) -> String {
        let mut lhs = self.parse_cmp();
        loop {
            self.skip_newlines();
            if self.peek().is_some_and(|t| t.is_ident("and") || t.is_punct("&&")) {
                self.bump();
                let rhs = self.parse_cmp();
                let tmp = self.cg.next_tmp();
                lhs = format!(
                    "{{ let {} = {}; if __lua::truthy(&{}) {{ {} }} else {{ {} }} }}",
                    tmp, lhs, tmp, rhs, tmp
                );
            } else {
                break;
            }
        }
        lhs
    }

    fn parse_cmp(&mut self) -> String {
        let mut lhs = self.parse_concat();
        loop {
            self.skip_newlines();
            let op = match self.peek().map(|t| (t.kind, t.text.as_str())) {
                Some((TokenKind::Punct, "==")) => "eq",
                Some((TokenKind::Punct, "~=" | "!=")) => "ne",
                Some((TokenKind::Punct, "<")) => "lt",
                Some((TokenKind::Punct, "<=")) => "le",
                Some((TokenKind::Punct, ">")) => "gt",
                Some((TokenKind::Punct, ">=")) => "ge",
                _ => break,
            };
            self.bump();
            let rhs = self.parse_concat();
            lhs = format!("__lua::{}(&({}), &({}))", op, lhs, rhs);
        }
        lhs
    }

    fn parse_concat(&mut self) -> String {
        let lhs = self.parse_add();
        self.skip_newlines();
        if self.peek().is_some_and(|t| t.is_punct("..")) {
            self.bump();
            let rhs = self.parse_concat();
            format!("__lua::concat(&({}), &({}))", lhs, rhs)
        } else {
            lhs
        }
    }

    fn parse_add(&mut self) -> String {
        let mut lhs = self.parse_mul();
        loop {
            self.skip_newlines();
            let op = match self.peek().map(|t| (t.kind, t.text.as_str())) {
                Some((TokenKind::Punct, "+")) => "add",
                Some((TokenKind::Punct, "-")) => "sub",
                _ => break,
            };
            self.bump();
            let rhs = self.parse_mul();
            lhs = format!("__lua::{}(&({}), &({}))", op, lhs, rhs);
        }
        lhs
    }

    fn parse_mul(&mut self) -> String {
        let mut lhs = self.parse_unary();
        loop {
            self.skip_newlines();
            let op = match self.peek().map(|t| (t.kind, t.text.as_str())) {
                Some((TokenKind::Punct, "*")) => "mul",
                Some((TokenKind::Punct, "/")) => "div",
                Some((TokenKind::Punct, "%")) => "rem",
                _ => break,
            };
            self.bump();
            let rhs = self.parse_unary();
            lhs = format!("__lua::{}(&({}), &({}))", op, lhs, rhs);
        }
        lhs
    }

    fn parse_unary(&mut self) -> String {
        self.skip_newlines();
        if self.peek().is_some_and(|t| t.is_ident("not") || t.is_punct("!")) {
            self.bump();
            let x = self.parse_unary();
            return format!("LuaVal::Bool(!__lua::truthy(&({})))", x);
        }
        if self.peek().is_some_and(|t| t.is_punct("-")) {
            self.bump();
            let x = self.parse_unary();
            return format!("__lua::neg(&({}))", x);
        }
        if self.peek().is_some_and(|t| t.is_punct("#")) {
            self.bump();
            let x = self.parse_unary();
            return format!("__lua::len(&({}))", x);
        }
        self.parse_pow()
    }

    fn parse_pow(&mut self) -> String {
        let base = self.parse_postfix();
        self.skip_newlines();
        if self.peek().is_some_and(|t| t.is_punct("^")) {
            self.bump();
            let exp = self.parse_unary();
            format!("__lua::pow(&({}), &({}))", base, exp)
        } else {
            base
        }
    }

    fn parse_postfix(&mut self) -> String {
        self.skip_newlines();
        // Recognize namespace builtins: `math.random(...)`, `table.insert(...)`, etc.
        if let (Some(t0), Some(t1), Some(t2)) = (
            self.tokens.get(self.pos),
            self.tokens.get(self.pos + 1),
            self.tokens.get(self.pos + 2),
        ) {
            if t0.kind == TokenKind::Ident && t1.is_punct(".") && t2.kind == TokenKind::Ident {
                let ns = t0.text.clone();
                let name = t2.text.clone();
                if ns == "math" && name == "pi" {
                    self.pos += 3;
                    return "LuaVal::Float(std::f64::consts::PI)".to_string();
                }
                if self.tokens.get(self.pos + 3).is_some_and(|t| t.is_punct("(")) {
                    let is_ns_builtin = matches!(
                        ns.as_str(),
                        "math" | "string" | "table" | "io" | "os" | "fs" | "thread" | "env" | "time" | "proc" | "net"
                    );
                    if is_ns_builtin {
                        self.pos += 3;
                        let args = self.parse_call_args();
                        return lower_dyn_ns_call(&ns, &name, &args);
                    }
                }
            }
        }

        // Recognize single-ident builtins or top-level functions.
        let mut expr = if let Some(tok) = self.peek().cloned() {
            if tok.kind == TokenKind::Ident
                && self.tokens.get(self.pos + 1).is_some_and(|t| t.is_punct("("))
            {
                let name = tok.text.clone();
                if self.cg.top_fns.contains(&name) {
                    self.pos += 1;
                    let args = self.parse_call_args();
                    format!("{}({})", name, args.join(", "))
                } else if is_dyn_builtin(&name) {
                    self.pos += 1;
                    let args = self.parse_call_args();
                    lower_dyn_builtin(&name, &args)
                } else {
                    self.parse_primary()
                }
            } else {
                self.parse_primary()
            }
        } else {
            "LuaVal::Nil".to_string()
        };

        loop {
            self.skip_newlines();
            if self.peek().is_some_and(|t| t.is_punct(".")) {
                self.bump();
                if let Some(field) = self.bump().cloned() {
                    expr = format!("__lua::get(&({}), &LuaVal::from(\"{}\"))", expr, field.text);
                }
            } else if self.peek().is_some_and(|t| t.is_punct("[")) {
                self.bump();
                let idx = self.parse_or();
                if self.peek().is_some_and(|t| t.is_punct("]")) {
                    self.bump();
                }
                expr = format!("__lua::get(&({}), &({}))", expr, idx);
            } else if self.peek().is_some_and(|t| t.is_punct(":")) {
                self.bump();
                if let Some(method) = self.bump().cloned() {
                    let mut args = Vec::new();
                    if self.peek().is_some_and(|t| t.is_punct("(")) {
                        args = self.parse_call_args();
                    }
                    let obj_tmp = self.cg.next_tmp();
                    let mut call_args = vec![obj_tmp.clone()];
                    call_args.extend(args);
                    expr = format!(
                        "{{ let {} = {}; let __m = __lua::get(&{}, &LuaVal::from(\"{}\")); __lua::call(&__m, vec![{}]) }}",
                        obj_tmp,
                        expr,
                        obj_tmp,
                        method.text,
                        call_args.join(", ")
                    );
                }
            } else if self.peek().is_some_and(|t| t.is_punct("(")) {
                let args = self.parse_call_args();
                expr = format!("__lua::call(&({}), vec![{}])", expr, args.join(", "));
            } else {
                break;
            }
        }
        expr
    }

    fn parse_call_args(&mut self) -> Vec<String> {
        if !self.peek().is_some_and(|t| t.is_punct("(")) {
            return Vec::new();
        }
        self.bump(); // (
        let mut args = Vec::new();
        loop {
            self.skip_newlines();
            if self.peek().is_none() || self.peek().is_some_and(|t| t.is_punct(")")) {
                self.bump();
                break;
            }
            args.push(self.parse_or());
            self.skip_newlines();
            if self.peek().is_some_and(|t| t.is_punct(",")) {
                self.bump();
            } else {
                if self.peek().is_some_and(|t| t.is_punct(")")) {
                    self.bump();
                }
                break;
            }
        }
        args
    }

    fn parse_primary(&mut self) -> String {
        self.skip_newlines();
        let Some(tok) = self.bump().cloned() else {
            return "LuaVal::Nil".to_string();
        };
        match tok.kind {
            TokenKind::Number => {
                if tok.text.contains('.') || tok.text.contains('e') || tok.text.contains('E') {
                    format!("LuaVal::Float({}f64)", tok.text)
                } else {
                    format!("LuaVal::Int({}i64)", tok.text)
                }
            }
            TokenKind::Str => format!("LuaVal::from({})", tok.text),
            TokenKind::Char => format!("LuaVal::from({}.to_string())", tok.text),
            TokenKind::Ident => match tok.text.as_str() {
                "nil" => "LuaVal::Nil".to_string(),
                "true" => "LuaVal::Bool(true)".to_string(),
                "false" => "LuaVal::Bool(false)".to_string(),
                "function" => self.parse_anon_function(),
                "self" => "self_val.clone()".to_string(),
                other => {
                    if self.cg.top_fns.contains(other) {
                        format!("LuaVal::func(|__a| {}({}))", other, "LuaVal::Nil")
                    } else {
                        format!("{}.clone()", other)
                    }
                }
            },
            TokenKind::Punct if tok.text == "(" => {
                let inner = self.parse_or();
                if self.peek().is_some_and(|t| t.is_punct(")")) {
                    self.bump();
                }
                inner
            }
            TokenKind::Punct if tok.text == "{" => self.parse_table_literal(),
            _ => "LuaVal::Nil".to_string(),
        }
    }

    fn parse_table_literal(&mut self) -> String {
        let mut arr = Vec::new();
        let mut entries = Vec::new();
        loop {
            self.skip_newlines();
            if self.peek().is_none() || self.peek().is_some_and(|t| t.is_punct("}")) {
                self.bump();
                break;
            }
            // `[key] = value`
            if self.peek().is_some_and(|t| t.is_punct("[")) {
                self.bump();
                let key = self.parse_or();
                if self.peek().is_some_and(|t| t.is_punct("]")) {
                    self.bump();
                }
                if self.peek().is_some_and(|t| t.is_punct("=")) {
                    self.bump();
                }
                let val = self.parse_or();
                entries.push(format!("({}, {})", key, val));
            }
            // `name = value`
            else if self.peek().is_some_and(|t| t.kind == TokenKind::Ident)
                && self.tokens.get(self.pos + 1).is_some_and(|t| t.is_punct("="))
            {
                let key = self.bump().unwrap().text.clone();
                self.bump(); // =
                let val = self.parse_or();
                entries.push(format!("(LuaVal::from(\"{}\"), {})", key, val));
            } else {
                arr.push(self.parse_or());
            }
            self.skip_newlines();
            if self.peek().is_some_and(|t| t.is_punct(",") || t.is_punct(";")) {
                self.bump();
            }
        }
        format!(
            "__lua::make_table(vec![{}], vec![{}])",
            arr.join(", "),
            entries.join(", ")
        )
    }

    fn parse_anon_function(&mut self) -> String {
        let mut param_names = Vec::new();
        if self.peek().is_some_and(|t| t.is_punct("(")) {
            self.bump();
            while let Some(tok) = self.peek().cloned() {
                if tok.is_punct(")") {
                    self.bump();
                    break;
                }
                if tok.kind == TokenKind::Ident {
                    param_names.push(tok.text);
                }
                self.bump();
            }
        }
        // Collect body tokens until matching `end`.
        let mut depth = 1usize;
        let start = self.pos;
        while let Some(tok) = self.peek() {
            if tok.kind == TokenKind::Ident {
                match tok.text.as_str() {
                    "function" | "if" | "do" | "while" | "for" | "loop" => depth += 1,
                    "end" => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            self.pos += 1;
        }
        let body_tokens = self.tokens[start..self.pos].to_vec();
        if self.peek().is_some_and(|t| t.is_ident("end")) {
            self.bump();
        }
        // Parse the body tokens with the main LuaRust parser.
        let mut parse_toks = body_tokens;
        parse_toks.push(Token::synthetic(TokenKind::Eof, ""));
        let body_stmts = crate::parser::parse(parse_toks)
            .map(|p| p.stmts)
            .unwrap_or_default();

        let args_tmp = self.cg.next_tmp();
        let mut bind = Vec::new();
        for (i, name) in param_names.iter().enumerate() {
            bind.push(format!(
                "let mut {}: LuaVal = {}.get({}).cloned().unwrap_or(LuaVal::Nil);",
                name, args_tmp, i
            ));
        }
        let body_code = self.cg.render_closure_body(&param_names, &body_stmts);
        format!(
            "LuaVal::func(move |{}| {{ {} {} }})",
            args_tmp,
            bind.join(" "),
            body_code
        )
    }
}

fn is_dyn_builtin(name: &str) -> bool {
    matches!(
        name,
        "print"
            | "eprint"
            | "tostring"
            | "tonumber"
            | "type"
            | "assert"
            | "error"
            | "pcall"
            | "pairs"
            | "ipairs"
            | "dbg"
    )
}

fn lower_dyn_builtin(name: &str, args: &[String]) -> String {
    match name {
        "print" => format!("__lua::print(vec![{}])", args.join(", ")),
        "eprint" => format!("__lua::eprint(vec![{}])", args.join(", ")),
        "tostring" => format!(
            "LuaVal::from(format!(\"{{}}\", {}))",
            args.first().map(String::as_str).unwrap_or("LuaVal::Nil")
        ),
        "tonumber" => format!(
            "__lua::tonumber(&({}))",
            args.first().map(String::as_str).unwrap_or("LuaVal::Nil")
        ),
        "type" => format!(
            "__lua::type_of(&({}))",
            args.first().map(String::as_str).unwrap_or("LuaVal::Nil")
        ),
        "assert" => {
            let cond = args.first().map(String::as_str).unwrap_or("LuaVal::Bool(false)");
            let msg = args
                .get(1)
                .map(String::as_str)
                .unwrap_or("LuaVal::from(\"assertion failed!\")");
            format!("__lua::lua_assert(&({}), &({}))", cond, msg)
        }
        "error" => format!(
            "__lua::lua_error(&({}))",
            args.first()
                .map(String::as_str)
                .unwrap_or("LuaVal::from(\"error\")")
        ),
        "pcall" => {
            let f = args.first().map(String::as_str).unwrap_or("LuaVal::Nil");
            let rest = if args.len() > 1 {
                args[1..].join(", ")
            } else {
                String::new()
            };
            format!("__lua::pcall(&({}), vec![{}])", f, rest)
        }
        "dbg" => format!(
            "dbg!({})",
            args.first().map(String::as_str).unwrap_or("LuaVal::Nil")
        ),
        _ => "LuaVal::Nil".to_string(),
    }
}

fn lower_dyn_ns_call(ns: &str, name: &str, args: &[String]) -> String {
    let a = |i: usize| args.get(i).map(String::as_str).unwrap_or("LuaVal::Nil");
    match (ns, name) {
        ("io", "write") => format!("__lua::io_write(&({}))", a(0)),
        ("io", "read") => "__lua::io_read()".to_string(),
        ("os", "time") => "__lua::os_time()".to_string(),
        ("math", "randomseed") => format!("__lua::math_randomseed(&({}))", a(0)),
        ("math", "random") if args.is_empty() => "__lua::math_random_f64()".to_string(),
        ("math", "random") if args.len() == 1 => {
            format!("__lua::math_random_range(&LuaVal::Int(1), &({}))", a(0))
        }
        ("math", "random") => format!("__lua::math_random_range(&({}), &({}))", a(0), a(1)),
        ("math", "floor") => format!("__lua::math_floor(&({}))", a(0)),
        ("math", "ceil") => format!("__lua::math_ceil(&({}))", a(0)),
        ("math", "sqrt") => format!("__lua::math_sqrt(&({}))", a(0)),
        ("math", "abs") => format!("__lua::math_abs(&({}))", a(0)),
        ("math", "min") => format!("__lua::math_min(&({}), &({}))", a(0), a(1)),
        ("math", "max") => format!("__lua::math_max(&({}), &({}))", a(0), a(1)),
        ("math", "pow") => format!("__lua::pow(&({}), &({}))", a(0), a(1)),
        ("string", "len") => format!("__lua::len(&({}))", a(0)),
        ("string", "upper") => format!("__lua::string_upper(&({}))", a(0)),
        ("string", "lower") => format!("__lua::string_lower(&({}))", a(0)),
        ("string", "rep") => format!("__lua::string_rep(&({}), &({}))", a(0), a(1)),
        ("string", "reverse") => format!("__lua::string_reverse(&({}))", a(0)),
        ("string", "sub") => {
            if args.len() >= 3 {
                format!("__lua::string_sub(&({}), &({}), Some(&({})))", a(0), a(1), a(2))
            } else {
                format!("__lua::string_sub(&({}), &({}), None)", a(0), a(1))
            }
        }
        ("string", "find") => format!("__lua::string_find(&({}), &({}))", a(0), a(1)),
        ("string", "gsub") => format!("__lua::string_gsub(&({}), &({}), &({}))", a(0), a(1), a(2)),
        ("string", "format") => {
            let rest = if args.len() > 1 {
                args[1..].join(", ")
            } else {
                String::new()
            };
            format!("__lua::string_format(&({}), vec![{}])", a(0), rest)
        }
        ("table", "insert") => {
            if args.len() >= 3 {
                format!("__lua::table_insert_at(&({}), &({}), {})", a(0), a(1), a(2))
            } else {
                format!("__lua::table_insert(&({}), {})", a(0), a(1))
            }
        }
        ("table", "remove") => {
            if args.len() >= 2 {
                format!("__lua::table_remove(&({}), Some(&({})))", a(0), a(1))
            } else {
                format!("__lua::table_remove(&({}), None)", a(0))
            }
        }
        ("table", "concat") => {
            if args.len() >= 2 {
                format!("__lua::table_concat(&({}), Some(&({})))", a(0), a(1))
            } else {
                format!("__lua::table_concat(&({}), None)", a(0))
            }
        }
        ("table", "sort") => {
            if args.len() >= 2 {
                format!("__lua::table_sort(&({}), Some(&({})))", a(0), a(1))
            } else {
                format!("__lua::table_sort(&({}), None)", a(0))
            }
        }
        ("fs", "read") => format!("__lua::fs_read(&({}))", a(0)),
        ("fs", "write") => format!("__lua::fs_write(&({}), &({}))", a(0), a(1)),
        ("fs", "append") => format!("__lua::fs_append(&({}), &({}))", a(0), a(1)),
        ("fs", "exists") => format!("__lua::fs_exists(&({}))", a(0)),
        ("fs", "is_file") => format!("__lua::fs_is_file(&({}))", a(0)),
        ("fs", "is_dir") => format!("__lua::fs_is_dir(&({}))", a(0)),
        ("fs", "mkdir") => format!("__lua::fs_mkdir(&({}))", a(0)),
        ("fs", "remove") => format!("__lua::fs_remove(&({}))", a(0)),
        ("thread", "sleep") => format!("__lua::thread_sleep(&({}))", a(0)),
        ("thread", "cpus") => "__lua::thread_cpus()".to_string(),
        ("env", "get") => format!("__lua::env_get(&({}))", a(0)),
        ("env", "cwd") => "__lua::env_cwd()".to_string(),
        ("env", "os") => "LuaVal::from(std::env::consts::OS)".to_string(),
        ("env", "arch") => "LuaVal::from(std::env::consts::ARCH)".to_string(),
        ("time", "now_ms") => "__lua::time_now_ms()".to_string(),
        ("time", "now_secs") => "__lua::os_time()".to_string(),
        ("proc", "pid") => "LuaVal::Int(std::process::id() as i64)".to_string(),
        _ => "LuaVal::Nil".to_string(),
    }
}

const LUA_DYN_RUNTIME: &str = r#"#[allow(dead_code, unused_imports, unused_variables, unused_mut)]
mod __lua {
    use std::cell::RefCell;
    use std::fmt;
    use std::io::{self, Write};
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::rc::Rc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static RNG_STATE: AtomicU64 = AtomicU64::new(0x9e3779b97f4a7c15);

    #[derive(Default)]
    pub struct LuaTable {
        pub arr: Vec<LuaVal>,
        pub map: Vec<(LuaVal, LuaVal)>,
    }

    #[derive(Clone)]
    pub enum LuaVal {
        Nil,
        Bool(bool),
        Int(i64),
        Float(f64),
        Str(String),
        Table(Rc<RefCell<LuaTable>>),
        Func(Rc<dyn Fn(Vec<LuaVal>) -> LuaVal>),
    }

    impl LuaVal {
        pub fn func(f: impl Fn(Vec<LuaVal>) -> LuaVal + 'static) -> Self {
            LuaVal::Func(Rc::new(f))
        }
    }

    impl From<&str> for LuaVal {
        fn from(s: &str) -> Self {
            LuaVal::Str(s.to_string())
        }
    }

    impl From<String> for LuaVal {
        fn from(s: String) -> Self {
            LuaVal::Str(s)
        }
    }

    impl fmt::Debug for LuaVal {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "{}", self)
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
                LuaVal::Table(_) => write!(f, "table"),
                LuaVal::Func(_) => write!(f, "function"),
            }
        }
    }

    pub fn num_val(v: f64) -> LuaVal {
        if v.fract() == 0.0 && v >= (i64::MIN as f64) && v <= (i64::MAX as f64) {
            LuaVal::Int(v as i64)
        } else {
            LuaVal::Float(v)
        }
    }

    pub fn to_f64(v: &LuaVal) -> f64 {
        match v {
            LuaVal::Int(n) => *n as f64,
            LuaVal::Float(x) => *x,
            LuaVal::Str(s) => s.trim().parse::<f64>().unwrap_or(0.0),
            LuaVal::Bool(true) => 1.0,
            _ => 0.0,
        }
    }

    pub fn truthy(v: &LuaVal) -> bool {
        !matches!(v, LuaVal::Nil | LuaVal::Bool(false))
    }

    pub fn eq_raw(a: &LuaVal, b: &LuaVal) -> bool {
        match (a, b) {
            (LuaVal::Nil, LuaVal::Nil) => true,
            (LuaVal::Bool(x), LuaVal::Bool(y)) => x == y,
            (LuaVal::Int(x), LuaVal::Int(y)) => x == y,
            (LuaVal::Float(x), LuaVal::Float(y)) => x == y,
            (LuaVal::Int(x), LuaVal::Float(y)) => (*x as f64) == *y,
            (LuaVal::Float(x), LuaVal::Int(y)) => *x == (*y as f64),
            (LuaVal::Str(x), LuaVal::Str(y)) => x == y,
            (LuaVal::Table(x), LuaVal::Table(y)) => Rc::ptr_eq(x, y),
            _ => false,
        }
    }

    pub fn eq(a: &LuaVal, b: &LuaVal) -> LuaVal { LuaVal::Bool(eq_raw(a, b)) }
    pub fn ne(a: &LuaVal, b: &LuaVal) -> LuaVal { LuaVal::Bool(!eq_raw(a, b)) }
    pub fn lt(a: &LuaVal, b: &LuaVal) -> LuaVal {
        match (a, b) {
            (LuaVal::Str(x), LuaVal::Str(y)) => LuaVal::Bool(x < y),
            _ => LuaVal::Bool(to_f64(a) < to_f64(b)),
        }
    }
    pub fn le(a: &LuaVal, b: &LuaVal) -> LuaVal {
        match (a, b) {
            (LuaVal::Str(x), LuaVal::Str(y)) => LuaVal::Bool(x <= y),
            _ => LuaVal::Bool(to_f64(a) <= to_f64(b)),
        }
    }
    pub fn gt(a: &LuaVal, b: &LuaVal) -> LuaVal {
        match (a, b) {
            (LuaVal::Str(x), LuaVal::Str(y)) => LuaVal::Bool(x > y),
            _ => LuaVal::Bool(to_f64(a) > to_f64(b)),
        }
    }
    pub fn ge(a: &LuaVal, b: &LuaVal) -> LuaVal {
        match (a, b) {
            (LuaVal::Str(x), LuaVal::Str(y)) => LuaVal::Bool(x >= y),
            _ => LuaVal::Bool(to_f64(a) >= to_f64(b)),
        }
    }

    pub fn add(a: &LuaVal, b: &LuaVal) -> LuaVal {
        match (a, b) {
            (LuaVal::Int(x), LuaVal::Int(y)) => LuaVal::Int(x + y),
            _ => num_val(to_f64(a) + to_f64(b)),
        }
    }
    pub fn sub(a: &LuaVal, b: &LuaVal) -> LuaVal {
        match (a, b) {
            (LuaVal::Int(x), LuaVal::Int(y)) => LuaVal::Int(x - y),
            _ => num_val(to_f64(a) - to_f64(b)),
        }
    }
    pub fn mul(a: &LuaVal, b: &LuaVal) -> LuaVal {
        match (a, b) {
            (LuaVal::Int(x), LuaVal::Int(y)) => LuaVal::Int(x * y),
            _ => num_val(to_f64(a) * to_f64(b)),
        }
    }
    pub fn div(a: &LuaVal, b: &LuaVal) -> LuaVal {
        num_val(to_f64(a) / to_f64(b))
    }
    pub fn rem(a: &LuaVal, b: &LuaVal) -> LuaVal {
        match (a, b) {
            (LuaVal::Int(x), LuaVal::Int(y)) => LuaVal::Int(x % y),
            _ => num_val(to_f64(a) % to_f64(b)),
        }
    }
    pub fn pow(a: &LuaVal, b: &LuaVal) -> LuaVal {
        num_val(to_f64(a).powf(to_f64(b)))
    }
    pub fn neg(a: &LuaVal) -> LuaVal {
        match a {
            LuaVal::Int(x) => LuaVal::Int(-x),
            _ => LuaVal::Float(-to_f64(a)),
        }
    }
    pub fn concat(a: &LuaVal, b: &LuaVal) -> LuaVal {
        LuaVal::Str(format!("{}{}", a, b))
    }
    pub fn len(v: &LuaVal) -> LuaVal {
        match v {
            LuaVal::Str(s) => LuaVal::Int(s.len() as i64),
            LuaVal::Table(t) => LuaVal::Int(t.borrow().arr.len() as i64),
            _ => LuaVal::Int(0),
        }
    }

    pub fn make_table(arr: Vec<LuaVal>, map: Vec<(LuaVal, LuaVal)>) -> LuaVal {
        LuaVal::Table(Rc::new(RefCell::new(LuaTable { arr, map })))
    }

    pub fn get(t: &LuaVal, key: &LuaVal) -> LuaVal {
        let LuaVal::Table(rc) = t else { return LuaVal::Nil };
        let tbl = rc.borrow();
        if let LuaVal::Int(i) = key {
            if *i >= 1 && (*i as usize) <= tbl.arr.len() {
                return tbl.arr[(*i - 1) as usize].clone();
            }
        }
        for (k, v) in &tbl.map {
            if eq_raw(k, key) {
                return v.clone();
            }
        }
        LuaVal::Nil
    }

    pub fn set(t: &LuaVal, key: LuaVal, val: LuaVal) {
        let LuaVal::Table(rc) = t else { return };
        let mut tbl = rc.borrow_mut();
        if let LuaVal::Int(i) = &key {
            if *i >= 1 && (*i as usize) <= tbl.arr.len() {
                tbl.arr[(*i - 1) as usize] = val;
                return;
            }
            if *i == (tbl.arr.len() as i64) + 1 {
                tbl.arr.push(val);
                return;
            }
        }
        for (k, v) in &mut tbl.map {
            if eq_raw(k, &key) {
                *v = val;
                return;
            }
        }
        tbl.map.push((key, val));
    }

    pub fn call(f: &LuaVal, args: Vec<LuaVal>) -> LuaVal {
        match f {
            LuaVal::Func(rc) => rc(args),
            _ => panic!("attempt to call a {} value", type_of(f)),
        }
    }

    pub fn pairs(t: &LuaVal) -> Vec<(LuaVal, LuaVal)> {
        let LuaVal::Table(rc) = t else { return Vec::new() };
        let tbl = rc.borrow();
        let mut out = Vec::new();
        for (i, v) in tbl.arr.iter().enumerate() {
            out.push((LuaVal::Int((i + 1) as i64), v.clone()));
        }
        for (k, v) in &tbl.map {
            out.push((k.clone(), v.clone()));
        }
        out
    }

    pub fn ipairs(t: &LuaVal) -> Vec<(LuaVal, LuaVal)> {
        let LuaVal::Table(rc) = t else { return Vec::new() };
        let tbl = rc.borrow();
        tbl.arr
            .iter()
            .enumerate()
            .map(|(i, v)| (LuaVal::Int((i + 1) as i64), v.clone()))
            .collect()
    }

    pub fn iter_vals(t: &LuaVal) -> Vec<LuaVal> {
        let LuaVal::Table(rc) = t else { return Vec::new() };
        rc.borrow().arr.clone()
    }

    pub fn table_insert(t: &LuaVal, val: LuaVal) -> LuaVal {
        if let LuaVal::Table(rc) = t {
            rc.borrow_mut().arr.push(val);
        }
        LuaVal::Nil
    }

    pub fn table_insert_at(t: &LuaVal, pos: &LuaVal, val: LuaVal) -> LuaVal {
        if let LuaVal::Table(rc) = t {
            let mut tbl = rc.borrow_mut();
            let idx = (to_f64(pos) as usize).saturating_sub(1).min(tbl.arr.len());
            tbl.arr.insert(idx, val);
        }
        LuaVal::Nil
    }

    pub fn table_remove(t: &LuaVal, pos: Option<&LuaVal>) -> LuaVal {
        let LuaVal::Table(rc) = t else { return LuaVal::Nil };
        let mut tbl = rc.borrow_mut();
        if tbl.arr.is_empty() {
            return LuaVal::Nil;
        }
        match pos {
            Some(p) => {
                let idx = (to_f64(p) as usize).saturating_sub(1);
                if idx < tbl.arr.len() { tbl.arr.remove(idx) } else { LuaVal::Nil }
            }
            None => tbl.arr.pop().unwrap_or(LuaVal::Nil),
        }
    }

    pub fn table_concat(t: &LuaVal, sep: Option<&LuaVal>) -> LuaVal {
        let LuaVal::Table(rc) = t else { return LuaVal::from("") };
        let sep_s = sep.map(|s| s.to_string()).unwrap_or_default();
        let parts: Vec<String> = rc.borrow().arr.iter().map(|v| v.to_string()).collect();
        LuaVal::Str(parts.join(&sep_s))
    }

    pub fn table_sort(t: &LuaVal, cmp: Option<&LuaVal>) -> LuaVal {
        let LuaVal::Table(rc) = t else { return LuaVal::Nil };
        let mut tbl = rc.borrow_mut();
        if let Some(cmp_fn) = cmp {
            tbl.arr.sort_by(|a, b| {
                let r = call(cmp_fn, vec![a.clone(), b.clone()]);
                if truthy(&r) {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                }
            });
        } else {
            tbl.arr.sort_by(|a, b| {
                if truthy(&lt(a, b)) {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                }
            });
        }
        LuaVal::Nil
    }

    pub fn print(args: Vec<LuaVal>) -> LuaVal {
        let parts: Vec<String> = args.iter().map(|v| v.to_string()).collect();
        println!("{}", parts.join("\t"));
        LuaVal::Nil
    }

    pub fn eprint(args: Vec<LuaVal>) -> LuaVal {
        let parts: Vec<String> = args.iter().map(|v| v.to_string()).collect();
        eprintln!("{}", parts.join("\t"));
        LuaVal::Nil
    }

    pub fn type_of(v: &LuaVal) -> LuaVal {
        let name = match v {
            LuaVal::Nil => "nil",
            LuaVal::Bool(_) => "boolean",
            LuaVal::Int(_) | LuaVal::Float(_) => "number",
            LuaVal::Str(_) => "string",
            LuaVal::Table(_) => "table",
            LuaVal::Func(_) => "function",
        };
        LuaVal::from(name)
    }

    pub fn tonumber(v: &LuaVal) -> LuaVal {
        match v {
            LuaVal::Int(_) | LuaVal::Float(_) => v.clone(),
            LuaVal::Str(s) => {
                let t = s.trim();
                if let Ok(n) = t.parse::<i64>() {
                    LuaVal::Int(n)
                } else if let Ok(f) = t.parse::<f64>() {
                    LuaVal::Float(f)
                } else {
                    LuaVal::Nil
                }
            }
            _ => LuaVal::Nil,
        }
    }

    pub fn lua_assert(cond: &LuaVal, msg: &LuaVal) -> LuaVal {
        if !truthy(cond) {
            panic!("{}", msg);
        }
        cond.clone()
    }

    pub fn lua_error(msg: &LuaVal) -> LuaVal {
        panic!("{}", msg);
    }

    pub fn pcall(f: &LuaVal, args: Vec<LuaVal>) -> LuaVal {
        let res = catch_unwind(AssertUnwindSafe(|| call(f, args)));
        LuaVal::Bool(res.is_ok())
    }

    pub fn io_write(v: &LuaVal) -> LuaVal {
        print!("{}", v);
        let _ = io::stdout().flush();
        LuaVal::Nil
    }

    pub fn io_read() -> LuaVal {
        let mut buf = String::new();
        let _ = io::stdin().read_line(&mut buf);
        while buf.ends_with('\n') || buf.ends_with('\r') {
            buf.pop();
        }
        LuaVal::Str(buf)
    }

    pub fn os_time() -> LuaVal {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        LuaVal::Int(secs)
    }

    pub fn math_randomseed(seed: &LuaVal) -> LuaVal {
        let s = to_f64(seed) as u64;
        RNG_STATE.store(if s == 0 { 0x9e3779b97f4a7c15 } else { s }, Ordering::Relaxed);
        LuaVal::Nil
    }

    fn next_u64() -> u64 {
        let mut x = RNG_STATE.load(Ordering::Relaxed);
        if x == 0 { x = 0x9e3779b97f4a7c15; }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        RNG_STATE.store(x, Ordering::Relaxed);
        x.wrapping_mul(0x2545f4914f6cdd1d)
    }

    pub fn math_random_f64() -> LuaVal {
        LuaVal::Float((next_u64() >> 11) as f64 / ((1u64 << 53) as f64))
    }

    pub fn math_random_range(min: &LuaVal, max: &LuaVal) -> LuaVal {
        let lo = to_f64(min) as i64;
        let hi = to_f64(max) as i64;
        if hi <= lo { return LuaVal::Int(lo); }
        let span = (hi as i128 - lo as i128 + 1) as u64;
        LuaVal::Int(lo + (next_u64() % span) as i64)
    }

    pub fn math_floor(v: &LuaVal) -> LuaVal { LuaVal::Int(to_f64(v).floor() as i64) }
    pub fn math_ceil(v: &LuaVal) -> LuaVal { LuaVal::Int(to_f64(v).ceil() as i64) }
    pub fn math_sqrt(v: &LuaVal) -> LuaVal { LuaVal::Float(to_f64(v).sqrt()) }
    pub fn math_abs(v: &LuaVal) -> LuaVal { num_val(to_f64(v).abs()) }
    pub fn math_min(a: &LuaVal, b: &LuaVal) -> LuaVal { num_val(to_f64(a).min(to_f64(b))) }
    pub fn math_max(a: &LuaVal, b: &LuaVal) -> LuaVal { num_val(to_f64(a).max(to_f64(b))) }

    pub fn string_upper(v: &LuaVal) -> LuaVal { LuaVal::Str(v.to_string().to_uppercase()) }
    pub fn string_lower(v: &LuaVal) -> LuaVal { LuaVal::Str(v.to_string().to_lowercase()) }
    pub fn string_rep(v: &LuaVal, n: &LuaVal) -> LuaVal {
        LuaVal::Str(v.to_string().repeat(to_f64(n).max(0.0) as usize))
    }
    pub fn string_reverse(v: &LuaVal) -> LuaVal {
        LuaVal::Str(v.to_string().chars().rev().collect())
    }
    pub fn string_sub(v: &LuaVal, i: &LuaVal, j: Option<&LuaVal>) -> LuaVal {
        let chars: Vec<char> = v.to_string().chars().collect();
        let len = chars.len() as i64;
        let mut start = to_f64(i) as i64;
        if start < 0 { start = len + 1 + start; }
        let start_u = (start.max(1) - 1) as usize;
        let mut end = j.map(|x| to_f64(x) as i64).unwrap_or(len);
        if end < 0 { end = len + 1 + end; }
        let end_u = end.max(0).min(len) as usize;
        if start_u >= end_u { return LuaVal::from(""); }
        LuaVal::Str(chars[start_u..end_u].iter().collect())
    }
    pub fn string_find(s: &LuaVal, pat: &LuaVal) -> LuaVal {
        let hs = s.to_string();
        let needle = pat.to_string();
        if let Some(pos) = hs.find(&needle) {
            LuaVal::Int((pos + 1) as i64)
        } else {
            LuaVal::Nil
        }
    }
    pub fn string_gsub(s: &LuaVal, pat: &LuaVal, rep: &LuaVal) -> LuaVal {
        LuaVal::Str(s.to_string().replace(&pat.to_string(), &rep.to_string()))
    }
    pub fn string_format(fmt_val: &LuaVal, args: Vec<LuaVal>) -> LuaVal {
        let fmt_s = fmt_val.to_string();
        let chars: Vec<char> = fmt_s.chars().collect();
        let mut out = String::new();
        let mut i = 0usize;
        let mut arg_idx = 0usize;
        while i < chars.len() {
            if chars[i] == '%' && i + 1 < chars.len() {
                i += 1;
                if chars[i] == '%' {
                    out.push('%');
                    i += 1;
                    continue;
                }
                let mut precision: Option<usize> = None;
                if chars[i] == '.' {
                    i += 1;
                    let start = i;
                    while i < chars.len() && chars[i].is_ascii_digit() { i += 1; }
                    if i > start {
                        let num: String = chars[start..i].iter().collect();
                        precision = num.parse().ok();
                    }
                }
                let spec = if i < chars.len() { chars[i] } else { 's' };
                i += 1;
                let v = args.get(arg_idx).unwrap_or(&LuaVal::Nil);
                arg_idx += 1;
                match spec {
                    's' => out.push_str(&v.to_string()),
                    'd' | 'i' => out.push_str(&format!("{}", to_f64(v) as i64)),
                    'f' => {
                        let p = precision.unwrap_or(6);
                        out.push_str(&format!("{:.*}", p, to_f64(v)));
                    }
                    'x' => out.push_str(&format!("{:x}", to_f64(v) as i64)),
                    'X' => out.push_str(&format!("{:X}", to_f64(v) as i64)),
                    _ => out.push_str(&v.to_string()),
                }
            } else {
                out.push(chars[i]);
                i += 1;
            }
        }
        LuaVal::Str(out)
    }

    pub fn fs_read(p: &LuaVal) -> LuaVal {
        LuaVal::Str(std::fs::read_to_string(p.to_string()).unwrap_or_default())
    }
    pub fn fs_write(p: &LuaVal, c: &LuaVal) -> LuaVal {
        let _ = std::fs::write(p.to_string(), c.to_string());
        LuaVal::Nil
    }
    pub fn fs_append(p: &LuaVal, c: &LuaVal) -> LuaVal {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p.to_string()) {
            let _ = write!(f, "{}", c);
        }
        LuaVal::Nil
    }
    pub fn fs_exists(p: &LuaVal) -> LuaVal { LuaVal::Bool(std::path::Path::new(&p.to_string()).exists()) }
    pub fn fs_is_file(p: &LuaVal) -> LuaVal { LuaVal::Bool(std::path::Path::new(&p.to_string()).is_file()) }
    pub fn fs_is_dir(p: &LuaVal) -> LuaVal { LuaVal::Bool(std::path::Path::new(&p.to_string()).is_dir()) }
    pub fn fs_mkdir(p: &LuaVal) -> LuaVal { let _ = std::fs::create_dir_all(p.to_string()); LuaVal::Nil }
    pub fn fs_remove(p: &LuaVal) -> LuaVal {
        let s = p.to_string();
        let path = std::path::Path::new(&s);
        if path.is_dir() { let _ = std::fs::remove_dir_all(path); } else { let _ = std::fs::remove_file(path); }
        LuaVal::Nil
    }
    pub fn thread_sleep(ms: &LuaVal) -> LuaVal {
        std::thread::sleep(std::time::Duration::from_millis(to_f64(ms).max(0.0) as u64));
        LuaVal::Nil
    }
    pub fn thread_cpus() -> LuaVal {
        LuaVal::Int(std::thread::available_parallelism().map(|n| n.get() as i64).unwrap_or(1))
    }
    pub fn env_get(k: &LuaVal) -> LuaVal {
        match std::env::var(k.to_string()) {
            Ok(v) => LuaVal::Str(v),
            Err(_) => LuaVal::Nil,
        }
    }
    pub fn env_cwd() -> LuaVal {
        LuaVal::Str(std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default())
    }
    pub fn time_now_ms() -> LuaVal {
        LuaVal::Int(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0))
    }
}
"#;
