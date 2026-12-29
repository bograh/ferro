import { createHighlighter, type ThemedToken } from 'shiki';
import grammar from '../syntax/ferro.tmLanguage.json';
import { ironDark } from '../syntax/themes.mjs';

const highlighter = await createHighlighter({
  themes: [ironDark as never],
  langs: [grammar as never],
});

const sources = import.meta.glob<string>('../snippets/**/*.fe', {
  query: '?raw',
  import: 'default',
  eager: true,
});
const outputs = import.meta.glob<string>('../snippets/*.out', {
  query: '?raw',
  import: 'default',
  eager: true,
});

export interface CodeLine {
  /** 1-based line number in the source file. */
  number: number;
  length: number;
  tokens: { text: string; style: string }[];
}

function read(files: Record<string, string>, path: string): string {
  const text = files[path];
  if (text === undefined) throw new Error(`No snippet at ${path}`);
  return text.trimEnd();
}

const style = (t: ThemedToken) =>
  `color:${t.color}${(t.fontStyle ?? 0) & 2 ? ';font-weight:650' : ''}`;

/** The highlighted lines of `src/snippets/<name>.fe`, from line `from` on. */
export function snippet(name: string, from = 1): CodeLine[] {
  const code = read(sources, `../snippets/${name}.fe`);
  const { tokens } = highlighter.codeToTokens(code, {
    lang: 'ferro' as never,
    theme: 'iron-dark',
  });
  return tokens
    .map((line, i) => ({
      number: i + 1,
      length: line.reduce((n, t) => n + t.content.length, 0),
      tokens: line.map((t) => ({ text: t.content, style: style(t) })),
    }))
    .slice(from - 1);
}

/**
 * What the compiler or the program printed for `src/snippets/<name>.fe`, or
 * for the directory `src/snippets/<name>/`.
 */
export function output(name: string): string {
  return read(outputs, `../snippets/${name}.out`);
}
