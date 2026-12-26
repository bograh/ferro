#!/usr/bin/env python3
"""Generates a large, realistic Ferro program for the compile-speed benchmark.

    python3 bench/gen.py [--lines N] [--generics] [-o PATH]

The program is built from modules of 100 to 150 lines each, repeated with
numbered names (`Item7`, `run_7`) until it has at least N lines (default
50 000). There are four kinds of module, used in turn, and each copy gets
its own constants, so no two modules are identical. Together they use
structs with methods, enums with data and `match`, `Vec` and `String`
operations, `Option` and `Result` with `?`, `for`, `while` and `loop`,
`&` and `&mut` parameters, `Box`, and moves with `.clone()`.

`--generics` adds a fifth kind, with generic types and functions that are
used with several types each. It is off by default, so that the timings of
the default program can be compared with those of earlier versions.

`main` calls every module's `run_N` and prints one checksum. The output
is deterministic: the same arguments always give the same file, and the
program passes `ferro check` without errors or warnings.
"""

import argparse
import random
import sys
from pathlib import Path
from string import Template

SEED = 5050
DEFAULT_LINES = 50_000
DEFAULT_OUT = Path(__file__).resolve().parent / "out" / "big.fe"

# An inventory: a struct holding a `Vec` of structs with an enum field,
# a linear search returning `Option`, and parsing with `Result` and `?`.
INVENTORY = Template("""\
// Module $k: an inventory of items.

type Kind$k enum {
    Tool(weight: int)
    Food(calories: int, label: String)
    Empty
}

type Item$k struct {
    name: String
    qty: int
    kind: Kind$k
}

impl Item$k {
    fn new(name: String, qty: int, kind: Kind$k) -> Item$k {
        Item$k { name: name, qty: qty, kind: kind }
    }

    // A score that looks at the kind through `&self`.
    fn score(&self) -> int {
        let base = match &self.kind {
            Kind$k.Tool(w) => w * $a,
            Kind$k.Food(c, label) => c + label.len(),
            Kind$k.Empty => $b,
        }
        base * self.qty + self.name.len()
    }

    fn restock(&mut self, n: int) {
        self.qty += n
    }
}

type Store$k struct {
    items: Vec[Item$k]
    log: String
}

impl Store$k {
    fn new() -> Store$k {
        Store$k { items: Vec.new(), log: String.new() }
    }

    fn add(&mut self, item: Item$k) {
        self.log += item.name.clone()
        self.log.push(';')
        self.items.push(item)
    }

    // The index of the first item called `name`.
    fn find(&self, name: &String) -> Option[int] {
        var i = 0
        while i < self.items.len() {
            if self.items[i].name == *name {
                return Some(i)
            }
            i += 1
        }
        None
    }

    fn total(&self) -> int {
        var sum = 0
        for item in &self.items {
            sum += item.score()
        }
        sum
    }
}

fn parse_qty$k(text: &String) -> Result[int, String] {
    let n = text.trim().parse_int()?
    if n < 0 {
        return Err("negative quantity")
    }
    Ok(n * $c)
}

// Adds each amount to every item; stops at the first bad amount.
fn restock_all$k(store: &mut Store$k, amounts: &Vec[String]) -> Result[int, String] {
    var added = 0
    for text in amounts {
        let n = parse_qty$k(text)?
        for item in &mut store.items {
            item.restock(n)
        }
        added += n
    }
    Ok(added)
}

fn lookup$k(store: &Store$k, name: &String) -> Option[int] {
    let i = store.find(name)?
    Some(store.items[i].qty)
}

fn run_$k() -> int {
    var store = Store$k.new()
    let first = Item$k.new("$w1", $d, Kind$k.Tool($e))
    let backup = first.clone()
    store.add(first)
    store.add(Item$k.new("$w2", $f, Kind$k.Food($g, "$w3")))
    store.add(Item$k.new("$w3", 1, Kind$k.Empty))
    let boxed = Box.new(backup)
    store.add(Box.into_inner(boxed))
    var check = store.total()
    match restock_all$k(&mut store, &vec["$h", " 2 "]) {
        Ok(n) => check += n,
        Err(e) => check += e.len(),
    }
    match restock_all$k(&mut store, &vec["1", "x$h"]) {
        Ok(n) => check += n,
        Err(e) => check += e.len(),
    }
    check += lookup$k(&store, &"$w2").unwrap_or(0)
    check += lookup$k(&store, &"$w4").unwrap_or($i)
    var countdown = $j
    loop {
        if countdown == 0 {
            break
        }
        check += countdown % 7
        countdown -= 1
    }
    check + store.log.len()
}
""")

# An arithmetic expression tree: a recursive enum through `Box`, a parser
# struct over `split_whitespace`, recursion through `&` and by value.
EXPR = Template("""\
// Module $k: prefix arithmetic expressions.

type Expr$k enum {
    Num(v: int)
    Add(l: Box[Expr$k], r: Box[Expr$k])
    Mul(l: Box[Expr$k], r: Box[Expr$k])
    Neg(e: Box[Expr$k])
}

fn eval$k(e: &Expr$k) -> int {
    match e {
        Expr$k.Num(v) => v,
        Expr$k.Add(l, r) => (eval$k(l) + eval$k(r)) % $m,
        Expr$k.Mul(l, r) => (eval$k(l) * eval$k(r)) % $m,
        Expr$k.Neg(x) => 0 - eval$k(x),
    }
}

fn size$k(e: &Expr$k) -> int {
    match e {
        Expr$k.Num(_) => 1,
        Expr$k.Add(l, r) | Expr$k.Mul(l, r) => size$k(l) + size$k(r) + 1,
        Expr$k.Neg(x) => size$k(x) + 1,
    }
}

// The leftmost number, negated under each `-` on the way down.
fn leftmost$k(e: &Expr$k) -> Option[int] {
    match e {
        Expr$k.Num(v) => Some(v),
        Expr$k.Add(l, _) | Expr$k.Mul(l, _) => leftmost$k(l),
        Expr$k.Neg(x) => {
            let v = leftmost$k(x)?
            Some(0 - v)
        }
    }
}

// Folds `- n` into a number; takes the tree and returns a new one.
fn fold$k(e: Expr$k) -> Expr$k {
    match e {
        Expr$k.Neg(x) => match Box.into_inner(x) {
            Expr$k.Num(v) => Expr$k.Num(0 - v),
            other => Expr$k.Neg(Box.new(fold$k(other))),
        },
        Expr$k.Add(l, r) => {
            let a = fold$k(Box.into_inner(l))
            let b = fold$k(Box.into_inner(r))
            Expr$k.Add(Box.new(a), Box.new(b))
        }
        Expr$k.Mul(l, r) => {
            let a = fold$k(Box.into_inner(l))
            let b = fold$k(Box.into_inner(r))
            Expr$k.Mul(Box.new(a), Box.new(b))
        }
        other => other,
    }
}

type Parser$k struct {
    words: Vec[String]
    pos: int
}

impl Parser$k {
    fn new(text: &String) -> Parser$k {
        Parser$k { words: text.split_whitespace(), pos: 0 }
    }

    fn next(&mut self) -> Option[String] {
        if self.pos >= self.words.len() {
            return None
        }
        self.pos += 1
        Some(self.words[self.pos - 1].clone())
    }

    // `+ a b`, `* a b`, `- a`, or a number.
    fn expr(&mut self) -> Result[Expr$k, String] {
        let word = match self.next() {
            Some(w) => w,
            None => return Err("unexpected end"),
        }
        if word == "+" || word == "*" {
            let l = self.expr()?
            let r = self.expr()?
            if word == "+" {
                return Ok(Expr$k.Add(Box.new(l), Box.new(r)))
            }
            return Ok(Expr$k.Mul(Box.new(l), Box.new(r)))
        }
        if word == "-" {
            let e = self.expr()?
            return Ok(Expr$k.Neg(Box.new(e)))
        }
        let v = word.parse_int()?
        Ok(Expr$k.Num(v))
    }
}

fn parse$k(text: &String) -> Result[Expr$k, String] {
    var p = Parser$k.new(text)
    p.expr()
}

fn run_$k() -> int {
    let texts = vec["+ $a * $b $c", "* - $d + $e $f", "- + $g", "+ $h $w1", "$i"]
    var check = 0
    var i = 0
    while i < texts.len() {
        match parse$k(&texts[i]) {
            Ok(e) => {
                let copy = e.clone()
                let folded = fold$k(e)
                check += eval$k(&folded) + eval$k(&copy) + size$k(&folded)
                check += leftmost$k(&copy).unwrap_or(0)
            }
            Err(msg) => check += msg.len(),
        }
        i += 1
    }
    var tree = Expr$k.Num($j)
    for n in 0..$n {
        tree = Expr$k.Add(Box.new(tree), Box.new(Expr$k.Num(n)))
    }
    check += eval$k(&tree) + size$k(&tree)
    var stack = vec[$a, $b, $c]
    loop {
        match stack.pop() {
            Some(v) => check += v,
            None => break,
        }
    }
    if check < 0 {
        check = 0 - check
    }
    check
}
""")

# A bank: accounts in a `Vec`, operations as an enum, `&mut self` methods
# that return `Result`, `?` to stop a transfer half way, and `Option`.
BANK = Template("""\
// Module $k: bank accounts and transfers.

type Account$k struct {
    owner: String
    balance: int
    history: Vec[int]
}

type Op$k enum {
    Deposit(amount: int)
    Withdraw(amount: int)
    Transfer(to: int, amount: int)
    Rename(owner: String)
}

impl Account$k {
    fn open(owner: String, balance: int) -> Account$k {
        Account$k { owner: owner, balance: balance, history: vec[balance] }
    }

    // Adds `amount` (which may be negative) unless the balance would go
    // below zero.
    fn apply(&mut self, amount: int) -> Result[int, String] {
        if self.balance + amount < 0 {
            return Err("insufficient funds for " + self.owner.clone())
        }
        self.balance += amount
        self.history.push(amount)
        Ok(self.balance)
    }

    fn largest(&self) -> Option[int] {
        if self.history.is_empty() {
            return None
        }
        var best = self.history[0]
        for h in &self.history {
            if *h > best {
                best = *h
            }
        }
        Some(best)
    }
}

type Bank$k struct {
    accounts: Vec[Account$k]
    failures: int
}

impl Bank$k {
    fn perform(&mut self, from: int, op: &Op$k) -> Result[int, String] {
        match op {
            Op$k.Deposit(a) => self.accounts[from].apply(a),
            Op$k.Withdraw(a) => self.accounts[from].apply(0 - a),
            Op$k.Transfer(to, a) => {
                self.accounts[from].apply(0 - a)?
                self.accounts[to].apply(a)
            }
            Op$k.Rename(name) => {
                self.accounts[from].owner = name.clone()
                Ok(0)
            }
        }
    }

    fn run_all(&mut self, ops: &Vec[(int, Op$k)]) -> int {
        var total = 0
        for entry in ops {
            match self.perform(entry.0, &entry.1) {
                Ok(b) => total += b,
                Err(e) => {
                    self.failures += 1
                    total += e.len()
                }
            }
        }
        total
    }
}

fn richest$k(bank: &Bank$k) -> Option[String] {
    var best: Option[int] = None
    var i = 0
    while i < bank.accounts.len() {
        let better = match best {
            None => true,
            Some(j) => bank.accounts[i].balance > bank.accounts[j].balance,
        }
        if better {
            best = Some(i)
        }
        i += 1
    }
    let j = best?
    Some(bank.accounts[j].owner.clone())
}

fn run_$k() -> int {
    var bank = Bank$k { accounts: Vec.new(), failures: 0 }
    bank.accounts.push(Account$k.open("$w1", $a))
    bank.accounts.push(Account$k.open("$w2", $b))
    let boxed = Box.new(Account$k.open("$w3", $c))
    bank.accounts.push(Box.into_inner(boxed))
    let ops = vec[
        (0, Op$k.Deposit($d)),
        (1, Op$k.Withdraw($e)),
        (2, Op$k.Transfer(0, $f)),
        (0, Op$k.Transfer(1, $g)),
        (1, Op$k.Rename("$w4")),
        (2, Op$k.Withdraw($h)),
    ]
    var check = bank.run_all(&ops)
    check += bank.failures * $i
    for acc in &bank.accounts {
        check += acc.largest().unwrap_or(0) + acc.history.len()
    }
    loop {
        match bank.accounts[0].apply(0 - $n) {
            Ok(_) => check += 1,
            Err(_) => break,
        }
    }
    match richest$k(&bank) {
        Some(name) => check += name.len(),
        None => check += 1,
    }
    check % $m
}
""")

# Word statistics: a `Vec[(String, int)]` with linear search, `chars`,
# `match` on chars with ranges, `std.mem.take` and `std.mem.swap`.
WORDS = Template("""\
// Module $k: word statistics.

type Class$k enum {
    Short
    Long(len: int)
    Numeric(value: int)
}

type Stats$k struct {
    counts: Vec[(String, int)]
    vowels: int
    digits: int
}

fn classify$k(word: &String) -> Class$k {
    match word.parse_int() {
        Ok(v) => return Class$k.Numeric(v),
        Err(_) => {}
    }
    if word.len() <= $a {
        Class$k.Short
    } else {
        Class$k.Long(word.len())
    }
}

impl Stats$k {
    fn new() -> Stats$k {
        Stats$k { counts: Vec.new(), vowels: 0, digits: 0 }
    }

    // Counts one use of `word`.
    fn add(&mut self, word: String) {
        for c in &word.chars() {
            match *c {
                'a' | 'e' | 'i' | 'o' | 'u' => self.vowels += 1,
                '0'..='9' => self.digits += 1,
                _ => {}
            }
        }
        for entry in &mut self.counts {
            if entry.0 == word {
                entry.1 += 1
                return
            }
        }
        self.counts.push((word, 1))
    }

    fn most_common(&self) -> Option[(String, int)] {
        if self.counts.is_empty() {
            return None
        }
        var best = 0
        for i in 1..self.counts.len() {
            if self.counts[i].1 > self.counts[best].1 {
                best = i
            }
        }
        Some(self.counts[best].clone())
    }
}

fn sum_numbers$k(words: &Vec[String]) -> Result[int, String] {
    var sum = 0
    for w in words {
        sum += w.parse_int()?
    }
    Ok(sum)
}

fn top_weight$k(stats: &Stats$k) -> Option[int] {
    let top = stats.most_common()?
    Some(top.0.len() * top.1)
}

fn score$k(words: &Vec[String]) -> int {
    var score = 0
    for w in words {
        score += match classify$k(w) {
            Class$k.Short => 1,
            Class$k.Long(n) => n * $b,
            Class$k.Numeric(v) => v % $c,
        }
    }
    score
}

fn shout$k(words: &mut Vec[String]) -> String {
    var out = String.new()
    for w in words {
        let taken = std.mem.take(w)
        out += taken.to_upper()
        out.push(' ')
        *w = taken
    }
    out.trim()
}

fn run_$k() -> int {
    let text = "$w1 $w2 $w3 $h $w1 $w4 $w2 $w1 $i"
    var words = text.split_whitespace()
    var stats = Stats$k.new()
    for w in &words {
        stats.add(w.clone())
    }
    var check = score$k(&words) + stats.vowels * $d + stats.digits
    check += top_weight$k(&stats).unwrap_or(0)
    match sum_numbers$k(&words) {
        Ok(n) => check += n % $c,
        Err(e) => check += e.len(),
    }
    check += sum_numbers$k(&vec["$h", "$i"]).unwrap_or(0)
    let first = Box.new(words[0].clone())
    check += Box.into_inner(first).len()
    var loud = shout$k(&mut words)
    var quiet = "$w4"
    std.mem.swap(&mut loud, &mut quiet)
    check += loud.len() + quiet.len() + words.len()
    var n = $e
    loop {
        if n == 1 {
            break
        }
        n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }
        check += 1
    }
    var i = 0
    while i < stats.counts.len() {
        check += stats.counts[i].1 * i
        i += 1
    }
    check
}
""")

# Generic code: a map and a tree with bounds on their `impl` blocks, and
# functions, each used with numbers, strings, tuples and vectors.
GENERIC = Template("""\
// Module $k: a generic map and a generic search tree.

type Entry$k[K, V] struct {
    key: K
    value: V
}

type Map$k[K, V] struct {
    entries: Vec[Entry$k[K, V]]
    misses: int
}

impl[K, V] Map$k[K, V] {
    fn new() -> Self {
        Self { entries: vec[], misses: 0 }
    }

    fn len(&self) -> int {
        self.entries.len()
    }
}

impl[K: Eq, V: Clone] Map$k[K, V] {
    fn find(&self, key: &K) -> Option[int] {
        for i in 0..self.entries.len() {
            if self.entries[i].key == *key {
                return Some(i)
            }
        }
        None
    }

    // Returns the value that `value` replaces.
    fn insert(&mut self, key: K, value: V) -> Option[V] {
        match self.find(&key) {
            Some(i) => Some(std.mem.replace(&mut self.entries[i].value, value)),
            None => {
                self.entries.push(Entry$k { key, value })
                None
            }
        }
    }

    fn get(&mut self, key: &K) -> Option[V] {
        if let Some(i) = self.find(key) {
            return Some(self.entries[i].value.clone())
        }
        self.misses += 1
        None
    }

    fn get_or(&mut self, key: &K, other: V) -> V {
        self.get(key).unwrap_or(other)
    }
}

type Tree$k[T] enum {
    Leaf
    Node(left: Box[Tree$k[T]], value: T, right: Box[Tree$k[T]])
}

impl[T: Ord] Tree$k[T] {
    fn insert(self, x: T) -> Self {
        match self {
            Leaf => Node(Box.new(Leaf), x, Box.new(Leaf)),
            Node(l, y, r) => {
                if x < y {
                    Node(Box.new(Box.into_inner(l).insert(x)), y, r)
                } else {
                    Node(l, y, Box.new(Box.into_inner(r).insert(x)))
                }
            }
        }
    }

    // Moves the values out, in order.
    fn drain(self, out: &mut Vec[T]) {
        if let Node(l, x, r) = self {
            Box.into_inner(l).drain(out)
            out.push(x)
            Box.into_inner(r).drain(out)
        }
    }
}

fn sorted$k[T: Ord](values: Vec[T]) -> Vec[T] {
    var values = values
    var tree = Tree$k[T].Leaf
    while let Some(v) = values.pop() {
        tree = tree.insert(v)
    }
    var out: Vec[T] = vec[]
    tree.drain(&mut out)
    out
}

fn largest$k[T: Ord + Copy](values: &Vec[T], start: T) -> T {
    var best = start
    for v in values {
        if *v > best {
            best = *v
        }
    }
    best
}

fn pair$k[A, B: Clone](a: A, b: &B) -> (A, B) {
    (a, b.clone())
}

fn run_$k() -> int {
    var counts: Map$k[String, int] = Map$k.new()
    for w in &"$w1 $w2 $w1 $w3 $w4 $w1".split_whitespace() {
        let n = counts.get_or(w, $a)
        counts.insert(w.clone(), n * $b % $m);
    }
    var check = counts.len() + counts.misses + counts.get_or(&"$w1", 0)

    var lists = Map$k[int, Vec[String]].new()
    for i in 0..$n {
        if let Some(old) = lists.insert(i % 3, vec["$w2", "$w3"]) {
            check += old.len()
        }
    }

    let numbers = sorted$k(vec[$c, $d, $e, $f, $g])
    for i in 0..numbers.len() {
        check += numbers[i] * (i + 1)
    }
    let letters = sorted$k("$w4".chars())
    check += largest$k(&letters, 'a').as_int() + largest$k(&numbers, $h)
    let (name, both) = pair$k("$w2", &pair$k($i, &$j))
    check += name.len() + both.0 + both.1
    check
}
""")

KINDS = [INVENTORY, EXPR, BANK, WORDS]

WORDS_POOL = [
    "anvil", "barley", "cedar", "dune", "ember", "fjord", "garnet", "harbor",
    "iris", "juniper", "kelp", "lantern", "meadow", "nectar", "orchid",
    "pebble", "quartz", "raven", "saffron", "thistle", "umber", "velvet",
    "willow", "yarrow", "zephyr",
]

MODULUS = 1_000_000_007


def module(k: int, rng: random.Random, kinds: list[Template]) -> str:
    """The source of module `k`, with constants drawn from `rng`."""
    words = rng.sample(WORDS_POOL, 4)
    values = {
        "k": k,
        "a": rng.randint(2, 9),
        "b": rng.randint(2, 40),
        "c": rng.randint(2, 30),
        "d": rng.randint(1, 50),
        "e": rng.randint(5, 60),
        "f": rng.randint(1, 50),
        "g": rng.randint(10, 500),
        "h": rng.randint(1, 99),
        "i": rng.randint(1, 999),
        "j": rng.randint(5, 40),
        "m": rng.choice([10007, 65521, 1000003]),
        "n": rng.randint(4, 12),
        "w1": words[0],
        "w2": words[1],
        "w3": words[2],
        "w4": words[3],
    }
    return kinds[k % len(kinds)].substitute(values)


def main_fn(count: int) -> str:
    lines = ["fn main() {", "    var sum = 0"]
    for k in range(count):
        lines.append(f"    sum = (sum + run_{k}()) % {MODULUS}")
    lines.append('    println("checksum {}", sum)')
    lines.append("}")
    return "\n".join(lines) + "\n"


def generate(target: int, generics: bool = False) -> str:
    """A program with at least `target` lines (and at least one module)."""
    kinds = KINDS + [GENERIC] if generics else KINDS
    rng = random.Random(SEED)
    header = (
        "// Generated by bench/gen.py: a benchmark program for `ferro check`.\n"
        "// Do not edit; run `python3 bench/gen.py` again instead.\n"
    )
    parts = [header]
    lines = header.count("\n")
    count = 0
    while count == 0 or lines + count + 4 < target:
        text = "\n" + module(count, rng, kinds)
        parts.append(text)
        lines += text.count("\n")
        count += 1
    parts.append("\n" + main_fn(count))
    return "".join(parts)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--lines", type=int, default=DEFAULT_LINES,
                        help=f"minimum number of lines (default {DEFAULT_LINES})")
    parser.add_argument("--generics", action="store_true",
                        help="add modules with generic types and functions")
    parser.add_argument("-o", dest="out", type=Path, default=DEFAULT_OUT,
                        help="output path (default bench/out/big.fe)")
    args = parser.parse_args()
    if args.lines < 1:
        parser.error("--lines must be at least 1")
    text = generate(args.lines, args.generics)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(text)
    print(f"wrote {args.out} ({text.count(chr(10))} lines)", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
