use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub mod ast;
pub mod codegen;
pub mod error;
pub mod fmt;
pub mod lexer;
pub mod lua_codegen;
pub mod parser;
pub mod rs_to_luars;

pub use error::{LuaRustError, Result};

static CHECK_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Parse and validate LuaRust source, returning its AST.
pub fn parse_luars(source: &str) -> Result<ast::Program> {
    let tokens = lexer::lex(source)?;
    parser::parse(tokens)
}

/// Generate Rust source from LuaRust source with syntax, type, and borrow checking via `rustc`.
/// Pure Lua scripts (tables, untyped functions, pairs/ipairs, etc.) automatically use the
/// standalone dynamic Lua->Rust transpiler (`lua_codegen`).
pub fn luars_to_rust(source: &str) -> Result<String> {
    let program = parse_luars(source)?;
    if lua_codegen::needs_dynamic_lua(&program) {
        let rust = lua_codegen::generate(&program);
        let file = validate_rust_syntax(&rust, "Rust hasil terjemahan")?;
        validate_rust_semantics(&rust, &file, "Rust hasil terjemahan", false)?;
        return Ok(rust);
    }
    let rust = codegen::generate(&program);
    match validate_rust_syntax(&rust, "Rust hasil terjemahan").and_then(|file| {
        validate_rust_semantics(&rust, &file, "Rust hasil terjemahan", false)?;
        Ok(rust.clone())
    }) {
        Ok(ok) => Ok(ok),
        Err(static_err) => {
            if lua_codegen::can_fallback_dynamic(&program) {
                let dyn_rust = lua_codegen::generate(&program);
                if let Ok(file) = validate_rust_syntax(&dyn_rust, "Rust hasil terjemahan") {
                    if validate_rust_semantics(&dyn_rust, &file, "Rust hasil terjemahan", false)
                        .is_ok()
                    {
                        return Ok(dyn_rust);
                    }
                }
            }
            Err(static_err)
        }
    }
}

/// Generate Rust source from LuaRust source checking syntax only (`syn`).
pub fn luars_to_rust_syntax_only(source: &str) -> Result<String> {
    let program = parse_luars(source)?;
    let rust = if lua_codegen::needs_dynamic_lua(&program) {
        lua_codegen::generate(&program)
    } else {
        codegen::generate(&program)
    };
    validate_rust_syntax(&rust, "Rust hasil terjemahan")?;
    Ok(rust)
}

/// Validate a `.luars` source string (structure + Rust syntax + type/borrow check via `rustc`).
pub fn check_luars(source: &str) -> Result<()> {
    luars_to_rust(source).map(|_| ())
}

/// Validate a `.luars` source string checking syntax only (`syn`).
pub fn check_luars_syntax_only(source: &str) -> Result<()> {
    luars_to_rust_syntax_only(source).map(|_| ())
}

/// Validate Rust source (syntax + type/borrow check via `rustc`).
pub fn check_rust(source: &str) -> Result<()> {
    let file = parse_rust_file(source)?;
    validate_rust_semantics(source, &file, "kode Rust", true)
}

/// Validate Rust syntax only using `syn`.
pub fn check_rust_syntax_only(source: &str) -> Result<()> {
    parse_rust_file(source).map(|_| ())
}

/// Convert Rust source to LuaRust source with validation in both directions.
pub fn rust_to_luars(source: &str) -> Result<String> {
    rs_to_luars::convert(source)
}

pub(crate) fn parse_rust_file(source: &str) -> Result<syn::File> {
    syn::parse_file(source).map_err(|e| {
        let start = e.span().start();
        let end = e.span().end();
        let len = if start.line == end.line {
            end.column.saturating_sub(start.column).max(1)
        } else {
            1
        };
        LuaRustError::at(
            format!("sintaks Rust tidak valid: {}", e),
            start.line,
            start.column + 1,
            len,
        )
        .with_help("periksa kurung, titik koma, dan keyword Rust di sekitar lokasi ini")
    })
}

pub(crate) fn validate_rust_syntax(source: &str, what: &str) -> Result<syn::File> {
    syn::parse_file(source).map_err(|e| {
        let start = e.span().start();
        LuaRustError::new(format!(
            "{} bukan Rust yang valid (baris {}, kolom {}): {}",
            what,
            start.line,
            start.column + 1,
            e
        ))
        .with_help("periksa ekspresi, tipe, atau pola Rust di file .luars; hasil terjemahan dapat dilihat dengan `luarust to-rs --syntax-only`")
    })
}

pub(crate) fn validate_rust_semantics(
    source: &str,
    file: &syn::File,
    what: &str,
    use_source_span: bool,
) -> Result<()> {
    let id = CHECK_COUNTER.fetch_add(1, Ordering::SeqCst);
    let temp_dir = std::env::temp_dir().join(format!("luarust-check-{}-{}", std::process::id(), id));
    if temp_dir.exists() {
        let _ = fs::remove_dir_all(&temp_dir);
    }
    fs::create_dir_all(&temp_dir)
        .map_err(|e| LuaRustError::new(format!("gagal membuat folder sementara untuk validasi rustc: {}", e)))?;

    let src_path = temp_dir.join("check.rs");
    let out_path = temp_dir.join("check.rmeta");
    if let Err(e) = fs::write(&src_path, source) {
        let _ = fs::remove_dir_all(&temp_dir);
        return Err(LuaRustError::new(format!(
            "gagal menulis file sementara untuk validasi rustc: {}",
            e
        )));
    }

    let has_main = file
        .items
        .iter()
        .any(|item| matches!(item, syn::Item::Fn(f) if f.sig.ident == "main"));
    let crate_type = if has_main { "bin" } else { "lib" };

    let output = Command::new("rustc")
        .arg("--edition=2021")
        .arg("--crate-type")
        .arg(crate_type)
        .arg("--emit=metadata")
        .arg("--cap-lints=allow")
        .arg("-o")
        .arg(&out_path)
        .arg(&src_path)
        .output();

    let _ = fs::remove_dir_all(&temp_dir);

    let output = output.map_err(|e| {
        LuaRustError::new(format!("gagal menjalankan rustc untuk validasi {}: {}", what, e))
            .with_help("pastikan rustc terpasang di PATH, atau gunakan `--syntax-only` untuk validasi sintaks saja")
    })?;

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    let src_path_str = src_path.display().to_string();
    let cleaned = if use_source_span {
        stderr.replace(&src_path_str, "<input.rs>")
    } else {
        stderr.replace(&src_path_str, "<generated.rs>")
    };

    let first_error = cleaned
        .lines()
        .find(|l| l.starts_with("error"))
        .map(|l| l.trim().to_string())
        .unwrap_or_else(|| format!("pemeriksaan tipe/borrow rustc gagal untuk {}", what));

    let span = cleaned.lines().find_map(|l| {
        let trimmed = l.trim_start();
        let rest = trimmed.strip_prefix("--> ")?;
        let after_file = rest
            .strip_prefix("<input.rs>:")
            .or_else(|| rest.strip_prefix("<generated.rs>:"))?;
        let mut parts = after_file.split(':');
        let line: usize = parts.next()?.parse().ok()?;
        let col: usize = parts.next()?.parse().ok()?;
        Some((line, col))
    });

    let err = if use_source_span {
        if let Some((line, col)) = span {
            LuaRustError::at(first_error, line, col, 1)
        } else {
            LuaRustError::new(first_error)
        }
    } else {
        LuaRustError::new(first_error)
    };

    Err(err.with_help(cleaned.trim_end().to_string()))
}
