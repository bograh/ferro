// Pipeline: a chain of 1,000 goroutines, each adding one, joined by
// unbuffered channels. 10,000 values go through it, ten million hops.
package main

import "fmt"

func addOne(input <-chan int, out chan<- int) {
	for n := range input {
		out <- n + 1
	}
	close(out)
}

func main() {
	first := make(chan int)
	var input <-chan int = first
	for range 1000 {
		next := make(chan int)
		go addOne(input, next)
		input = next
	}
	go func() {
		for i := range 10000 {
			first <- i
		}
		close(first)
	}()
	count, sum := 0, 0
	for n := range input {
		count++
		sum += n
	}
	fmt.Printf("%d values, sum %d\n", count, sum)
}
