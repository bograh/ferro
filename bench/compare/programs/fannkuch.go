// Integers and indexing: the fannkuch pancake-flipping puzzle.
package main

import "fmt"

func flips(perm, scratch []int, n int) int {
	for i := range n {
		scratch[i] = perm[i]
	}
	count := 0
	for scratch[0] != 0 {
		lo, hi := 0, scratch[0]
		for lo < hi {
			t := scratch[lo]
			scratch[lo] = scratch[hi]
			scratch[hi] = t
			lo++
			hi--
		}
		count++
	}
	return count
}

func main() {
	n := 10
	var perm, scratch, counts []int
	for i := range n {
		perm = append(perm, i)
		scratch = append(scratch, 0)
		counts = append(counts, 0)
	}
	most, checksum, index := 0, 0, 0
	for {
		f := flips(perm, scratch, n)
		if f > most {
			most = f
		}
		if index%2 == 0 {
			checksum += f
		} else {
			checksum -= f
		}
		index++
		// The next permutation: rotate longer and longer prefixes.
		r := 1
		for r < n {
			first := perm[0]
			for i := range r {
				perm[i] = perm[i+1]
			}
			perm[r] = first
			counts[r]++
			if counts[r] <= r {
				break
			}
			counts[r] = 0
			r++
		}
		if r == n {
			break
		}
	}
	fmt.Println(checksum, most)
}
