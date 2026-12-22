use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use luarust::{check_luars, check_rust, luars_to_rust, rust_to_luars};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let id = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "luarust-test-{}-{}-{}",
        std::process::id(),
        tag,
        id
    ));
    if dir.exists() {
        let _ = fs::remove_dir_all(&dir);
    }
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_luarust")
}

#[test]
fn hello_luars_to_rust() {
    let src = include_str!("../examples/hello.luars");
    let rust = luars_to_rust(src).unwrap();
    assert!(rust.contains("// Program pertama: halo dari LuaRust"));
    assert!(rust.contains("fn main() {"));
    assert!(rust.contains("let nama = \"LuaRust\";"));
    assert!(rust.contains("println!(\"Halo, {}! {} + 2 = {}\", nama, angka - 2, 2);"));
    assert!(rust.ends_with('\n'));
    check_luars(src).unwrap();
}

#[test]
fn operators_map_to_rust() {
    let src = "\
function cek(a: bool, b: bool) -> bool
    if a and b or not a then
        return a ~= b
    end
    return false
end
";
    let rust = luars_to_rust(src).unwrap();
    assert!(rust.contains("if a && b || !a {"), "{rust}");
    assert!(rust.contains("return a != b;"), "{rust}");
}

#[test]
fn loops_convert() {
    let src = "\
function main()
    for i = 1, 5 do
        println!(\"{}\", i)
    end
    local xs = [1, 2, 3]
    for x in xs do
        println!(\"{}\", x)
    end
    while false do
        break
    end
    loop do
        continue
    end
end
";
    let rust = luars_to_rust(src).unwrap();
    assert!(rust.contains("for i in 1..=5 {"), "{rust}");
    assert!(rust.contains("for x in xs {"), "{rust}");
    assert!(rust.contains("while false {"), "{rust}");
    assert!(rust.contains("loop {"), "{rust}");
    assert!(rust.contains("break;"), "{rust}");
    assert!(rust.contains("continue;"), "{rust}");
}

#[test]
fn comments_convert_lua_style() {
    let src = "\
-- satu baris
--[[ blok
komentar ]]
function main()
    -- isi
    println!(\"hai\")
end
";
    let rust = luars_to_rust(src).unwrap();
    assert!(rust.contains("// satu baris"), "{rust}");
    assert!(rust.contains("/* blok\nkomentar */"), "{rust}");
    assert!(rust.contains("// isi"), "{rust}");
}

#[test]
fn fizzbuzz_round_trip_through_rust() {
    let src = include_str!("../examples/fizzbuzz.luars");
    let rust = luars_to_rust(src).unwrap();
    assert!(rust.contains("fn fizzbuzz(n: i64) -> String {"));
    assert!(rust.contains("for i in 1..=15 {"));
    check_rust(&rust).unwrap();

    let luars = rust_to_luars(&rust).unwrap();
    assert!(luars.contains("function fizzbuzz(n: i64) -> String"), "{luars}");
    assert!(luars.contains("for i in 1..=15 do"), "{luars}");
    assert!(luars.contains("if n % 15 == 0 then"), "{luars}");
    assert!(luars.contains("elseif n % 3 == 0 then"), "{luars}");
    assert!(luars.contains("end"), "{luars}");
    check_luars(&luars).unwrap();

    let rust2 = luars_to_rust(&luars).unwrap();
    check_rust(&rust2).unwrap();
}

#[test]
fn fitur_example_round_trips() {
    let src = include_str!("../examples/fitur.luars");
    let rust = luars_to_rust(src).unwrap();
    for needle in [
        "#[derive(Debug, Clone)]",
        "struct Titik {",
        "struct Pasangan(i64, i64);",
        "enum Arah {",
        "trait Bentuk {",
        "impl Bentuk for Lingkaran {",
        "impl Lingkaran {",
        "match a {",
        "Arah::Timur => {",
        "while i < 5 {",
        "for a in [Arah::Utara, Arah::Selatan, Arah::Timur, Arah::Barat] {",
        "loop {",
        "for n in 1..=3 {",
    ] {
        assert!(rust.contains(needle), "tidak ditemukan `{needle}` di:\n{rust}");
    }
    check_rust(&rust).unwrap();

    let luars = rust_to_luars(&rust).unwrap();
    check_luars(&luars).unwrap();
    for needle in [
        "struct Titik",
        "struct Pasangan(i64, i64);",
        "enum Arah",
        "trait Bentuk",
        "impl Bentuk for Lingkaran",
        "function arah_teks(a: Arah) -> String",
        "match a do",
        "while i < 5 do",
        "for n in 1..=3 do",
        "local mut i = 0;",
    ] {
        assert!(luars.contains(needle), "tidak ditemukan `{needle}` di:\n{luars}");
    }
    let rust2 = luars_to_rust(&luars).unwrap();
    check_rust(&rust2).unwrap();
}

#[test]
fn rust_to_luars_supports_core_items() {
    let src = r#"
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Pengguna {
    pub nama: String,
    umur: u32,
}

struct Titik(f64, f64);

pub enum Status {
    Aktif,
    Nonaktif,
    Menunggu(u32),
}

pub trait Bernyanyi {
    fn nyanyi(&self) -> String;
    fn nama(&self) -> String {
        "tanpa nama".to_string()
    }
}

impl Bernyanyi for Pengguna {
    fn nyanyi(&self) -> String {
        format!("{} sedang bernyanyi", self.nama)
    }
}

impl Pengguna {
    pub fn baru(nama: &str) -> Self {
        Self { nama: nama.to_string(), umur: 0 }
    }
}

pub const BATAS: usize = 10;
static mut HITUNGAN: usize = 0;
pub type Daftar = Vec<HashMap<String, i32>>;

pub mod util {
    pub fn tambah<T: std::ops::Add<Output = T>>(a: T, b: T) -> T
    where
        T: Copy,
    {
        a + b
    }
}

fn main() {
    let mut map: HashMap<String, i32> = HashMap::new();
    map.insert("a".to_string(), 1);
    let n = if map.len() > 0 { map.len() } else { 0 };
    let nilai = match n {
        0 => 10,
        1 => {
            let hasil = 20;
            hasil + 1
        }
        x if x > 1 => x * 2,
        _ => 0,
    };
    println!("{} {:?} {}", BATAS, map, nilai);
    let _ = util::tambah::<i32>(1, 2);
}
"#;
    let luars = rust_to_luars(src).unwrap();
    for needle in [
        "use std::collections::HashMap;",
        "#[derive(Debug, Clone)]",
        "pub struct Pengguna",
        "struct Titik(f64, f64);",
        "pub enum Status",
        "Aktif,",
        "Menunggu(u32),",
        "pub trait Bernyanyi",
        "function nyanyi(&self) -> String;",
        "impl Bernyanyi for Pengguna",
        "impl Pengguna",
        "pub const BATAS: usize = 10;",
        "static mut HITUNGAN: usize = 0;",
        "pub type Daftar = Vec<HashMap<String, i32>>;",
        "pub mod util",
        "function tambah<T: std::ops::Add<Output = T>>(a: T, b: T) -> T where T: Copy",
        "return a + b;",
        "function main()",
        "local mut map: HashMap<String, i32> = HashMap::new();",
        "local n = (if map.len() > 0 {",
        "local nilai = (match n { 0 => 10,",
        "x if x > 1 => x * 2,",
    ] {
        assert!(luars.contains(needle), "tidak ditemukan `{needle}` di:\n{luars}");
    }
    check_luars(&luars).unwrap();
    let rust = luars_to_rust(&luars).unwrap();
    check_rust(&rust).unwrap();
}

#[test]
fn generic_types_stay_valid() {
    let src = "\
function buat() -> Vec<Vec<i64>>
    return vec![vec![1, 2], vec![3]]
end

function main()
    local data: Vec<Vec<i64>> = buat()
    local genap: Vec<i64> = data.into_iter().flatten().filter(|x| x % 2 == 0).collect::<Vec<i64>>()
    println!(\"{:?}\", genap)
end
";
    let rust = luars_to_rust(src).unwrap();
    check_rust(&rust).unwrap();
    let luars = rust_to_luars(&rust).unwrap();
    check_luars(&luars).unwrap();
}

#[test]
fn match_example_converts_both_directions() {
    let src = "\
function teks(n: i64) -> String
    match n do
        0 => \"nol\".to_string(),
        x if x > 0 => do
            return \"positif\".to_string()
        end
        _ => \"negatif\".to_string(),
    end
end
";
    let rust = luars_to_rust(src).unwrap();
    assert!(rust.contains("0 => \"nol\".to_string(),"), "{rust}");
    assert!(rust.contains("x if x > 0 => {"), "{rust}");
    assert!(rust.contains("_ => \"negatif\".to_string(),"), "{rust}");
    check_rust(&rust).unwrap();

    let luars = rust_to_luars(&rust).unwrap();
    assert!(luars.contains("match n do"), "{luars}");
    check_luars(&luars).unwrap();
}

#[test]
fn invalid_luars_reports_diagnostic() {
    let src = "\
function main()
    let x = 1
end
";
    let err = luars_to_rust(src).unwrap_err();
    assert!(err.message.contains("gunakan 'local'"), "{err}");
    assert!(err.help.as_deref().unwrap_or("").contains("local x = 10"));
    assert_eq!(err.line, Some(2));
    assert_eq!(err.col, Some(5));
    let rendered = err.render(src, "contoh.luars");
    assert!(rendered.contains("--> contoh.luars:2:5"), "{rendered}");
    assert!(rendered.contains("^"), "{rendered}");
    assert!(check_luars(src).is_err());
}

#[test]
fn missing_end_reports_start_line() {
    let src = "\
function main()
    local x = 1
";
    let err = check_luars(src).unwrap_err();
    assert!(err.message.contains("diharapkan 'end'"), "{err}");
    assert!(err.message.contains("baris 1"), "{err}");
    assert!(err.help.as_deref().unwrap_or("").contains("end"));
}

#[test]
fn unknown_luars_block_keyword_is_rejected() {
    let src = "\
function main()
    until true
end
";
    let err = luars_to_rust(src).unwrap_err();
    assert!(err.message.contains("until"), "{err}");
    assert_eq!(err.line, Some(2));
}

#[test]
fn invalid_expression_inside_luars_fails_generated_rust_validation() {
    let src = "\
function main()
    local x = 1 +
end
";
    assert!(luars_to_rust(src).is_err());
}

#[test]
fn invalid_expression_type_annotation_caught_by_syn() {
    let src = "\
function main()
    local x: Vec< = vec![]
end
";
    let err = luars_to_rust(src).unwrap_err();
    assert!(
        err.message.contains("bukan Rust yang valid"),
        "pesan tak terduga: {err}"
    );
}

#[test]
fn invalid_rust_reports_diagnostic() {
    let src = "fn main( {\n    let x = 1;\n}\n";
    let err = check_rust(src).unwrap_err();
    assert!(err.message.contains("sintaks Rust tidak valid"), "{err}");
    assert!(err.line.is_some());
    assert!(err.help.is_some());

    let err = rust_to_luars(src).unwrap_err();
    assert!(err.message.contains("sintaks Rust tidak valid"), "{err}");
}

#[test]
fn rust_comments_and_doc_comments_preserved() {
    let src = r#"//! Dokumentasi modul
// komentar biasa di atas fungsi
/* komentar blok
   dua baris */
/// Dokumentasi fungsi
pub fn hitung(x: i32) -> i32 {
    // komentar di dalam fungsi
    let y = x + 1; // inline komentar
    y
}

pub struct Titik {
    // koordinat x
    pub x: i32,
    pub y: i32, // koordinat y
}
"#;
    let luars = rust_to_luars(src).unwrap();
    assert!(luars.contains("//! Dokumentasi modul"), "{luars}");
    assert!(luars.contains("-- komentar biasa di atas fungsi"), "{luars}");
    assert!(luars.contains("--[[ komentar blok"), "{luars}");
    assert!(luars.contains("/// Dokumentasi fungsi"), "{luars}");
    assert!(luars.contains("-- komentar di dalam fungsi"), "{luars}");
    assert!(luars.contains("-- inline komentar"), "{luars}");
    assert!(luars.contains("-- koordinat x"), "{luars}");
    assert!(luars.contains("-- koordinat y"), "{luars}");
    assert!(!luars.contains("#[doc ="), "{luars}");

    let rust = luars_to_rust(&luars).unwrap();
    assert!(rust.contains("//! Dokumentasi modul"), "{rust}");
    assert!(rust.contains("/// Dokumentasi fungsi"), "{rust}");
    assert!(rust.contains("// komentar biasa di atas fungsi"), "{rust}");
    assert!(rust.contains("/* komentar blok"), "{rust}");
}

#[test]
fn formerly_unsupported_rust_constructs_round_trip() {
    let src = r#"
macro_rules! halo {
    () => {
        "hai"
    };
}

extern "C" {
    fn libc_printf(fmt: *const u8, ...) -> i32;
}

pub unsafe fn bahaya(p: *const i32) -> i32 {
    *p
}

pub extern "C" fn keluar() -> i32 {
    42
}

pub unsafe trait Penanda {}

pub struct Data;
unsafe impl Penanda for Data {}

pub union Nilai {
    pub i: i32,
    pub f: f32,
}

pub fn uji_label_dan_let_else(opt: Option<i32>) -> i32 {
    let Some(v) = opt else {
        return 0;
    };
    let mut hasil = 0;
    'outer: loop {
        hasil += v;
        'inner: while hasil < 10 {
            hasil += 1;
            if hasil > 5 {
                break 'outer;
            }
        }
        break 'outer;
    }
    'for_lbl: for i in 0..3 {
        if i == 1 {
            continue 'for_lbl;
        }
        hasil += i;
    }
    'blk: {
        hasil += 1;
        break 'blk;
    }
    let _s = halo!();
    unsafe {
        let _ = libc_printf;
    }
    hasil
}
"#;
    let luars = rust_to_luars(src).unwrap();
    for needle in [
        "macro_rules! halo",
        "extern \"C\"",
        "pub unsafe function bahaya",
        "pub extern \"C\" function keluar",
        "pub unsafe trait Penanda",
        "unsafe impl Penanda for Data",
        "pub union Nilai",
        "local Some(v) = opt else",
        "'outer: loop do",
        "'inner: while hasil < 10 do",
        "'for_lbl: for i in 0..3 do",
        "'blk: do",
        "unsafe do",
    ] {
        assert!(luars.contains(needle), "tidak ditemukan `{needle}` di:\n{luars}");
    }
    let rust = luars_to_rust(&luars).unwrap();
    assert!(rust.contains("unsafe fn bahaya"), "{rust}");
    assert!(rust.contains("extern \"C\" fn keluar"), "{rust}");
    assert!(rust.contains("macro_rules! halo"), "{rust}");
    assert!(rust.contains("'outer: loop {"), "{rust}");
}

#[test]
fn type_and_borrow_errors_are_caught_by_rustc() {
    let type_err = "\
function main()
    local x: i32 = \"bukan angka\"
    println!(\"{}\", x)
end
";
    let err = luars_to_rust(type_err).unwrap_err();
    assert!(err.message.contains("error[E0308]"), "{err}");

    let borrow_err = "\
function main()
    local s = String::from(\"hai\")
    local t = s
    println!(\"{} {}\", s, t)
end
";
    let err = check_luars(borrow_err).unwrap_err();
    assert!(err.message.contains("error[E0382]"), "{err}");

    let rs_type_err = "fn main() { let x: i32 = \"abc\"; }\n";
    let err = check_rust(rs_type_err).unwrap_err();
    assert!(err.message.contains("error[E0308]"), "{err}");
    assert_eq!(err.line, Some(1));
}

#[test]
fn cli_syntax_only_skips_type_checking() {
    let dir = temp_dir("cli-syntax-only");
    let input = dir.join("tipe_salah.luars");
    fs::write(
        &input,
        "function main()\n    local x: i32 = \"bukan angka\"\nend\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["check", "--syntax-only", input.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    let out = Command::new(bin())
        .args(["check", input.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rust_to_luars_rejects_rust_with_lua_only_syntax() {
    let src = "function main()\n    local x = 1\nend\n";
    assert!(check_rust(src).is_err());
    assert!(rust_to_luars(src).is_err());
}

#[test]
fn cli_to_rs_and_to_luars_round_trip_files() {
    let dir = temp_dir("cli-convert");
    let input = dir.join("program.luars");
    let hello = include_str!("../examples/hello.luars");
    fs::write(&input, hello).unwrap();

    let out = Command::new(bin())
        .args(["to-rs", input.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let rs_path = dir.join("program.rs");
    assert!(rs_path.exists());
    let rust = fs::read_to_string(&rs_path).unwrap();
    assert_eq!(rust, luars_to_rust(hello).unwrap());

    let check = Command::new(bin())
        .args(["check", rs_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(check.status.success(), "stderr: {}", String::from_utf8_lossy(&check.stderr));
    let stdout = String::from_utf8_lossy(&check.stdout);
    assert!(stdout.contains("OK"), "{stdout}");

    let back_path = dir.join("balik.luars");
    let back = Command::new(bin())
        .args([
            "to-luars",
            rs_path.to_str().unwrap(),
            "-o",
            back_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(back.status.success(), "stderr: {}", String::from_utf8_lossy(&back.stderr));
    let round = fs::read_to_string(&back_path).unwrap();
    assert!(round.contains("function main()"), "{round}");
    check_luars(&round).unwrap();

    let stdout_rs = Command::new(bin())
        .args(["build", input.to_str().unwrap(), "-o", "-"])
        .output()
        .unwrap();
    assert!(stdout_rs.status.success());
    assert_eq!(String::from_utf8_lossy(&stdout_rs.stdout), rust);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_check_reports_diagnostics_and_exit_codes() {
    let dir = temp_dir("cli-errors");
    let bad = dir.join("rusak.luars");
    fs::write(&bad, "function main()\n    let x = 1\nend\n").unwrap();

    let out = Command::new(bin())
        .args(["check", bad.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("error:"), "{stderr}");
    assert!(stderr.contains("rusak.luars:2:5"), "{stderr}");
    assert!(stderr.contains("help:"), "{stderr}");

    let missing = dir.join("tidak_ada.luars");
    let out = Command::new(bin())
        .args(["check", missing.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));

    let wrong_ext = dir.join("catatan.txt");
    fs::write(&wrong_ext, "apa saja").unwrap();
    let out = Command::new(bin())
        .args(["check", wrong_ext.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains(".luars, .lua, atau .rs"));

    let out = Command::new(bin()).args(["perintah-aneh"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_to_rs_writes_selected_output_file() {
    let dir = temp_dir("cli-output");
    let input = dir.join("masukan.luars");
    let output = dir.join("nested").join("keluaran.rs");
    fs::write(
        &input,
        "function main()\n    println!(\"hai\")\nend\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args([
            "to-rs",
            input.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert!(output.exists());
    assert!(fs::read_to_string(&output).unwrap().contains("fn main()"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_run_executes_transpiled_program() {
    let dir = temp_dir("cli-run");
    let input = dir.join("halo.luars");
    fs::write(
        &input,
        "function main()\n    println!(\"halo dari luarust\")\nend\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["run", input.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "halo dari luarust");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lua_script_guessing_game_converts_and_type_checks() {
    let src = r#"-- Mengatur seed acak berdasarkan waktu saat ini agar angka selalu berbeda
math.randomseed(os.time())

-- Menghasilkan angka acak dari 1 sampai 100
local angka_rahasia = math.random(1, 100)
local tebakan = nil
local percobaan = 0

print("=== GAME TEBAK ANGKA (1 - 100) ===")

while tebakan ~= angka_rahasia do
    io.write("Masukkan tebakanmu: ")
    local input = io.read()
    tebakan = tonumber(input)

    -- Validasi jika input bukan angka
    if not tebakan then
        print("Input tidak valid! Harap masukkan angka.")
    else
        percobaan = percobaan + 1

        if tebakan < angka_rahasia then
            print("Terlalu rendah! Coba lagi.")
        elseif tebakan > angka_rahasia then
            print("Terlalu tinggi! Coba lagi.")
        else
            print("\nSelamat! Kamu berhasil menebak angka " .. angka_rahasia .. " dalam " .. percobaan .. " percobaan.")
        end
    end
end
"#;
    let rust = luars_to_rust(src).unwrap();
    assert!(rust.contains("fn main() {"), "{rust}");
    assert!(rust.contains("mod __lua {"), "{rust}");
    assert!(rust.contains("let mut tebakan = __lua::LuaVal::Nil;"), "{rust}");
    assert!(rust.contains("let mut percobaan = 0;"), "{rust}");
    check_luars(src).unwrap();
}

#[test]
fn cli_direct_file_arg_auto_detects_conversion() {
    let dir = temp_dir("cli-direct");
    let luars_path = dir.join("program.luars");
    fs::write(&luars_path, "print(\"halo langsung\")\n").unwrap();

    let out = Command::new(bin())
        .arg(luars_path.to_str().unwrap())
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let rs_path = dir.join("program.rs");
    assert!(rs_path.exists());
    let rust = fs::read_to_string(&rs_path).unwrap();
    assert!(rust.contains("println!"), "{rust}");

    let back_path = dir.join("balik.luars");
    let out = Command::new(bin())
        .args([rs_path.to_str().unwrap(), "-o", back_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert!(back_path.exists());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn pure_lua_and_rust_only_syntax_work() {
    let src = r#"
local function tambah(a: i64, b: i64) -> i64
    return a + b
end

local a, b = 1, 2
a, b = b, a
assert(a == 2 and b == 1, "swap gagal")

local mut total = 0
for i = 10, 1, -3 do
    total = total + i
end
assert(total == 22)

local mut n = 0
repeat
    n = n + 1
until n >= 3
assert(n == 3)

local s = "halo"
assert(#s == 4)
assert(string.upper(s) == "HALO")
assert(string.len(s) == 4)
assert(math.min(3, 7) == 3)
assert(math.max(3, 7) == 7)
assert(math.pow(2, 3) == 8.0)

local opt: Option<i64> = Some(tambah(a, b))
if local Some(v) = opt then
    assert(v == 3)
end

const do
    local _c: i64 = 42
end
"#;
    let rust = luars_to_rust(src).unwrap();
    assert!(rust.contains("fn tambah(a: i64, b: i64) -> i64"), "{rust}");
    assert!(rust.contains("let (mut a, mut b) = (1, 2);"), "{rust}");
    assert!(rust.contains("(a, b) = (b, a);"), "{rust}");
    assert!(rust.contains("if let Some(v) = opt {"), "{rust}");
    assert!(rust.contains("const {"), "{rust}");
    check_luars(src).unwrap();
}

#[test]
fn cli_runs_and_converts_lua_inside_rs_file() {
    let dir = temp_dir("cli-lua-in-rs");
    let lua_rs = dir.join("script_lua.rs");
    fs::write(
        &lua_rs,
        "local pesan = \"halo dari rs ala lua\"\nprint(string.upper(pesan))\n",
    )
    .unwrap();

    let run = Command::new(bin())
        .args(["run", lua_rs.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(run.status.success(), "stderr: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "HALO DARI RS ALA LUA"
    );

    let conv = Command::new(bin())
        .arg(lua_rs.to_str().unwrap())
        .output()
        .unwrap();
    assert!(conv.status.success(), "stderr: {}", String::from_utf8_lossy(&conv.stderr));
    let out_rs = dir.join("script_lua_rust.rs");
    assert!(out_rs.exists());
    let rust = fs::read_to_string(&out_rs).unwrap();
    assert!(rust.contains("fn main() {"), "{rust}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rust_stdlib_functions_in_luars_compile_and_run() {
    let dir = temp_dir("rust-stdlib");
    let script_path = dir.join("stdlib.luars");
    let target_file = dir.join("uji.txt").display().to_string().replace('\\', "/");
    let src = format!(
        r#"
local path = "{target_file}"
fs.write(path, "halo rust")
assert(fs.exists(path))
assert(fs.is_file(path))
assert(fs.read(path) == "halo rust")
fs.append(path, "!")
assert(fs.read(path) == "halo rust!")
fs.remove(path)
assert(not fs.exists(path))

local os_name = env.os()
local arch_name = env.arch()
local cwd = env.cwd()
assert(not os_name.is_empty())
assert(not arch_name.is_empty())
assert(not cwd.is_empty())

local cpus = thread.cpus()
assert(cpus >= 1)
thread.sleep(1)

local t1 = time.now_ms()
assert(t1 > 0)

local pid = proc.pid()
assert(pid > 0)

local n: i64 = 123
assert(mem.size_of(n) == 8)

eprint("stderr ok")
print("STDLIB_OK")
"#
    );
    fs::write(&script_path, &src).unwrap();

    let out = Command::new(bin())
        .args(["run", script_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "STDLIB_OK");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn dynamic_lua_tables_functions_and_stdlib_compile_and_run() {
    let dir = temp_dir("dynamic-lua");
    let script_path = dir.join("dynamic.lua");
    let src = r#"
function faktorial(n)
    if n <= 1 then
        return 1
    end
    return n * faktorial(n - 1)
end

assert(faktorial(5) == 120)

local nums = { 30, 10, 20 }
table.insert(nums, 40)
assert(#nums == 4)
local last = table.remove(nums)
assert(last == 40)
table.sort(nums, function(a, b) return a > b end)
assert(table.concat(nums, ",") == "30,20,10")

local sum = 0
for i, v in ipairs(nums) do
    sum = sum + v
end
assert(sum == 60)

local obj = { nama = 'Budi', skor = 90 }
obj["baru"] = 5
assert(obj.nama == "Budi")
assert(obj.baru == 5)

local keys = 0
for k, v in pairs(obj) do
    keys = keys + 1
end
assert(keys == 3)

local s = string.format('halo %s #%d', 'dunia', 7)
assert(s == "halo dunia #7")
assert(string.sub('abcdef', 2, 4) == "bcd")
assert(string.find('halo dunia', 'dunia') == 6)
assert(string.gsub('a-b-c', '-', '_') == "a_b_c")

local def = nil or 'default'
assert(def == "default")
assert(type(def) == "string")
assert(type(nums) == "table")

local ok = pcall(function() error("boom") end)
assert(ok == false)

local v = 10
v = "sekarang string"
assert(type(v) == "string")

function obj:sapa(who)
    return self.nama .. ' -> ' .. who
end
assert(obj:sapa('Rust') == "Budi -> Rust")

print("DYNAMIC_LUA_OK")
"#;
    fs::write(&script_path, src).unwrap();

    let rust = luars_to_rust(src).unwrap();
    assert!(rust.contains("enum LuaVal"), "{rust}");

    let out = Command::new(bin())
        .args(["run", script_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "DYNAMIC_LUA_OK");
    let _ = fs::remove_dir_all(&dir);
}

#[allow(dead_code)]
fn _paths_exist(paths: &[&Path]) {
    let _ = paths;
}
