// The numbers `bench/compare/run.py` recorded.
import data from '../data/benchmarks.json';

export type Lang = 'ferro' | 'go' | 'rust' | 'c' | 'cpp';
export const LANGS: Lang[] = ['ferro', 'go', 'rust', 'c', 'cpp'];
export const LANG_NAMES: Record<Lang, string> = {
  ferro: 'Ferro',
  go: 'Go',
  rust: 'Rust',
  c: 'C',
  cpp: 'C++',
};

export interface Timing {
  median_ms: number;
  min_ms: number;
  max_ms: number;
}
type Row = Partial<Record<Lang, Timing>>;

const { builds, programs } = data;

const PROGRAMS: Record<string, { title: string; about: string }> = {
  mandelbrot: { title: 'Mandelbrot', about: 'Floating-point arithmetic' },
  matmul: { title: 'Matrix multiply', about: 'Vectors of vectors of floats' },
  fannkuch: { title: 'Fannkuch', about: 'Integers and vector indexing' },
  trees: { title: 'Binary trees', about: 'Allocating and freeing small nodes' },
  sort: { title: 'Sorting', about: 'Numbers and records, with a comparison function' },
  text: { title: 'Text parsing', about: 'Splitting lines and reading numbers' },
};

export const programRows = programs.map((p) => ({ ...PROGRAMS[p.name]!, ...p }));

export const buildRows: ({ title: string; about: string } & Row)[] = [
  { title: 'Check only', about: 'Report errors, build nothing. Go has no such step.', ...builds.check },
  { title: 'Debug build', about: 'Go has a single build mode.', ...builds.debug, ...builds.build },
  { title: 'Optimized build', about: 'The same Go build again.', ...builds.optimized, ...builds.build },
];

/** 155 → "155 ms", 2689 → "2.7 s". */
export const duration = (ms: number) =>
  ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`;

/** "151–195", in the unit of the median, or "0.9 s–1.2 s" when that would be unclear. */
export const spread = ({ median_ms, min_ms, max_ms }: Timing) => {
  const unit = (ms: number) => duration(ms).split(' ')[1];
  const plain = [min_ms, max_ms].every((ms) => unit(ms) === unit(median_ms));
  return [min_ms, max_ms].map((ms) => (plain ? duration(ms).split(' ')[0] : duration(ms))).join('–');
};

export { data };
