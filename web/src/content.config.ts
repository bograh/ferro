import { defineCollection } from 'astro:content';
import { docsLoader } from '@astrojs/starlight/loaders';
import { docsSchema } from '@astrojs/starlight/schema';
import { docSlug } from './lib/doc-links.mjs';

export const collections = {
  docs: defineCollection({
    // Chapter files are numbered so they sort on GitHub; the URLs are not.
    loader: docsLoader({ generateId: ({ entry }) => docSlug(entry) }),
    schema: docsSchema(),
  }),
};
