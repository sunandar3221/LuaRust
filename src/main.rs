use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use luarust::error::LuaRustError;

const HELP: &str = "\
LuaRust — Rust dengan sintaks ala Lua (.luars <-> .rs)

CARA CEPAT:
    luarust <file.luars|.lua>            Langsung ubah .luars/.lua -> .rs
    luarust <file.rs>                    Otomatis: Rust -> .luars, atau Lua-in-.rs -> .rs
    luarust run <file.luars|.lua|.rs>    Terjemahkan (jika perlu), kompilasi, lalu jalankan
    luarust                              Buka menu interaktif (saat di terminal)

PERINTAH:
    to-rs <file.luars> [-o <file.rs>]    Ubah .luars menjadi Rust (.rs)
    to-luars <file.rs> [-o <file.luars>] Ubah Rust (.rs) menjadi .luars
    check <file.luars|file.rs>           Validasi sintaks, tipe, dan borrow file
    run <file.luars> [-- <argumen>...]   Terjemahkan, kompilasi, lalu jalankan

OPSI:
    -o, --output <path>   Tujuan output; '-' menulis ke stdout
    --syntax-only         Hanya validasi sintaks (tanpa rustc type/borrow check)
    -h, --help            Tampilkan bantuan ini
    -V, --version         Tampilkan versi

Alias: 'rs'/'build' = 'to-rs', 'luars'/'lua'/'decompile' = 'to-luars',
       'c' = 'check', 'r' = 'run'.

Tanpa -o, output ditulis di samping file sumber dengan ekstensi baru.
Contoh:
    luarust mykode.luars
    luarust examples/fizzbuzz.luars
    luarust run mykode.luars
    luarust to-luars src/main.rs -o hasil.luars
";

struct AppError {
    code: i32,
    text: String,
}

impl AppError {
    fn msg(text: impl Into<String>) -> Self {
        Self {
            code: 1,
            text: text.into(),
        }
    }

    fn usage(text: impl Into<String>) -> Self {
        Self {
            code: 1,
            text: format!("{}\n\nJalankan `luarust --help` untuk bantuan.", text.into()),
        }
    }

    fn io(action: &str, path: &Path, err: std::io::Error) -> Self {
        Self {
            code: 2,
            text: format!("gagal {} '{}': {}", action, path.display(), err),
        }
    }

    fn diag(err: &LuaRustError, source: &str, path: &Path) -> Self {
        Self {
            code: 1,
            text: err.render(source, &path.display().to_string()),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match dispatch(&args) {
        Ok(code) => code,
        Err(err) => {
            eprint!("{}", err.text);
            if !err.text.ends_with('\n') {
                eprintln!();
            }
            err.code
        }
    };
    std::process::exit(code);
}

fn dispatch(args: &[String]) -> Result<i32, AppError> {
    let Some(cmd) = args.first().map(String::as_str) else {
        if io::stdin().is_terminal() {
            return run_interactive();
        }
        print!("{}", HELP);
        return Ok(0);
    };
    let lower = cmd.to_ascii_lowercase();
    if lower.ends_with(".luars") || lower.ends_with(".lua") {
        return parse_convert(args, true);
    }
    if lower.ends_with(".rs") {
        let source = read_source(Path::new(cmd))?;
        let is_valid_rust = luarust::check_rust_syntax_only(&source).is_ok();
        return parse_convert(args, !is_valid_rust);
    }
    match cmd {
        "-h" | "--help" | "help" => {
            print!("{}", HELP);
            Ok(0)
        }
        "-V" | "--version" => {
            println!("luarust {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        "to-rs" | "build" | "rs" => parse_convert(&args[1..], true),
        "to-luars" | "decompile" | "luars" | "lua" => parse_convert(&args[1..], false),
        "check" | "c" => parse_check(&args[1..]),
        "run" | "r" => parse_run(&args[1..]),
        other => Err(AppError::usage(format!(
            "perintah tidak dikenal: '{}'",
            other
        ))),
    }
}

fn prompt_line(label: &str) -> Result<String, AppError> {
    print!("{}", label);
    let _ = io::stdout().flush();
    let mut buf = String::new();
    io::stdin()
        .read_line(&mut buf)
        .map_err(|e| AppError::msg(format!("gagal membaca input: {}", e)))?;
    let trimmed = buf.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| trimmed.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(trimmed);
    Ok(unquoted.to_string())
}

fn run_interactive() -> Result<i32, AppError> {
    println!("=== LuaRust ({}) ===", env!("CARGO_PKG_VERSION"));
    println!("1) Ubah .luars -> .rs");
    println!("2) Ubah .rs -> .luars");
    println!("3) Jalankan file .luars (run)");
    println!("4) Cek file .luars / .rs (check)");
    println!("5) Bantuan (help)");
    println!("0) Keluar");
    let choice = prompt_line("Pilih [1-5/0]: ")?;
    match choice.as_str() {
        "1" => {
            let p = prompt_line("Path file .luars: ")?;
            cmd_to_rs(Path::new(&p), None, false)
        }
        "2" => {
            let p = prompt_line("Path file .rs: ")?;
            cmd_to_luars(Path::new(&p), None)
        }
        "3" => {
            let p = prompt_line("Path file .luars: ")?;
            cmd_run(Path::new(&p), &[])
        }
        "4" => {
            let p = prompt_line("Path file (.luars/.rs): ")?;
            cmd_check(Path::new(&p), false)
        }
        "5" => {
            print!("{}", HELP);
            Ok(0)
        }
        "0" | "" => Ok(0),
        other => Err(AppError::msg(format!("pilihan tidak dikenal: '{}'", other))),
    }
}

fn parse_convert(args: &[String], to_rs: bool) -> Result<i32, AppError> {
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut syntax_only = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "-h" || arg == "--help" {
            print!("{}", HELP);
            return Ok(0);
        } else if arg == "--syntax-only" {
            syntax_only = true;
            i += 1;
        } else if arg == "-o" || arg == "--output" {
            let Some(value) = args.get(i + 1) else {
                return Err(AppError::usage(format!("opsi '{}' membutuhkan path", arg)));
            };
            if output.is_some() {
                return Err(AppError::usage("opsi output diberikan lebih dari sekali"));
            }
            output = Some(PathBuf::from(value));
            i += 2;
        } else if let Some(value) = arg.strip_prefix("--output=") {
            if output.is_some() {
                return Err(AppError::usage("opsi output diberikan lebih dari sekali"));
            }
            if value.is_empty() {
                return Err(AppError::usage("opsi '--output=' membutuhkan path"));
            }
            output = Some(PathBuf::from(value));
            i += 1;
        } else if arg.starts_with('-') && arg != "-" {
            return Err(AppError::usage(format!("opsi tidak dikenal: '{}'", arg)));
        } else if input.is_none() {
            input = Some(PathBuf::from(arg));
            i += 1;
        } else {
            return Err(AppError::usage(format!(
                "argumen berlebih: '{}'",
                arg
            )));
        }
    }
    let Some(input) = input else {
        return Err(AppError::usage(if to_rs {
            "perintah 'to-rs' membutuhkan file .luars"
        } else {
            "perintah 'to-luars' membutuhkan file .rs"
        }));
    };
    if to_rs {
        cmd_to_rs(&input, output.as_deref(), syntax_only)
    } else {
        cmd_to_luars(&input, output.as_deref())
    }
}

fn parse_check(args: &[String]) -> Result<i32, AppError> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{}", HELP);
        return Ok(0);
    }
    let mut syntax_only = false;
    let mut input: Option<&str> = None;
    for arg in args {
        if arg == "--syntax-only" {
            syntax_only = true;
        } else if arg.starts_with('-') && arg != "-" {
            return Err(AppError::usage(format!("opsi tidak dikenal: '{}'", arg)));
        } else if input.is_none() {
            input = Some(arg.as_str());
        } else {
            return Err(AppError::usage("perintah 'check' membutuhkan tepat satu file"));
        }
    }
    let Some(input) = input else {
        return Err(AppError::usage("perintah 'check' membutuhkan tepat satu file"));
    };
    cmd_check(Path::new(input), syntax_only)
}

fn parse_run(args: &[String]) -> Result<i32, AppError> {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{}", HELP);
        return Ok(0);
    }
    let Some(first) = args.first() else {
        return Err(AppError::usage("perintah 'run' membutuhkan file .luars"));
    };
    if first.starts_with('-') && first != "-" {
        return Err(AppError::usage(format!("opsi tidak dikenal: '{}'", first)));
    }
    let input = Path::new(first);
    let mut program_args: Vec<String> = Vec::new();
    let mut after_separator = false;
    for arg in &args[1..] {
        if !after_separator && arg == "--" {
            after_separator = true;
            continue;
        }
        program_args.push(arg.clone());
    }
    cmd_run(input, &program_args)
}

fn read_source(path: &Path) -> Result<String, AppError> {
    fs::read_to_string(path).map_err(|e| AppError::io("membaca", path, e))
}

fn resolve_output(input: &Path, output: Option<&Path>, ext: &str) -> PathBuf {
    match output {
        Some(p) => p.to_path_buf(),
        None => input.with_extension(ext),
    }
}

fn write_output(input: &Path, output: &Path, content: &str) -> Result<i32, AppError> {
    if output == Path::new("-") {
        print!("{}", content);
        return Ok(0);
    }
    if output == input {
        return Err(AppError::msg(format!(
            "file tujuan tidak boleh sama dengan file sumber: {}",
            output.display()
        )));
    }
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| AppError::io("membuat folder", parent, e))?;
        }
    }
    fs::write(output, content).map_err(|e| AppError::io("menulis", output, e))?;
    println!("OK: {} -> {}", input.display(), output.display());
    Ok(0)
}

fn cmd_to_rs(input: &Path, output: Option<&Path>, syntax_only: bool) -> Result<i32, AppError> {
    let source = read_source(input)?;
    let rust = if syntax_only {
        luarust::luars_to_rust_syntax_only(&source)
    } else {
        luarust::luars_to_rust(&source)
    }
    .map_err(|e| AppError::diag(&e, &source, input))?;
    let out = match output {
        Some(p) => p.to_path_buf(),
        None => {
            let ext = input
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "rs" {
                let stem = input
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("output");
                input.with_file_name(format!("{}_rust.rs", stem))
            } else {
                input.with_extension("rs")
            }
        }
    };
    write_output(input, &out, &rust)
}

fn cmd_to_luars(input: &Path, output: Option<&Path>) -> Result<i32, AppError> {
    let source = read_source(input)?;
    let luars =
        luarust::rust_to_luars(&source).map_err(|e| AppError::diag(&e, &source, input))?;
    let out = resolve_output(input, output, "luars");
    write_output(input, &out, &luars)
}

fn cmd_check(input: &Path, syntax_only: bool) -> Result<i32, AppError> {
    let source = read_source(input)?;
    let ext = input
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match (ext.as_str(), syntax_only) {
        ("luars" | "lua", true) => luarust::check_luars_syntax_only(&source),
        ("luars" | "lua", false) => luarust::check_luars(&source),
        ("rs", true) => luarust::check_rust_syntax_only(&source),
        ("rs", false) => luarust::check_rust(&source),
        _ => {
            return Err(AppError::msg(format!(
                "ekstensi file '{}' tidak dikenal; gunakan .luars, .lua, atau .rs",
                input.display()
            )))
        }
    }
    .map_err(|e| AppError::diag(&e, &source, input))?;
    println!("OK: {} valid", input.display());
    Ok(0)
}

fn cmd_run(input: &Path, args: &[String]) -> Result<i32, AppError> {
    let source = read_source(input)?;
    let ext = input
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let rust = if ext == "rs" && luarust::check_rust_syntax_only(&source).is_ok() {
        source
    } else {
        luarust::luars_to_rust(&source).map_err(|e| AppError::diag(&e, &source, input))?
    };

    let temp_dir = std::env::temp_dir().join(format!("luarust-run-{}", std::process::id()));
    if temp_dir.exists() {
        let _ = fs::remove_dir_all(&temp_dir);
    }
    fs::create_dir_all(&temp_dir)
        .map_err(|e| AppError::io("membuat folder sementara", &temp_dir, e))?;
    let src_path = temp_dir.join("main.rs");
    let exe_name = if cfg!(windows) { "main.exe" } else { "main" };
    let exe_path = temp_dir.join(exe_name);
    fs::write(&src_path, &rust)
        .map_err(|e| AppError::io("menulis source sementara", &src_path, e))?;

    let compile = Command::new("rustc")
        .arg("--edition=2021")
        .arg("-o")
        .arg(&exe_path)
        .arg(&src_path)
        .output()
        .map_err(|e| AppError::msg(format!("gagal menjalankan rustc: {}", e)))?;
    if !compile.status.success() {
        let _ = fs::remove_dir_all(&temp_dir);
        let stderr = String::from_utf8_lossy(&compile.stderr);
        return Err(AppError::msg(format!(
            "kompilasi rustc gagal untuk {}:\n{}",
            input.display(),
            stderr.trim_end()
        )));
    }

    let status = Command::new(&exe_path)
        .args(args)
        .status()
        .map_err(|e| AppError::msg(format!("gagal menjalankan program hasil kompilasi: {}", e)))?;
    let _ = fs::remove_dir_all(&temp_dir);
    Ok(status.code().unwrap_or(1))
}
