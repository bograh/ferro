"""The same large program in Ferro, Go, Rust, C and C++, for timing builds.

A program is COUNT copies of one module, with numbered names and constants
that differ from copy to copy, and a `main` that calls them all. A module has
a struct with methods, a sum type and a function that matches on it (an
interface and a type switch in Go, a tagged union in C, `std::variant` in
C++), a vector of structs and a function that can fail.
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


C = Template("""\
typedef enum { TOOL_$k, FOOD_$k, EMPTY_$k } Tag$k;

typedef struct {
    Tag$k tag;
    union {
        struct { int64_t weight; } tool;
        struct { int64_t calories; char *name; } food;
    } as;
} Kind$k;

typedef struct {
    int64_t qty;
    Kind$k kind;
} Item$k;

typedef struct {
    Item$k *data;
    size_t len;
    size_t cap;
} Items$k;

static void push_$k(Items$k *items, Item$k item) {
    if (items->len == items->cap) {
        items->cap = items->cap ? items->cap * 2 : 4;
        items->data = realloc(items->data, items->cap * sizeof *items->data);
        if (!items->data) abort();
    }
    items->data[items->len++] = item;
}

static void release_$k(Items$k *items) {
    for (size_t i = 0; i < items->len; i++) {
        if (items->data[i].kind.tag == FOOD_$k) free(items->data[i].kind.as.food.name);
    }
    free(items->data);
}

static int64_t score_$k(const Item$k *item) {
    int64_t base = 0;
    switch (item->kind.tag) {
    case TOOL_$k:
        base = item->kind.as.tool.weight * $a;
        break;
    case FOOD_$k:
        base = item->kind.as.food.calories + (int64_t)strlen(item->kind.as.food.name);
        break;
    case EMPTY_$k:
        base = $b;
        break;
    }
    return base * item->qty;
}

static bool check_$k(int64_t n, int64_t *out, const char **error) {
    if (n < 0) {
        *error = "negative";
        return false;
    }
    *out = n % $c;
    return true;
}

static bool total_$k(const Items$k *items, int64_t *out, const char **error) {
    int64_t sum = 0;
    for (size_t i = 0; i < items->len; i++) {
        int64_t n;
        if (!check_$k(score_$k(&items->data[i]), &n, error)) return false;
        sum += n;
    }
    *out = sum;
    return true;
}

static int64_t run_$k(void) {
    Items$k items = {0};
    for (int64_t i = 0; i < $d; i++) {
        push_$k(&items, (Item$k){i, {TOOL_$k, {.tool = {i + $a}}}});
        push_$k(&items, (Item$k){2, {FOOD_$k, {.food = {i, copy("bread")}}}});
    }
    push_$k(&items, (Item$k){1, {.tag = EMPTY_$k}});
    int64_t n;
    const char *error;
    if (!total_$k(&items, &n, &error)) n = 0;
    release_$k(&items);
    return n;
}
""")

C_HEAD = """\
#include <inttypes.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static char *copy(const char *s) {
    size_t size = strlen(s) + 1;
    char *p = malloc(size);
    if (!p) abort();
    return memcpy(p, s, size);
}
"""

CPP = Template("""\
struct Tool$k {
    int64_t weight;
};

struct Food$k {
    int64_t calories;
    std::string name;
};

struct Empty$k {};

using Kind$k = std::variant<Tool$k, Food$k, Empty$k>;

struct Item$k {
    int64_t qty;
    Kind$k kind;

    int64_t score() const {
        int64_t base = 0;
        if (auto *tool = std::get_if<Tool$k>(&kind)) {
            base = tool->weight * $a;
        } else if (auto *food = std::get_if<Food$k>(&kind)) {
            base = food->calories + int64_t(food->name.size());
        } else {
            base = $b;
        }
        return base * qty;
    }
};

static std::expected<int64_t, std::string> check_$k(int64_t n) {
    if (n < 0) {
        return std::unexpected("negative");
    }
    return n % $c;
}

static std::expected<int64_t, std::string> total_$k(const std::vector<Item$k> &items) {
    int64_t sum = 0;
    for (const Item$k &item : items) {
        auto n = check_$k(item.score());
        if (!n) {
            return std::unexpected(n.error());
        }
        sum += *n;
    }
    return sum;
}

static int64_t run_$k() {
    std::vector<Item$k> items;
    for (int64_t i = 0; i < $d; i++) {
        items.push_back({i, Tool$k{i + $a}});
        items.push_back({2, Food$k{i, "bread"}});
    }
    items.push_back({1, Empty$k{}});
    return total_$k(items).value_or(0);
}
""")

CPP_HEAD = """\
#include <cstdint>
#include <expected>
#include <iostream>
#include <string>
#include <variant>
#include <vector>
"""


def program(lang: str, count: int, nonce: int) -> str:
    """The program in `lang` ("ferro", "go", "rust", "c" or "cpp"). `nonce` is added to
    the printed result, so that no build can be answered from a cache."""
    template = {"ferro": FERRO, "go": GO, "rust": RUST, "c": C, "cpp": CPP}[lang]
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
    if lang == "c":
        main = f'int main(void) {{\n    int64_t sum = {nonce};\n{calls}    printf("%" PRId64 "\\n", sum);\n}}\n'
        return "\n".join([C_HEAD, *modules, main])
    if lang == "cpp":
        main = f"int main() {{\n    int64_t sum = {nonce};\n{calls}    std::cout << sum << '\\n';\n}}\n"
        return "\n".join([CPP_HEAD, *modules, main])
    main = f'fn main() {{\n    let mut sum = {nonce};\n{calls}    println!("{{sum}}");\n}}\n'
    return "\n".join([*modules, main])
