// Floating point: escape times over a grid of the Mandelbrot set.
package main

import "fmt"

func escape(cr, ci float64, limit int) int {
	x, y := 0.0, 0.0
	i := 0
	for i < limit && x*x+y*y <= 4.0 {
		t := x*x - y*y + cr
		y = 2.0*x*y + ci
		x = t
		i++
	}
	return i
}

func main() {
	n := 700
	total := 0
	for row := range n {
		for col := range n {
			cr := 3.0*float64(col)/float64(n) - 2.0
			ci := 2.0*float64(row)/float64(n) - 1.0
			total += escape(cr, ci, 400)
		}
	}
	fmt.Println(total)
}
