// Nested vectors: multiplies two square matrices of floats.
fn matrix(n: usize, seed: usize) -> Vec<Vec<f64>> {
    let mut m = Vec::new();
    for i in 0..n {
        let mut row = Vec::new();
        for j in 0..n {
            row.push(((i * seed + j) % 10) as f64);
        }
        m.push(row);
    }
    m
}

fn multiply(a: &Vec<Vec<f64>>, b: &Vec<Vec<f64>>, n: usize) -> Vec<Vec<f64>> {
    let mut c = Vec::new();
    for i in 0..n {
        let mut row = Vec::new();
        for j in 0..n {
            let mut sum = 0.0;
            for k in 0..n {
                sum += a[i][k] * b[k][j];
            }
            row.push(sum);
        }
        c.push(row);
    }
    c
}

fn main() {
    let n = 450;
    let a = matrix(n, 3);
    let b = matrix(n, 7);
    let c = multiply(&a, &b, n);
    let mut trace = 0.0;
    for i in 0..n {
        trace += c[i][i];
    }
    println!("{}", trace as i64);
}
