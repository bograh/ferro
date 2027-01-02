// Word count: `examples/wordcount` written the same way in Go. It reads the
// path of a file on standard input, reads the file once and cuts it at
// whitespace into one piece for each of four goroutines. Each splits its
// piece into words, counts them in a map of its own, and counts its
// newlines. The maps are merged at the end, and it prints exactly what the
// Ferro program prints.
package main

import (
	"bufio"
	"fmt"
	"os"
	"sort"
	"strings"
	"unicode"
	"unicode/utf8"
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

// The places where `text` is cut into `n` pieces of about the same size,
// each at a whitespace character.
func cuts(text string, n int) []int {
	at := []int{0}
	for k := 1; k < n; k++ {
		i := max(len(text)*k/n, at[len(at)-1])
		for i < len(text) && !utf8.RuneStart(text[i]) {
			i++
		}
		if w := strings.IndexFunc(text[i:], unicode.IsSpace); w >= 0 {
			i += w
		} else {
			i = len(text)
		}
		at = append(at, i)
	}
	return append(at, len(text))
}

type counted struct {
	uses  map[string]int
	words int
	lines int
}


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
	at := cuts(text, workers)
	results := make(chan counted)
	for k := range workers {
		piece := strings.Clone(text[at[k]:at[k+1]])
		go func() {
			c := counted{uses: map[string]int{}}
			for _, w := range strings.Fields(piece) {
				if word := normalize(w); word != "" {
					c.words++
					c.uses[word]++
				}
			}
			c.lines = strings.Count(piece, "\n")
			results <- c
		}()
	}
	lines := 0
	if text != "" && !strings.HasSuffix(text, "\n") {
		lines = 1
	}
	uses := map[string]int{}
	words := 0
	for range workers {
		c := <-results
		for w, n := range c.uses {
			uses[w] += n
		}
		words += c.words
		lines += c.lines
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
	fmt.Fprintf(out, "%d lines, %d words, %d distinct\n", lines, words, len(counts))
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
