// Contoh fitur LuaRust: struct, enum, trait, impl, match, loop
/*
    Komentar blok bergaya Lua juga didukung.
*/
#[derive(Debug, Clone)]
struct Titik {
    x: f64,
    y: f64,
}
struct Pasangan(i64, i64);
enum Arah {
    Utara,
    Selatan,
    Timur,
    Barat,
}
trait Bentuk {
    fn luas(&self) -> f64;
    fn nama(&self) -> String;
}
struct Lingkaran {
    r: f64,
}
impl Bentuk for Lingkaran {
    fn luas(&self) -> f64 {
        return 3.14 * self.r * self.r;
    }
    fn nama(&self) -> String {
        return "lingkaran".to_string();
    }
}
impl Lingkaran {
    fn new(r: f64) -> Lingkaran {
        return Lingkaran { r: r};
    }
}
fn arah_teks(a: Arah) -> String {
    match a {
        Arah::Utara => "utara".to_string(),
        Arah::Selatan => "selatan".to_string(),
        Arah::Timur => {
            let hasil = "ti".to_string();
            return hasil + "mur";
        }
        Arah::Barat => "barat".to_string(),
    }
}
fn main() {
    let t = Titik { x: 1.0, y: 2.0};
    println!("titik = {:?}, jumlah = {}", t, t.x + t.y);
    let p = Pasangan(3, 4);
    println!("pasangan = ({}, {})", p.0, p.1);
    let lingkaran = Lingkaran::new(2.0);
    println!("{} luas = {:.2}", lingkaran.nama(), lingkaran.luas());
    let mut i = 0;
    let mut total = 0;
    while i < 5 {
        i = i + 1;
        if i % 2 == 0 || i == 5 {
            total = total + i;
        }
    }
    println!("total = {}", total);
    for a in [Arah::Utara, Arah::Selatan, Arah::Timur, Arah::Barat] {
        println!("{}", arah_teks(a));
    }
    let mut hitung = 0;
    loop {
        hitung = hitung + 1;
        if !(hitung != 3) {
            break;
        }
    }
    println!("hitung = {}", hitung);
    for n in 1..=3 {
        println!("n = {}", n);
    }
}
