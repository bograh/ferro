// Word count: the program of Ferro's spec section 1. `main` reads lines
// from standard input and hands batches of 1,000 to four goroutines, which
// count the words; then it adds up their counts.
package main

import (
	"bufio"
	"fmt"
	"os"
	"strings"
)

func count(lines []string) int {
	n := 0
	for _, line := range lines {
		n += len(strings.Fields(line))
	}
	return n
}

func main() {
	ch := make(chan []string, 8)
	results := make(chan int)
	for range 4 {
		go func() {
			total := 0
			for batch := range ch {
				total += count(batch)
			}
			results <- total
		}()
	}

	in := bufio.NewScanner(os.Stdin)
	in.Buffer(make([]byte, 1<<20), 1<<30)
	lines := 0
	batch := make([]string, 0, 1000)
	for in.Scan() {
		lines++
		batch = append(batch, in.Text())
		if len(batch) == 1000 {
			ch <- batch
			batch = make([]string, 0, 1000)
		}
	}
	ch <- batch
	close(ch)

	words := 0
	for range 4 {
		words += <-results
	}
	fmt.Printf("%d lines, %d words\n", lines, words)
}
