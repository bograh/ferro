// Integers and indexing: the fannkuch pancake-flipping puzzle.
fn flips(perm: &Vec<usize>, scratch: &mut Vec<usize>, n: usize) -> i64 {
    for i in 0..n {
        scratch[i] = perm[i];
    }
    let mut count = 0;
    while scratch[0] != 0 {
        let mut lo = 0;
        let mut hi = scratch[0];
        while lo < hi {
            let t = scratch[lo];
            scratch[lo] = scratch[hi];
            scratch[hi] = t;
            lo += 1;
            hi -= 1;
        }
        count += 1;
    }
    count
}

fn main() {
    let n = 10;
    let mut perm = Vec::new();
    let mut scratch = Vec::new();
    let mut counts = Vec::new();
    for i in 0..n {
        perm.push(i);
        scratch.push(0);
        counts.push(0);
    }
    let mut most = 0;
    let mut checksum = 0;
    let mut index = 0;
    loop {
        let f = flips(&perm, &mut scratch, n);
        if f > most {
            most = f;
        }
        if index % 2 == 0 {
            checksum += f;
        } else {
            checksum -= f;
        }
        index += 1;
        // The next permutation: rotate longer and longer prefixes.
        let mut r = 1;
        while r < n {
            let first = perm[0];
            for i in 0..r {
                perm[i] = perm[i + 1];
            }
            perm[r] = first;
            counts[r] += 1;
            if counts[r] <= r {
                break;
            }
            counts[r] = 0;
            r += 1;
        }
        if r == n {
            break;
        }
    }
    println!("{checksum} {most}");
}
