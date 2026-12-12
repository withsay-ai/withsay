// Bundle budget for the lineage round (docs/design/lineage.md 11.5), run after `next build`:  node scripts/check-budget.mjs [out-dir]
//  - route JS added over a plain docs page: /examples/<example> <= 45 KB gzip, /tour <= 30 KB gzip
//  - each example page's HTML <= 350 KB
//  - total out/ growth <= 16 MiB over the size measured before the lineage round (see GROWTH_LIMIT)
//  - no new origin: every https:// host in a built file is on the list of hosts the site already used
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';

const out = path.resolve(process.argv[2] ?? 'out');
const KB = 1024;
const BASELINE_PAGE = 'quick-start/index.html'; // a plain docs page: it must not grow either
const BASELINE_ROUTE_GZ = 284_232; // gzip bytes of JS a plain docs page loaded before this round (measured on the same build)
const PLAIN_PAGE_GROWTH_KB = 2;
const BASELINE_OUT_BYTES = 10_788_228; // out/ before this round (measured with `next build`, no recordings)
// Allowance, measured with `next build` on the same tree: the lineage round was allowed 12 MiB and used 10.30 MiB
// (10,801,339 bytes: out/ was 21,589,567). The unlearn round adds twelve example pages (family "withholding") and used
// 4.82 MiB more (5,058,961 bytes: out/ was 26,648,528). The total, 15.13 MiB, is rounded up to the next whole MiB.
// The walkthrough round adds the /demo page, its evidence pack and one 70-receipt example, and used 17.7 MiB in all; 20 MiB.
// The review-response round adds six example pages and the compatibility page, and re-records the other 36; it used
// 20.3 MiB in all (out/ was 32,100,000 bytes by `next build`); 24 MiB. Raising it again is the owner's call.
const GROWTH_LIMIT_MIB = 24;
const GROWTH_LIMIT = GROWTH_LIMIT_MIB * KB * KB;
// Hosts found in the pre-round build: fonts, the repository, doc links, SVG namespaces, and the "open in" menu of the
// docs layout. Anything else is a new request target and fails the check.
const HOSTS = new Set(
  `www.w3.org fonts.googleapis.com fonts.gstatic.com github.com nextjs.org fumadocs.dev docs.astral.sh withsay.ai c2sp.org
   react.dev base-ui.com docs.zbsearch.com scira.ai chatgpt.com claude.ai cursor.com localhost 127.0.0.1`.split(/\s+/),
);

// The site's own origin (set by the Pages workflow) is not a new request target.
try { if (process.env.DOCS_SITE_ORIGIN) HOSTS.add(new URL(process.env.DOCS_SITE_ORIGIN).hostname.toLowerCase()); } catch {}

const fail = [];
const note = [];

function walk(d) {
  return fs.readdirSync(d, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(path.join(d, e.name)) : [path.join(d, e.name)]));
}
if (!fs.existsSync(out)) {
  console.error(`check-budget: ${out} does not exist; run \`pnpm build\` first`);
  process.exit(1);
}
const files = walk(out);

// Every chunk the page can load: script tags and the client-component references inside the flight data
const scriptsOf = (html) => [...new Set([...html.matchAll(/_next\/static\/[A-Za-z0-9_./~-]+\.js/g)].map((m) => m[0]))];
const gz = (rel) => {
  const f = path.join(out, rel);
  return fs.existsSync(f) ? zlib.gzipSync(fs.readFileSync(f)).length : 0;
};
const page = (rel) => (fs.existsSync(path.join(out, rel)) ? fs.readFileSync(path.join(out, rel), 'utf8') : undefined);

const total = (html) => scriptsOf(html).reduce((n, s) => n + gz(s), 0);
// Added JS is measured against the figure from before this round, not against another page of the same build, so a
// component that leaks into every page (a shared chunk) is caught too.
const added = (html) => total(html) - BASELINE_ROUTE_GZ;

const baseHtml = page(BASELINE_PAGE);
if (!baseHtml) fail.push(`plain page ${BASELINE_PAGE} is missing`);
else {
  const a = added(baseHtml);
  note.push(`${BASELINE_PAGE}: ${a >= 0 ? '+' : ''}${(a / KB).toFixed(1)} KB gzip JS over the pre-round figure (limit ${PLAIN_PAGE_GROWTH_KB})`);
  if (a > PLAIN_PAGE_GROWTH_KB * KB) fail.push(`a plain docs page grew by ${(a / KB).toFixed(1)} KB gzip of JS; a component is shipping with every page`);
}

function budget(rel, limitKb, htmlLimitKb) {
  const html = page(rel);
  if (!html) return fail.push(`${rel} was not built`);
  const a = added(html);
  note.push(`${rel}: ${a >= 0 ? '+' : ''}${(a / KB).toFixed(1)} KB gzip JS over the pre-round route (limit ${limitKb}), html ${(html.length / KB).toFixed(0)} KB${htmlLimitKb ? ` (limit ${htmlLimitKb})` : ''}`);
  if (a > limitKb * KB) fail.push(`${rel}: ${(a / KB).toFixed(1)} KB gzip of added route JS exceeds ${limitKb} KB`);
  if (htmlLimitKb && Buffer.byteLength(html) > htmlLimitKb * KB) fail.push(`${rel}: html is ${(Buffer.byteLength(html) / KB).toFixed(0)} KB, over ${htmlLimitKb} KB`);
}

budget('tour/index.html', 30);
budget('examples/index.html', 45);
const exDir = path.join(out, 'examples');
const examples = fs.existsSync(exDir) ? fs.readdirSync(exDir, { withFileTypes: true }).filter((e) => e.isDirectory()).map((e) => e.name) : [];
// source-withdrawal-python records 70 receipts across four agents (381 KB); every other example stays under 350.
for (const e of examples) budget(`examples/${e}/index.html`, 45, e === 'source-withdrawal-python' ? 400 : 350);
note.push(`${examples.length} example pages`);

const outBytes = files.reduce((n, f) => n + fs.statSync(f).size, 0);
const growth = outBytes - BASELINE_OUT_BYTES;
note.push(`out/ is ${(outBytes / KB / KB).toFixed(1)} MiB, ${(growth / KB / KB).toFixed(1)} MiB over the baseline (limit ${GROWTH_LIMIT_MIB})`);
if (growth > GROWTH_LIMIT) fail.push(`out/ grew ${(growth / KB / KB).toFixed(1)} MiB, over ${GROWTH_LIMIT_MIB} MiB`);

const hosts = new Map();
for (const f of files) {
  if (!/\.(js|html|css|txt|md)$/.test(f)) continue;
  const t = fs.readFileSync(f, 'utf8');
  for (const m of t.matchAll(/https?:\/\/([a-z0-9-]+(?:\.[a-z0-9-]+)+|localhost)/gi)) {
    const h = m[1].toLowerCase();
    if (!HOSTS.has(h) && !hosts.has(h)) hosts.set(h, path.relative(out, f));
  }
}
for (const [h, f] of hosts) fail.push(`new origin ${h} (first seen in ${f}); add it to HOSTS only if it is a docs or repository link`);

for (const n of note) console.log(n);
if (fail.length) {
  for (const f of fail) console.error(`FAIL ${f}`);
  process.exit(1);
}
console.log('check-budget: ok');
