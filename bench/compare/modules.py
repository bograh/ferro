"""The same large program in Ferro, Go and Rust, for timing builds.

A program is COUNT copies of one module, with numbered names and constants
that differ from copy to copy, and a `main` that calls them all. A module has
a struct with methods, a sum type and a function that matches on it (an
interface and a type switch in Go), a vector of structs and a function that
can fail.
"""

from string import Template

FERRO = Template("""\
type Kind$k enum {
    Tool(weight: int)
    Food(calories: int, name: String)
    Empty
}

type Item$k struct {
    qty: int
    kind: Kind$k
}

impl Item$k {
    fn score(&self) -> int {
        let base = match &self.kind {
            Tool(w) => w * $a
            Food(c, name) => c + name.len()
            Empty => $b
        }
        base * self.qty
    }
}

fn check_$k(n: int) -> Result[int, String] {
    if n < 0 {
        return Err("negative")
    }
    Ok(n % $c)
}

fn total_$k(items: &Vec[Item$k]) -> Result[int, String] {
    var sum = 0
    for item in items {
        sum += check_$k(item.score())?
    }
    Ok(sum)
}

fn run_$k() -> int {
    var items: Vec[Item$k] = Vec.new()
    for i in 0..$d {
        items.push(Item$k { qty: i, kind: Kind$k.Tool(i + $a) })
        items.push(Item$k { qty: 2, kind: Kind$k.Food(i, "bread") })
    }
    items.push(Item$k { qty: 1, kind: Kind$k.Empty })
    match total_$k(&items) {
        Ok(n) => n
        Err(_) => 0
    }
}
""")

GO = Template("""\
type Kind$k interface{ kind$k() }

type Tool$k struct{ weight int }

type Food$k struct {
	calories int
	name     string
}

type Empty$k struct{}

func (Tool$k) kind$k()  {}
func (Food$k) kind$k()  {}
func (Empty$k) kind$k() {}

type Item$k struct {
	qty  int
	kind Kind$k
}

func (item *Item$k) score() int {
	base := 0
	switch k := item.kind.(type) {
	case Tool$k:
		base = k.weight * $a
	case Food$k:
		base = k.calories + len(k.name)
	case Empty$k:
		base = $b
	}
	return base * item.qty
}

func check$k(n int) (int, error) {
	if n < 0 {
		return 0, errors.New("negative")
	}
	return n % $c, nil
}

func total$k(items []Item$k) (int, error) {
	sum := 0
	for i := range items {
		n, err := check$k(items[i].score())
		if err != nil {
			return 0, err
		}
		sum += n
	}
	return sum, nil
}

func run$k() int {
	var items []Item$k
	for i := range $d {
		items = append(items, Item$k{qty: i, kind: Tool$k{i + $a}})
		items = append(items, Item$k{qty: 2, kind: Food$k{i, "bread"}})
	}
	items = append(items, Item$k{qty: 1, kind: Empty$k{}})
	n, err := total$k(items)
	if err != nil {
		return 0
	}
	return n
}
""")

RUST = Template("""\
enum Kind$k {
    Tool(i64),
    Food(i64, String),
    Empty,
}

struct Item$k {
    qty: i64,
    kind: Kind$k,
}

impl Item$k {
    fn score(&self) -> i64 {
        let base = match &self.kind {
            Kind$k::Tool(w) => w * $a,
            Kind$k::Food(c, name) => c + name.len() as i64,
            Kind$k::Empty => $b,
        };
        base * self.qty
    }
}

fn check_$k(n: i64) -> Result<i64, String> {
    if n < 0 {
        return Err("negative".to_string());
    }
    Ok(n % $c)
}

fn total_$k(items: &Vec<Item$k>) -> Result<i64, String> {
    let mut sum = 0;
    for item in items {
        sum += check_$k(item.score())?;
    }
    Ok(sum)
}

fn run_$k() -> i64 {
    let mut items = Vec::new();
    for i in 0..$d {
        items.push(Item$k { qty: i, kind: Kind$k::Tool(i + $a) });
        items.push(Item$k { qty: 2, kind: Kind$k::Food(i, "bread".to_string()) });
    }
    items.push(Item$k { qty: 1, kind: Kind$k::Empty });
    match total_$k(&items) {
        Ok(n) => n,
        Err(_) => 0,
    }
}
""")


def program(lang: str, count: int, nonce: int) -> str:
    """The program in `lang` ("ferro", "go" or "rust"). `nonce` is added to
    the printed result, so that no build can be answered from a cache."""
    template = {"ferro": FERRO, "go": GO, "rust": RUST}[lang]
    ks = range(1, count + 1)
    modules = [
        template.substitute(k=k, a=k % 7 + 2, b=k % 11 + 1, c=k % 89 + 11, d=k % 5 + 3)
        for k in ks
    ]
    if lang == "ferro":
        calls = "".join(f"    sum += run_{k}()\n" for k in ks)
        main = f'fn main() {{\n    var sum = {nonce}\n{calls}    println("{{}}", sum)\n}}\n'
        return "\n".join([*modules, main])
    if lang == "go":
        calls = "".join(f"\tsum += run{k}()\n" for k in ks)
        head = 'package main\n\nimport (\n\t"errors"\n\t"fmt"\n)\n'
        main = f"func main() {{\n\tsum := {nonce}\n{calls}\tfmt.Println(sum)\n}}\n"
        return "\n".join([head, *modules, main])
    calls = "".join(f"    sum += run_{k}();\n" for k in ks)
    main = f'fn main() {{\n    let mut sum = {nonce};\n{calls}    println!("{{sum}}");\n}}\n'
    return "\n".join([*modules, main])
