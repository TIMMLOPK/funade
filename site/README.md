# Funade website

The landing page and docs for Funade, built with [Astro Starlight](https://starlight.astro.build).

```sh
npm install
npm run dev      # local preview at http://localhost:4321
npm run build    # static site in dist/
```

Pages live in `src/content/docs/`; the sidebar is in `astro.config.mjs`.

If code blocks show up unstyled after you change the code block settings in `astro.config.mjs`, Astro is serving pages from its cache. Stop the dev server, delete the caches, and start it again:

```sh
rm -rf .astro/data-store.json node_modules/.astro
```
