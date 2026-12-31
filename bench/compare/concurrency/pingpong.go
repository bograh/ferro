// Ping-pong: two goroutines pass a number back and forth over two
// unbuffered channels, a million round trips.
package main

import "fmt"

func pong(rx <-chan int, tx chan<- int, done chan<- struct{}) {
	for n := range rx {
		tx <- n + 1
	}
	close(done)
}

func main() {
	ping := make(chan int)
	pongc := make(chan int)
	done := make(chan struct{})
	go pong(ping, pongc, done)
	n := 0
	for range 1000000 {
		ping <- n
		n = <-pongc
	}
	close(ping)
	<-done
	fmt.Printf("%d round trips\n", n)
}
