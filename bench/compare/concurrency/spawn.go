// Spawn: 100,000 goroutines that each send one value and end. `main`
// starts them all, then receives every value.
package main

import (
	"fmt"
	"sync"
)

func main() {
	ch := make(chan int)
	var wg sync.WaitGroup
	for i := range 100000 {
		wg.Add(1)
		go func() {
			defer wg.Done()
			ch <- i
		}()
	}
	go func() {
		wg.Wait()
		close(ch)
	}()
	count, sum := 0, 0
	for v := range ch {
		count++
		sum += v
	}
	fmt.Printf("%d values, sum %d\n", count, sum)
}
