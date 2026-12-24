// Floating point: escape times over a grid of the Mandelbrot set.
fn escape(cr: f64, ci: f64, limit: i64) -> i64 {
    let mut x = 0.0;
    let mut y = 0.0;
    let mut i = 0;
    while i < limit && x * x + y * y <= 4.0 {
        let t = x * x - y * y + cr;
        y = 2.0 * x * y + ci;
        x = t;
        i += 1;
    }
    i
}

fn main() {
    let n = 700;
    let mut total = 0;
    for row in 0..n {
        for col in 0..n {
            let cr = 3.0 * col as f64 / n as f64 - 2.0;
            let ci = 2.0 * row as f64 / n as f64 - 1.0;
            total += escape(cr, ci, 400);
        }
    }
    println!("{total}");
}
