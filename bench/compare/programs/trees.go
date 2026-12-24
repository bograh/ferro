// Allocation: builds, walks and frees many small binary trees.
package main

import "fmt"

type Tree struct {
	left  *Tree
	right *Tree
}

func build(depth int) *Tree {
	if depth == 0 {
		return &Tree{}
	}
	return &Tree{left: build(depth - 1), right: build(depth - 1)}
}

func count(t *Tree) int {
	n := 1
	if t.left != nil {
		n += count(t.left)
	}
	if t.right != nil {
		n += count(t.right)
	}
	return n
}

func main() {
	keep := build(18)
	total := 0
	for range 2000 {
		t := build(10)
		total += count(t)
	}
	fmt.Println(total, count(keep))
}
