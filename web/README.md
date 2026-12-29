# The Ferro website

The landing page and the language guide, built with [Astro](https://astro.build) and [Starlight](https://starlight.astro.build). The output is static files.

## Working on it

You need Node 22.23.4 or newer (`.nvmrc` asks for 24).

```console
$ npm install
$ npm run dev
```

| Command | What it does |
|---|---|
| `npm run dev` | Serves the site at `localhost:4321` and reloads on changes. Search only works in a build. |
| `npm run build` | Writes the site to `dist/` |
| `npm run preview` | Serves `dist/` |
| `npm run check` | Type-checks the site |
| `npm run links` | Checks every internal link and anchor in `dist/`; run it after `build` |
| `npm run snippets` | Runs the landing page's programs with the real compiler and compares their output with what the page shows. Needs `ferro` (`$FERRO`, `../target/release/ferro` or on `PATH`). Add `-- --update` to accept new output. |

## Where things are

| Path | Contents |
|---|---|
| `src/pages/index.astro` | The landing page |
| `src/content/docs/docs/` | The language guide, one Markdown file per chapter |
| `src/snippets/` | The landing page's programs (`.fe`, or a directory) and what they print (`.out`) |
| `src/data/benchmarks.json` | The benchmark numbers, written by `python3 bench/compare/run.py`. The headings and explanations on the landing page and in `benchmarks.mdx` are written by hand, so read them again after recording new numbers. |
| `src/syntax/` | The Ferro syntax highlighting: a TextMate grammar and two colour themes |
| `src/styles/tokens.css` | The colours and fonts both parts share |

Chapters link to each other by file name (`11-boxes.md#recursive-types`), so the links also work on GitHub. The build turns them into site URLs and fails if a chapter doesn't exist. A new chapter also needs an entry in the sidebar in `astro.config.mjs`.

A new keyword or built-in type needs adding to `src/syntax/ferro.tmLanguage.json`.

## Deploying

Everything the site needs is in this directory, so a change elsewhere in the repository never affects it.

| Setting | Value |
|---|---|
| Root (or base) directory | `web` |
| Build command | `npm run build` |
| Output directory | `dist` (`web/dist` if the host wants it from the repository root) |
| Environment | `SITE_URL=https://your-domain`, for canonical links, the sitemap and social images. Vercel, Netlify and Cloudflare Pages supply a default. |

To redeploy only when this directory changes:

- **Vercel:** Settings → Git → Ignored Build Step, with this command. It compares against the last deployed commit, so pushing several commits at once is covered:

  ```sh
  [ -n "$VERCEL_GIT_PREVIOUS_SHA" ] && git diff --quiet "$VERCEL_GIT_PREVIOUS_SHA" HEAD -- . || exit 1
  ```

- **Cloudflare Pages:** Settings → Builds → Build watch paths, include `web/*`
- **Netlify:** setting the base directory is enough
