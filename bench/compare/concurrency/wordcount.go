// Word count: `examples/wordcount` written the same way in Go. It reads the
// path of a file on standard input, reads the file once, splits it into
// words and hands batches of 32,768 positions to four goroutines, each with
// a map of its own. A fifth goroutine counts the lines. The maps are merged
// at the end, and it prints exactly what the Ferro program prints.
package main

import (
	"bufio"
	"fmt"
	"os"
	"sort"
	"strings"
)

// The letters, digits and apostrophes of `word`, in lower case. Like
// Ferro's `to_lower`, only ASCII letters change case.
func normalize(word string) string {
	var out strings.Builder
	for _, c := range word {
		if c >= 'A' && c <= 'Z' {
			c += 'a' - 'A'
		}
		if (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '\'' {
			out.WriteRune(c)
		}
	}
	return out.String()
}

func countLines(text string) int {
	n := 0
	atStart := true
	for _, c := range text {
		if atStart {
			n++
		}
		atStart = c == '\n'
	}
	return n
}

type counted struct {
	uses  map[string]int
	words int
}

type span struct{ from, to int }

func main() {
	fmt.Fprintln(os.Stderr, "file to count (press Enter for examples/wordfreq.txt):")
	path := "examples/wordfreq.txt"
	in := bufio.NewReader(os.Stdin)
	if line, err := in.ReadString('\n'); err == nil || line != "" {
		if t := strings.TrimSpace(line); t != "" {
			path = t
		}
	}
	data, err := os.ReadFile(path)
	if err != nil {
		fmt.Fprintln(os.Stderr, "error:", err)
		return
	}
	text := string(data)

	const workers = 4
	const batchSize = 32768
	lines := make(chan int, 1)
	go func() { lines <- countLines(text) }()

	all := strings.Fields(text)
	spans := make(chan span, workers*2)
	results := make(chan counted)
	for range workers {
		go func() {
			c := counted{uses: map[string]int{}}
			for s := range spans {
				for _, w := range all[s.from:s.to] {
					if word := normalize(w); word != "" {
						c.words++
						c.uses[word]++
					}
				}
			}
			results <- c
		}()
	}
	for from := 0; from < len(all); from += batchSize {
		spans <- span{from, min(from+batchSize, len(all))}
	}
	close(spans)

	uses := map[string]int{}
	words := 0
	for range workers {
		c := <-results
		for w, n := range c.uses {
			uses[w] += n
		}
		words += c.words
	}
	type entry struct {
		word string
		n    int
	}
	counts := make([]entry, 0, len(uses))
	for w, n := range uses {
		counts = append(counts, entry{w, n})
	}
	sort.Slice(counts, func(i, j int) bool {
		if counts[i].n != counts[j].n {
			return counts[i].n > counts[j].n
		}
		return counts[i].word < counts[j].word
	})

	out := bufio.NewWriter(os.Stdout)
	defer out.Flush()
	fmt.Fprintf(out, "%d lines, %d words, %d distinct\n", <-lines, words, len(counts))
	for i := 0; i < 5 && i < len(counts); i++ {
		fmt.Fprintf(out, "%d. %s %d %s\n", i+1, counts[i].word, counts[i].n, strings.Repeat("*", counts[i].n))
	}
	var once []string
	for _, e := range counts {
		if e.n == 1 {
			once = append(once, e.word)
		}
	}
	fmt.Fprintf(out, "once: %s\n", strings.Join(once, ", "))
	for _, w := range []string{"fox", "Fox", "cat"} {
		found := false
		for i, e := range counts {
			if e.word == w {
				fmt.Fprintf(out, "%q is number %d with %d\n", w, i+1, e.n)
				found = true
				break
			}
		}
		if !found {
			fmt.Fprintf(out, "%q not found\n", w)
		}
	}
}
