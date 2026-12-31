import { readFileSync } from 'node:fs';
import { defineConfig } from 'astro/config';
import { satteri } from '@astrojs/markdown-satteri';
import starlight from '@astrojs/starlight';
import { docLinks } from './src/lib/doc-links.mjs';
import { REPO_URL } from './src/lib/repo.mjs';
import { ironDark, ironLight } from './src/syntax/themes.mjs';

const ferro = JSON.parse(
  readFileSync(new URL('./src/syntax/ferro.tmLanguage.json', import.meta.url), 'utf8'),
);

// The public URL, for canonical links, the sitemap and social images. Set
// SITE_URL yourself, or let the host's own variable supply it.
const { SITE_URL, VERCEL_PROJECT_PRODUCTION_URL, URL: NETLIFY_URL, CF_PAGES_URL } = process.env;
const site =
  SITE_URL ||
  (VERCEL_PROJECT_PRODUCTION_URL && `https://${VERCEL_PROJECT_PRODUCTION_URL}`) ||
  NETLIFY_URL ||
  CF_PAGES_URL ||
  undefined;

export default defineConfig({
  site,
  // Collapse whitespace the way browsers do; the default drops line breaks
  // between text and inline tags, which joins words together.
  compressHTML: true,
  markdown: { processor: satteri({ mdastPlugins: [docLinks] }) },
  integrations: [
    starlight({
      title: 'Ferro',
      description: 'A compiled language with Go’s plain syntax and Rust’s ownership.',
      favicon: '/favicon.svg',
      social: [{ icon: 'github', label: 'GitHub', href: REPO_URL }],
      editLink: { baseUrl: `${REPO_URL}/edit/main/web/` },
      customCss: ['./src/styles/tokens.css', './src/styles/docs.css'],
      expressiveCode: {
        themes: [ironDark, ironLight],
        useStarlightUiThemeColors: false,
        shiki: { langs: [ferro] },
        defaultProps: { frame: 'none' },
        styleOverrides: {
          borderRadius: '0',
          borderColor: 'var(--iron-code-line)',
          codeFontFamily: 'var(--font-mono)',
          codeFontSize: '0.875rem',
          codeLineHeight: '1.7',
          codePaddingInline: '1.25rem',
          frames: { frameBoxShadowCssValue: 'none' },
          uiFontFamily: 'var(--font-text)',
        },
      },
      sidebar: [
        { slug: 'docs' },
        {
          label: 'Basics',
          items: [
            'docs/lexical-structure',
            'docs/values-and-variables',
            'docs/expressions-and-operators',
            'docs/functions-and-control-flow',
            'docs/printing-panics-and-overflow',
          ],
        },
        {
          label: 'Your own types',
          items: [
            'docs/tuples',
            'docs/structs-and-methods',
            'docs/enums',
            'docs/pattern-matching',
          ],
        },
        { label: 'Memory', items: ['docs/ownership', 'docs/boxes', 'docs/rc'] },
        {
          label: 'Built-in library',
          items: [
            'docs/option-and-result',
            'docs/strings',
            'docs/vectors',
            'docs/input-and-files',
          ],
        },
        {
          label: 'Reusable code',
          items: ['docs/generics', 'docs/traits', 'docs/closures', 'docs/packages'],
        },
        { label: 'Concurrency', items: ['docs/goroutines', 'docs/channels', 'docs/mutex'] },
        {
          label: 'Reference',
          items: [
            'docs/the-ferro-tool',
            'docs/formatting',
            'docs/testing',
            'docs/errors',
            'docs/benchmarks',
          ],
        },
      ],
    }),
  ],
});
