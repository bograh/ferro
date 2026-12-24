// Nested slices: multiplies two square matrices of floats.
package main

import "fmt"

func matrix(n, seed int) [][]float64 {
	var m [][]float64
	for i := range n {
		var row []float64
		for j := range n {
			row = append(row, float64((i*seed+j)%10))
		}
		m = append(m, row)
	}
	return m
}

func multiply(a, b [][]float64, n int) [][]float64 {
	var c [][]float64
	for i := range n {
		var row []float64
		for j := range n {
			sum := 0.0
			for k := range n {
				sum += a[i][k] * b[k][j]
			}
			row = append(row, sum)
		}
		c = append(c, row)
	}
	return c
}

func main() {
	n := 450
	a := matrix(n, 3)
	b := matrix(n, 7)
	c := multiply(a, b, n)
	trace := 0.0
	for i := range n {
		trace += c[i][i]
	}
	fmt.Println(int(trace))
}
