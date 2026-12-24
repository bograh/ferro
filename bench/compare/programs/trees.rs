// Allocation: builds, walks and frees many small binary trees.
struct Tree {
    left: Option<Box<Tree>>,
    right: Option<Box<Tree>>,
}

fn build(depth: i64) -> Tree {
    if depth == 0 {
        return Tree {
            left: None,
            right: None,
        };
    }
    Tree {
        left: Some(Box::new(build(depth - 1))),
        right: Some(Box::new(build(depth - 1))),
    }
}

fn count(t: &Tree) -> i64 {
    let mut n = 1;
    if let Some(l) = &t.left {
        n += count(l);
    }
    if let Some(r) = &t.right {
        n += count(r);
    }
    n
}

fn main() {
    let keep = build(18);
    let mut total = 0;
    for _ in 0..2000 {
        let t = build(10);
        total += count(&t);
    }
    println!("{} {}", total, count(&keep));
}
