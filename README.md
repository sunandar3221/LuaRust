# LuaRust

**Rust dengan sintaks ala Lua.** LuaRust adalah tool CLI dan library Rust untuk
mengubah file `.luars` menjadi Rust (`.rs`) dan sebaliknya, dua arah, dengan
validasi sintaks di setiap arah.

- `.luars` → `.rs`: source ala Lua ditokenisasi dan diparse, diterjemahkan ke
  Rust, lalu divalidasi sintaks (`syn::parse_file`) serta tipe & borrow
  (`rustc --edition=2021 --emit=metadata`). Gunakan `--syntax-only` untuk
  validasi sintaks saja.
  - **Mode Statis (Rust)**: untuk file bertipe Rust (`struct`, `enum`, `fn`
    bertipe, `match`, makro, dll.) — menghasilkan kode Rust idiomatis tanpa
    overhead.
  - **Mode Dinamis (Lua murni)**: otomatis aktif untuk skrip Lua dinamis
    (tabel `{...}`, fungsi tanpa tipe, `pairs`/`ipairs`, `table.*`, `string.*`,
    `pcall`, `type`, anonymous `function`, method `obj:m()`, string `'...'`) —
    menghasilkan `.rs` standalone tanpa dependency crate eksternal.
- `.rs` → `.luars`: source Rust diparse dengan `syn`, diterjemahkan ke sintaks
  ala Lua dengan komentar biasa dan doc comment dipertahankan, lalu divalidasi
  balik dengan memparse `.luars` dan menurunkan kembali ke Rust.
- Nama binary: `luarust`. Nama crate/library: `luarust`.

## Instalasi & build

Prasyarat: toolchain Rust stabil (edition 2021). `cargo run` / `rustc` ada di PATH.

```powershell
cargo build --release
.\target\release\luarust.exe --help

# jalankan pengujian
cargo test
```

Untuk memakai binary langsung setelah `cargo build` (tanpa `--release`):
`.\target\debug\luarust.exe`.

## Pemakaian CLI

```text
luarust <file.luars>                           Langsung ubah .luars -> .rs
luarust <file.rs>                              Langsung ubah .rs -> .luars
luarust                                        Menu interaktif (saat di terminal)

luarust to-rs <file.luars> [-o <file.rs>]      Ubah .luars menjadi .rs (alias: rs, build)
luarust to-luars <file.rs> [-o <file.luars>]   Ubah .rs menjadi .luars (alias: luars, lua, decompile)
luarust check <file.luars|file.rs>             Validasi sintaks, tipe, dan borrow (alias: c)
luarust run <file.luars> [-- <argumen>...]     Terjemahkan, kompilasi dengan rustc, lalu jalankan (alias: r)
```

- Tanpa `-o`, output ditulis di samping file sumber dengan ekstensi baru
  (`contoh.luars` → `contoh.rs`, `contoh.rs` → `contoh.luars`).
- `-o -` menulis hasil ke stdout (tanpa pesan `OK`).
- `check` memilih mode validasi dari ekstensi file (`.luars` atau `.rs`).
- `run` membutuhkan `rustc` di PATH; hasil kompilasi berupa program sementara
  dan dibersihkan setelah selesai.
- Kode keluar: `0` sukses, `1` kesalahan sintaks/diagnostik atau argumen,
  `2` kesalahan I/O.

Contoh:

```powershell
luarust to-rs examples/hello.luars
luarust to-rs examples/hello.luars -o -
luarust to-luars examples/fizzbuzz.rs -o hasil.luars
luarust check examples/fitur.luars
luarust check examples/fitur.rs
luarust run examples/hello.luars
luarust run examples/fizzbuzz.luars
```

Diagnostik ditampilkan mirip `rustc`, lengkap dengan lokasi dan saran:

```text
error: gunakan 'local' sebagai ganti 'let'
 --> rusak.luars:2:5
  |
2 |     let x = 1
  |     ^^^
help: contoh: local x = 10
```

## Sintaks `.luars`

Semua kode Rust yang tidak memakai konstruksi blok tetap ditulis seperti Rust
biasa (tipe, ekspresi, pola, makro, atribut). Bedanya, struktur blok dan
pernyataan memakai gaya Lua.

| Konsep | `.luars` | Rust hasil |
|---|---|---|
| fungsi | `function tambah(a: i64, b: i64) -> i64` … `end` | `fn tambah(a: i64, b: i64) -> i64 { … }` |
| fungsi trait | `function luas(&self) -> f64;` | `fn luas(&self) -> f64;` |
| variabel | `local x = 10` / `local mut x = 0` | `let x = 10;` / `let mut x = 0;` |
| kondisi | `if cond then` … `elseif cond then` … `else` … `end` | `if cond { … } else if cond { … } else { … }` |
| while | `while cond do` … `end` | `while cond { … }` |
| range angka | `for i = 1, 10 do` … `end` | `for i in 1..=10 { … }` |
| iterator | `for x in xs do` … `end` | `for x in xs { … }` |
| loop tanpa henti | `loop do` … `end` | `loop { … }` |
| blok | `do` … `end` | `{ … }` |
| match | `match x do` … `end` | `match x { … }` |
| operator | `and`, `or`, `not`, `~=` | `&&`, `\|\|`, `!`, `!=` |
| operator lain | `+`, `==`, `%`, `..=`, `+=`, dll. | sama seperti Rust |

Semicolon di akhir pernyataan opsional; baris baru memisahkan pernyataan.

### Item

- `struct Nama` + field per baris + `end` → `struct Nama { … }`
- `struct Pasangan(i64, i64);` → struct tuple
- `struct Kosong;` atau `struct Kosong` + `end` → struct unit
- `enum Warna` + varian per baris + `end`
- `impl Tipe` (atau `impl Tipe do`) … `end`
- `impl Trait for Tipe` … `end`
- `trait Nama` … `end` (isi boleh method tanpa badan dengan `;`)
- `mod util` … `end` dan `mod util;`
- `use`, `pub`, `const`, `static`, `type`, dan atribut `#[derive(...)]` ditulis
  seperti Rust biasa.
- Atribut dan visibilitas bisa digabung: `pub function`, `pub struct`,
  `pub(super) function`, `async function`, `const function`.

### Komentar

- `-- komentar` → `// komentar`
- `--[[ komentar blok ]]` (juga `--[=[ ... ]=]`) → `/* komentar blok */`
- `//` dan `/* ... */` juga diterima.

### Ekspresi Rust mentah

Ekspresi, tipe, dan pola Rust diteruskan apa adanya. Untuk ekspresi kontrol
alur bernilai (misalnya `match` atau `if` sebagai nilai), bungkus dengan tanda
kurung agar tetap satu ekspresi:

```lua
function main()
    local n = 7
    local label = (match n % 2 { 0 => "genap", _ => "ganjil" });
    local besar = (if n > 5 { true } else { false });
    println!("{} {}", label, besar)
end
```

## Fungsi Bawaan Khusus LuaRust (Fitur Rust)

Selain fungsi ala Lua (`print`, `tostring`, `tonumber`, `io.*`, `os.time`, `math.*`, `string.*`), `.luars` menyediakan fungsi bawaan berbasis Rust `std` yang tidak ada di Lua murni:

| Namespace | Fungsi |
|---|---|
| `fs.*` | `fs.read(path)`, `fs.write(path, isi)`, `fs.append(path, isi)`, `fs.exists(path)`, `fs.is_file(path)`, `fs.is_dir(path)`, `fs.mkdir(path)`, `fs.remove(path)`, `fs.copy(src, dst)`, `fs.list(dir)` |
| `thread.*` | `thread.sleep(ms)`, `thread.cpus()`, `thread.spawn(fn)` |
| `env.*` | `env.get(key)`, `env.get_or(key, def)`, `env.set(key, val)`, `env.args()`, `env.cwd()`, `env.os()`, `env.arch()` |
| `time.*` | `time.now_ms()`, `time.now_secs()`, `time.instant()`, `time.sleep(ms)` |
| `proc.*` | `proc.run(cmd)`, `proc.status(cmd)`, `proc.pid()`, `proc.exit(code)` |
| `net.*` | `net.tcp_connect(addr)`, `net.tcp_listen(addr)`, `net.http_get(host, path)` |
| `mem.*` | `mem.size_of(val)`, `mem.swap(a, b)`, `mem.drop(val)` |
| Global | `dbg(val)`, `eprint(...)`, `assert(cond, [msg])`, `error(msg)` |

## Contoh

`examples/hello.luars`:

```lua
-- Program pertama: halo dari LuaRust
function main()
    local nama = "LuaRust"
    local angka: i64 = 40 + 2
    println!("Halo, {}! {} + 2 = {}", nama, angka - 2, 2)
end
```

`examples/fizzbuzz.luars`:

```lua
function fizzbuzz(n: i64) -> String
    if n % 15 == 0 then
        return "FizzBuzz".to_string()
    elseif n % 3 == 0 then
        return "Fizz".to_string()
    elseif n % 5 == 0 then
        return "Buzz".to_string()
    else
        return n.to_string()
    end
end

function main()
    for i = 1, 15 do
        println!("{}", fizzbuzz(i))
    end
end
```

`examples/fitur.luars` memperagakan struct, enum, trait, impl, `match`, loop,
operator Lua, atribut, dan komentar blok. File `examples/fizzbuzz.rs` dan
`examples/fitur.rs` adalah hasil konversi keduanya dan bisa dipakai untuk mencoba
arah sebaliknya:

```powershell
luarust run examples/fitur.luars
luarust to-luars examples/fitur.rs -o fitur_dari_rust.luars
luarust run fitur_dari_rust.luars
```

## Sebagai library

```toml
[dependencies]
luarust = { path = "path/ke/LuaRust" }
```

```rust
use luarust::{check_luars, check_rust, luars_to_rust, rust_to_luars, LuaRustError};

fn main() -> Result<(), LuaRustError> {
    let luars = "function main()\n    println!(\"hai\")\nend\n";
    let rust = luars_to_rust(luars)?;
    assert!(rust.contains("fn main()"));
    check_rust(&rust)?;

    let kembali = rust_to_luars(&rust)?;
    check_luars(&kembali)?;
    Ok(())
}
```

API publik utama: `luars_to_rust`, `rust_to_luars`, `check_luars`, `check_rust`,
`parse_luars`, serta tipe `LuaRustError` / `Result`. Setiap kesalahan punya
`message`, `line`, `col`, `help`, dan `render(source, filename)`.

## Batasan

- Keyword Rust `let`/`fn` langsung serta `end`/`else`/`until` yang tidak
  berpasangan akan ditolak dengan pesan dan saran.
- Konversi `.rs` → `.luars` menjaga nilai kembalian fungsi: tail expression
  non-blok menjadi `return ...;`, sedangkan blok `if`/`match`/`loop` di ujung
  fungsi dipertahankan sebagai statement terakhir.
- `luarust run` memakai `rustc --edition=2021` dan hanya satu file
  (`.luars`, `.lua`, atau `.rs` — tanpa dependency crate eksternal).
