// Text: splits lines into words and parses each one as a number.
use std::num::ParseIntError;

fn sum(line: &str) -> Result<i64, ParseIntError> {
    let mut total = 0;
    for word in line.split_whitespace() {
        total += word.parse::<i64>()?;
    }
    Ok(total)
}

fn main() {
    let lines = vec![
        "4 8 15 16 23 42 108 1024 -7 99",
        "3 1 4 1 5 9 2 6 5 35",
        "1000000 -250000 12 7 88 -3 41 60 71 5",
    ];
    let mut total = 0;
    for _ in 0..200000 {
        for line in &lines {
            match sum(line) {
                Ok(n) => total += n,
                Err(e) => println!("{e}"),
            }
        }
    }
    println!("{total}");
}
