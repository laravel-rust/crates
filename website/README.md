# The site

What GitHub Pages serves at https://laravel-rust.github.io/crates/: Observe's landing page, and its documentation and guide, rendered from `crates/observe/README.md` and `crates/observe/docs/`. The markdown stays the only source; edit it there and the site follows.

```shell
npm ci
npm run build    # writes _site/
```

To look at it, serve `_site` with any static server, for example `python3 -m http.server -d _site`, and open `/observe/`.

- `src/home.html` is the landing page. The build fills in the version, the Laravel Rust it is for, as `crates/observe/Cargo.toml` names them, and the tape's first reading.
- `src/assets/` holds the styles and scripts. The fonts and the mark are copied from the dashboard at build time.
- `src/assets/tape.js` is the tape on the landing page, with its made-up day.
- `src/social-card.html` is the source of `src/assets/social.png`, the picture shown when a page is shared.

`.github/workflows/pages.yml` publishes the site when it changes on `main`.
