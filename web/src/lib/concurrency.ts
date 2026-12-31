// The numbers `bench/compare/concurrency.py` recorded: goroutines and
// channels, Ferro against Go.
import data from '../data/concurrency.json';
import type { Timing } from './benchmarks';

const PROGRAMS: Record<string, { title: string; about: string }> = {
  spawn: { title: 'Starting goroutines', about: '100,000 that each send one value and end' },
  pingpong: { title: 'Channel round trip', about: 'Two goroutines, a million round trips' },
  pipeline: { title: 'Pipeline', about: '1,000 goroutines in a chain, ten million hops' },
  wordcount: { title: 'Parallel word count', about: 'examples/wordcount on 100 MB of text, four goroutines' },
};

export const concurrencyRows: ({
  name: string;
  title: string;
  about: string;
  ratio: number;
  ferro: Timing & { peak_mb: number | null };
  go: Timing & { peak_mb: number | null };
})[] = data.programs.map((p) => ({ ...PROGRAMS[p.name]!, ...p }));

export { data as concurrency };
