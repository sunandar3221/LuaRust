// FizzBuzz dengan LuaRust
fn fizzbuzz(n: i64) -> String {
    if n % 15 == 0 {
        return "FizzBuzz".to_string();
    } else if n % 3 == 0 {
        return "Fizz".to_string();
    } else if n % 5 == 0 {
        return "Buzz".to_string();
    } else {
        return n.to_string();
    }
}
fn main() {
    for i in 1..=15 {
        println!("{}", fizzbuzz(i));
    }
}
