import { existsSync } from 'node:fs';
import { REPO_URL } from './repo.mjs';

const repoRoot = new URL('../../../', import.meta.url).href;
const docsRoot = new URL('../content/docs/', import.meta.url).href;

/** `docs/10-ownership.md` → `docs/ownership`; `docs/index.md` → `docs`. */
export function docSlug(entry) {
  return entry
    .replace(/\.mdx?$/, '')
    .replace(/(^|\/)\d+-/g, '$1')
    .replace(/(^|\/)index$/, '');
}

/**
 * The chapters link to each other by file name (`11-boxes.md#recursive-types`)
 * and to the rest of the repository by relative path, so that the links work
 * when the files are read on GitHub. This turns them into site URLs and GitHub
 * URLs. A link to a chapter that doesn't exist fails the build.
 */
export const docLinks = {
  name: 'ferro-doc-links',
  link(node, ctx) {
    if (!ctx.fileURL || /^(?:[a-z]+:|#|\/)/i.test(node.url)) return;
    const target = new URL(node.url, ctx.fileURL);
    const { hash } = target;
    target.hash = '';
    const { href } = target;

    if (href.startsWith(docsRoot)) {
      if (!existsSync(target)) {
        throw new Error(`${ctx.fileURL.pathname}: broken link to ${node.url}`);
      }
      const slug = docSlug(decodeURI(href.slice(docsRoot.length)));
      ctx.setProperty(node, 'url', `/${slug}/${hash}`);
    } else if (href.startsWith(repoRoot)) {
      const kind = href.endsWith('/') ? 'tree' : 'blob';
      ctx.setProperty(node, 'url', `${REPO_URL}/${kind}/main/${href.slice(repoRoot.length)}${hash}`);
    }
  },
};
