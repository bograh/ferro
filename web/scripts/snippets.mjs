// Runs every program in src/snippets with the real compiler and compares what
// it prints with the .out file next to it, which is what the landing page shows.
//
//   npm run snippets             check
//   npm run snippets -- --update rewrite the .out files
//
// Uses $FERRO, or ../target/release/ferro, or `ferro` on PATH.
import { spawnSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const dir = fileURLToPath(new URL('../src/snippets/', import.meta.url));
const built = fileURLToPath(new URL('../../target/release/ferro', import.meta.url));
const ferro = process.env.FERRO || (existsSync(built) ? built : 'ferro');
const update = process.argv.includes('--update');
let failed = 0;

for (const file of readdirSync(dir).filter((f) => f.endsWith('.fe'))) {
  const run = spawnSync(ferro, ['run', file], { cwd: dir, encoding: 'utf8' });
  if (run.error) throw run.error;
  const actual = run.stdout + run.stderr;
  const path = dir + file.replace(/\.fe$/, '.out');
  if (update) {
    writeFileSync(path, actual);
    console.log(`wrote ${file}`);
  } else if (existsSync(path) && readFileSync(path, 'utf8') === actual) {
    console.log(`ok    ${file}`);
  } else {
    failed++;
    console.error(`FAIL  ${file}: the output changed:\n${actual}`);
  }
}
process.exit(failed ? 1 : 0);
