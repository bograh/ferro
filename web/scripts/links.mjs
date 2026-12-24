// Checks every internal link and #anchor in the built site (run after `build`).
import { existsSync, globSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const dist = fileURLToPath(new URL('../dist/', import.meta.url));
const pages = new Map();
for (const file of globSync('**/*.html', { cwd: dist })) {
  const html = readFileSync(dist + file, 'utf8');
  pages.set('/' + file.replace(/index\.html$/, ''), {
    ids: new Set([...html.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1])),
    hrefs: [...html.matchAll(/<a\s[^>]*?href="([^"]+)"/g)].map((m) => m[1].replaceAll('&amp;', '&')),
  });
}
if (!pages.size) throw new Error('dist/ is empty: run `npm run build` first');

let broken = 0;
let checked = 0;
for (const [page, { hrefs }] of pages) {
  for (const href of hrefs) {
    const url = new URL(href, `http://site${page}`);
    if (url.host !== 'site') continue;
    checked++;
    const path = decodeURIComponent(url.pathname);
    const id = decodeURIComponent(url.hash.slice(1));
    const target = pages.get(path);
    if (!target ? !existsSync(dist + path) : id && !target.ids.has(id)) {
      broken++;
      console.error(`${page}: broken link ${href}`);
    }
  }
}
console.log(`${checked} links on ${pages.size} pages, ${broken} broken`);
process.exit(broken ? 1 : 0);
