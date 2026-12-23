// Builds the site that GitHub Pages serves: Observe's landing page, its
// documentation (the crate's README) and its guide (the crate's docs/ folder).
//
//   npm ci && npm run build      writes _site/
//
// The markdown in crates/observe stays the only source of the documentation:
// this script renders it, rewrites its links for the site, and copies the
// pictures and the dashboard's fonts next to it. Every link it writes is
// relative, so the site works under any address.

import { cp, mkdir, readFile, readdir, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { Marked } from "marked";
import { getHeadingList, gfmHeadingId } from "marked-gfm-heading-id";
import { createCssVariablesTheme, createHighlighter } from "shiki";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..");
const crate = path.join(root, "crates/observe");
const out = path.join(here, "_site");
const site = path.join(out, "observe");

// Where the site is published. Only used where a full address is required:
// the canonical link and the picture shown when someone shares a page.
const SITE_URL = (process.env.SITE_URL ?? "https://laravel-rust.github.io/crates").replace(/\/$/, "");
const REPO = "https://github.com/laravel-rust/crates";
const TREE = `${REPO}/tree/main/crates/observe`;
const BLOB = `${REPO}/blob/main/crates/observe`;
const RAW_ART = "https://raw.githubusercontent.com/laravel-rust/crates/main/crates/observe/art/";
// Who writes and maintains the package, named in the footer of every page.
const AUTHOR = "Muhammad Usama Riaz";
const AUTHOR_URL = "https://www.linkedin.com/in/muhammad-usama-riaz-b0a778b1/";

const manifest = await readFile(path.join(crate, "Cargo.toml"), "utf8");
const version = manifest.match(/^version\s*=\s*"([^"]+)"/m)[1];
// The Laravel Rust this version is for, as the crate's manifest requires it.
const laravel = manifest.match(/^laravel-rust\s*=\s*\{\s*version\s*=\s*"([^"]+)"/m)[1];

// ---------------------------------------------------------------- highlighting

const theme = createCssVariablesTheme({ name: "css-variables", variablePrefix: "--code-", fontStyle: true });
const highlighter = await createHighlighter({ themes: [theme], langs: ["rust", "shellscript", "ini", "sql", "toml"] });

const LANGS = { rust: "rust", shell: "shellscript", sh: "shellscript", bash: "shellscript", ini: "ini", sql: "sql", toml: "toml" };

function escapeHtml(text) {
  return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
}

function codeBlock(code, info = "") {
  const lang = LANGS[info.split(",")[0].trim()] ?? "text";
  const html = highlighter.codeToHtml(code.replace(/\n$/, ""), { lang, theme: "css-variables" });
  return `<div class="code">${html}<button class="copy" type="button" aria-label="Copy the code">Copy</button></div>\n`;
}

// ------------------------------------------------------------------- pictures

const sizes = new Map();

async function pngSize(file) {
  if (!sizes.has(file)) {
    const head = (await readFile(file)).subarray(0, 24);
    sizes.set(file, { width: head.readUInt32BE(16), height: head.readUInt32BE(20) });
  }
  return sizes.get(file);
}

// Gives every <img> its size, so the page doesn't jump while pictures load,
// and lets the browser load the ones further down later.
async function sizeImages(html, pageDir) {
  const tags = [...html.matchAll(/<img src="([^"]+)" alt="([^"]*)">/g)];
  for (const [tag, src, alt] of tags) {
    if (/^https?:/.test(src)) continue;
    const { width, height } = await pngSize(path.join(pageDir, src));
    const phone = width < height * 0.6 ? ' class="phone"' : "";
    html = html.replace(tag, `<img src="${src}" alt="${alt}" width="${width}" height="${height}" loading="lazy" decoding="async"${phone}>`);
  }
  return html;
}

// ------------------------------------------------------------------- markdown

function render(markdown, rewrite) {
  const marked = new Marked();
  marked.use(gfmHeadingId());
  marked.use({
    walkTokens(token) {
      if (token.type === "link" || token.type === "image") token.href = rewrite(token.href);
    },
    renderer: {
      code({ text, lang }) {
        return codeBlock(text, lang ?? "");
      },
    },
  });
  let html = marked.parse(markdown);
  const headings = getHeadingList();
  html = html
    .replace(/<table>/g, '<div class="table"><table>')
    .replace(/<\/table>/g, "</table></div>")
    .replace(/<a href="(https?:[^"]+)"/g, '<a href="$1" rel="noopener"');
  return { html, headings };
}

function plain(text) {
  return text.replace(/<[^>]+>/g, "").replace(/&amp;/g, "&").replace(/&#39;/g, "'").replace(/&quot;/g, '"');
}

// The guide's pages, in the order its contents list gives them.
const guideIndex = await readFile(path.join(crate, "docs/README.md"), "utf8");
const guidePages = [...guideIndex.matchAll(/^\d+\. \[([^\]]+)\]\(([a-z-]+)\.md\)/gm)].map(([, title, slug]) => ({ title, slug }));

function guideHref(href) {
  if (/^(https?:|mailto:|#)/.test(href)) return href;
  if (href.startsWith("../README.md")) return href.replace("../README.md", "../docs.html");
  if (href.startsWith("README.md")) return href.replace("README.md", "index.html");
  return href.replace(/^([a-z-]+)\.md/, "$1.html");
}

function docsHref(href) {
  if (href === `${BLOB}/docs/README.md`) return "guide/index.html";
  // A page of the guide, linked from the README by its address on GitHub.
  const page = href.startsWith(`${BLOB}/docs/`) ? /^([a-z-]+)\.md(#.*)?$/.exec(href.slice(`${BLOB}/docs/`.length)) : null;
  if (page && guidePages.some((guide) => guide.slug === page[1])) return `guide/${page[1]}.html${page[2] || ""}`;
  if (href.startsWith(RAW_ART)) return `assets/art/${href.slice(RAW_ART.length)}`;
  if (/^[A-Z]+\.md$/.test(href)) return `${BLOB}/${href}`;
  return href;
}

// --------------------------------------------------------------------- layout

function layout({ title, description, depth, page, body, canonical, modules = [] }) {
  const up = "../".repeat(depth);
  const nav = [
    ["guide", `${up}guide/index.html`, "Guide"],
    ["docs", `${up}docs.html`, "Documentation"],
  ]
    .map(([key, href, label]) => `<a href="${href}"${page === key ? ' aria-current="page"' : ""}>${label}</a>`)
    .join("\n          ");

  return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${escapeHtml(title)}</title>
  <meta name="description" content="${escapeHtml(description)}">
  <meta name="author" content="${AUTHOR}">
  <meta name="color-scheme" content="light dark">
  <link rel="canonical" href="${SITE_URL}/observe/${canonical}">
  <link rel="icon" href="${up}assets/favicon.svg" type="image/svg+xml">
  <link rel="preload" href="${up}assets/fonts/instrument-sans-latin.woff2" as="font" type="font/woff2" crossorigin>
  <link rel="stylesheet" href="${up}assets/site.css">
  <meta property="og:type" content="website">
  <meta property="og:title" content="${escapeHtml(title)}">
  <meta property="og:description" content="${escapeHtml(description)}">
  <meta property="og:image" content="${SITE_URL}/observe/assets/social.png">
  <meta name="twitter:card" content="summary_large_image">
</head>
<body class="page-${page}">
  <a class="skip" href="#content">Skip to the content</a>
  <header class="masthead">
    <div class="masthead-inner">
      <a class="brand" href="${up}index.html">
        <img src="${up}assets/favicon.svg" alt="" width="26" height="26">
        <span>Observe <small>for Laravel Rust</small></span>
      </a>
      <nav aria-label="Site">
          ${nav}
          <a href="${TREE}" rel="noopener">GitHub</a>
      </nav>
    </div>
  </header>
${body}
  <footer class="colophon">
    <div class="colophon-inner">
      <p class="colophon-name">Observe for Laravel Rust <span>${version}</span></p>
      <p class="colophon-author">Written and maintained by <a href="${AUTHOR_URL}" rel="author noopener">${AUTHOR}</a>.</p>
      <nav aria-label="More">
        <a href="${up}guide/index.html">Guide</a>
        <a href="${up}docs.html">Documentation</a>
        <a href="${BLOB}/CHANGELOG.md" rel="noopener">Changelog</a>
        <a href="https://crates.io/crates/laravel-observe" rel="noopener">crates.io</a>
        <a href="https://docs.rs/laravel-observe" rel="noopener">API reference</a>
        <a href="${TREE}" rel="noopener">Source</a>
      </nav>
      <p class="colophon-note">MIT licensed. A community package, not affiliated with or endorsed by Laravel. Laravel is a trademark of Laravel Holdings Inc.</p>
    </div>
  </footer>
  <script src="${up}assets/site.js" defer></script>
${modules.map((m) => `  <script type="module" src="${up}${m}"></script>\n`).join("")}</body>
</html>
`;
}

function toc(headings, levels = [2, 3]) {
  const items = headings
    .filter((h) => levels.includes(h.level))
    .map((h) => `<li class="toc-${h.level}"><a href="#${h.id}">${escapeHtml(plain(h.text))}</a></li>`)
    .join("\n");
  return items ? `<ul class="toc">\n${items}\n</ul>` : "";
}

function docsPage({ title, description, depth, page, canonical, sidebar, content, edit, after = "" }) {
  const body = `  <div class="docs" id="content">
    <aside class="sidebar">
      <details class="sidebar-box" open>
        <summary>Contents</summary>
        ${sidebar}
      </details>
    </aside>
    <main class="prose">
${content}
${after}
      <p class="edit"><a href="${edit}" rel="noopener">Improve this page on GitHub</a></p>
    </main>
  </div>
`;
  return layout({ title, description, depth, page, canonical, body });
}

// ---------------------------------------------------------------------- build

await rm(out, { recursive: true, force: true });
await mkdir(path.join(site, "guide/images"), { recursive: true });
await mkdir(path.join(site, "assets/art"), { recursive: true });

// Assets: the site's own, then the dashboard's fonts and mark, so the site
// and the product look the same and the fonts have one home.
await cp(path.join(here, "src/assets"), path.join(site, "assets"), { recursive: true });
await cp(path.join(crate, "resources/dashboard/fonts"), path.join(site, "assets/fonts"), { recursive: true });
await cp(path.join(crate, "resources/dashboard/favicon.svg"), path.join(site, "assets/favicon.svg"));
for (const file of await readdir(path.join(crate, "art"))) {
  await cp(path.join(crate, "art", file), path.join(site, "assets/art", file));
}
for (const file of await readdir(path.join(crate, "docs/images"))) {
  await cp(path.join(crate, "docs/images", file), path.join(site, "guide/images", file));
}

// The landing page: hand-written in src/home.html. The build writes the
// tape's first reading into it and highlights its code.
const tape = await import(pathToFileURL(path.join(here, "src/assets/tape.js")).href);
const first = tape.firstReading();
const fills = {
  version,
  laravel,
  author: AUTHOR,
  "author:url": AUTHOR_URL,
  "tape:summary": first.summary,
  "tape:legend": first.legend,
  "tape:sentence": first.sentence,
  "tape:detail": first.detail,
  "tape:requests": first.figures.requests,
  "tape:errors": first.figures.errors,
  "tape:median": first.figures.median,
  "tape:p95": first.figures.p95,
  "tape:rows": first.rows,
};
let home = await readFile(path.join(here, "src/home.html"), "utf8");
home = home
  .replace(/\{\{([a-z0-9:]+)\}\}/g, (match, key) => {
    if (!(key in fills)) throw new Error(`src/home.html asks for {{${key}}}, which the build doesn't fill`);
    return fills[key];
  })
  .replace(/<pre data-lang="([a-z]+)">([\s\S]*?)<\/pre>/g, (_, lang, code) =>
    codeBlock(code.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&"), lang).trim(),
  );
await writeFile(
  path.join(site, "index.html"),
  layout({
    title: "Observe for Laravel Rust: see what your application is doing",
    description:
      "Self-hosted observability for Laravel Rust: every request, job, command and scheduled task, with the queries, calls, errors and logs inside them. Stored in your database, served by your application.",
    depth: 0,
    page: "home",
    canonical: "",
    body: await sizeImages(home, site),
    modules: ["assets/tape.js"],
  }),
);

// The documentation: the crate's README, without the title, the badges, the
// picture the landing page already shows, and the list of sections that the
// sidebar replaces.
let readme = await readFile(path.join(crate, "README.md"), "utf8");
readme = readme
  .replace(/^# .*\n/m, "")
  .replace(/^\[!\[.*\n/gm, "")
  .replace(/^!\[[^\]]*\]\(\S*art\/overview\.png\)\n/m, "")
  .replace(/^(- \[[^\]]+\]\(#[^)]+\)\n)+/m, "");
{
  const { html, headings } = render(readme, docsHref);
  const content = `      <h1>Documentation</h1>\n${await sizeImages(html, site)}`;
  await writeFile(
    path.join(site, "docs.html"),
    docsPage({
      title: "Documentation: Observe for Laravel Rust",
      description: "Install, configure and run Observe, the self-hosted observability package for Laravel Rust.",
      depth: 0,
      page: "docs",
      canonical: "docs.html",
      sidebar: toc(headings),
      content,
      edit: `${BLOB}/README.md`,
    }),
  );
}

// The guide: its contents page and one page per screen.
function guideSidebar(current, headings) {
  const pages = guidePages
    .map((p) => `<li><a href="${p.slug}.html"${p.slug === current ? ' aria-current="page"' : ""}>${escapeHtml(p.title)}</a>${p.slug === current ? toc(headings, [2]) : ""}</li>`)
    .join("\n");
  return `<ol class="toc toc-guide">\n<li><a href="index.html"${current === "index" ? ' aria-current="page"' : ""}>Contents</a></li>\n${pages}\n</ol>`;
}

{
  const { html } = render(guideIndex, guideHref);
  await writeFile(
    path.join(site, "guide/index.html"),
    docsPage({
      title: "The guide: Observe for Laravel Rust",
      description: "Every screen of Observe's dashboard, with pictures, and what each one is for.",
      depth: 1,
      page: "guide",
      canonical: "guide/index.html",
      sidebar: guideSidebar("index", []),
      content: await sizeImages(html, path.join(site, "guide")),
      edit: `${BLOB}/docs/README.md`,
    }),
  );
}

for (const [i, { slug, title }] of guidePages.entries()) {
  const source = (await readFile(path.join(crate, `docs/${slug}.md`), "utf8")).replace(/^\[Back to the guide\]\(README\.md\)\n\n?/m, "");
  const { html, headings } = render(source, guideHref);
  const h1 = plain(headings.find((h) => h.level === 1)?.text ?? title);
  const prev = guidePages[i - 1];
  const next = guidePages[i + 1];
  const after = `      <nav class="pager" aria-label="Guide">
        ${prev ? `<a class="pager-prev" href="${prev.slug}.html"><span>Previous</span>${escapeHtml(prev.title)}</a>` : `<a class="pager-prev" href="index.html"><span>Previous</span>Contents</a>`}
        ${next ? `<a class="pager-next" href="${next.slug}.html"><span>Next</span>${escapeHtml(next.title)}</a>` : ""}
      </nav>`;
  await writeFile(
    path.join(site, `guide/${slug}.html`),
    docsPage({
      title: `${h1}: Observe for Laravel Rust`,
      description: `${h1}, from the guide to Observe's dashboard.`,
      depth: 1,
      page: "guide",
      canonical: `guide/${slug}.html`,
      sidebar: guideSidebar(slug, headings),
      content: await sizeImages(html, path.join(site, "guide")),
      edit: `${BLOB}/docs/${slug}.md`,
      after,
    }),
  );
}

// The address above observe/ sends visitors on, and GitHub Pages shows
// 404.html for an address that doesn't exist.
await writeFile(
  path.join(out, "index.html"),
  `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>Observe for Laravel Rust</title>
<link rel="icon" href="observe/assets/favicon.svg" type="image/svg+xml">
<meta http-equiv="refresh" content="0; url=observe/">
<link rel="canonical" href="${SITE_URL}/observe/">
<p><a href="observe/">Observe for Laravel Rust</a></p>
</html>
`,
);
await writeFile(
  path.join(out, "404.html"),
  `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Not found: Observe for Laravel Rust</title>
<link rel="icon" href="${SITE_URL}/observe/assets/favicon.svg" type="image/svg+xml">
<style>body{font:17px/1.5 system-ui,sans-serif;max-width:34rem;margin:15vh auto;padding:0 1.5rem;color:#12231f;background:#f2f7f5}a{color:#a63d02}</style>
<h1>There's no page at this address</h1>
<p>It may have moved. <a href="${SITE_URL}/observe/">Observe's home page</a> links to everything else.</p>
</html>
`,
);

const count = 3 + guidePages.length;
console.log(`Built ${count} pages for laravel-observe ${version} in ${path.relative(root, out)}/`);
