// Text: splits lines into words and parses each one as a number.
package main

import (
	"fmt"
	"strconv"
	"strings"
)

func sum(line string) (int, error) {
	total := 0
	for _, word := range strings.Fields(line) {
		n, err := strconv.Atoi(word)
		if err != nil {
			return 0, err
		}
		total += n
	}
	return total, nil
}

func main() {
	lines := []string{
		"4 8 15 16 23 42 108 1024 -7 99",
		"3 1 4 1 5 9 2 6 5 35",
		"1000000 -250000 12 7 88 -3 41 60 71 5",
	}
	total := 0
	for range 200000 {
		for _, line := range lines {
			n, err := sum(line)
			if err != nil {
				fmt.Println(err)
			}
			total += n
		}
	}
	fmt.Println(total)
}
