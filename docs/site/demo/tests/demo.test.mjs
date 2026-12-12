// D5 to D8 and D10 of docs/design/enterprise-demo.md, plus the no-green, no-tick and size guards.
//   node --test docs/site/demo/tests/        (from docs/site: node --test demo/tests/)
// Built-ins only. The browser checks (D9) live in tests/browser and need their own dev install.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import crypto from 'node:crypto';
import { execFileSync, spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { parse, walk, all, text, hasClass, ancestors } from './dom.mjs';
import { build, BuildError, REQUIRED_KEYS, FIXTURE, esc } from '../../scripts/build-demo.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const demo = path.resolve(here, '..');
const site = path.resolve(demo, '..');
const root = path.resolve(site, '..', '..');
const HOSTILE = path.join(root, 'spec', 'recording', 'fixtures', 'hostile', 'source-withdrawal-python.json');
const rec = JSON.parse(fs.readFileSync(FIXTURE, 'utf8'));
const hostile = JSON.parse(fs.readFileSync(HOSTILE, 'utf8'));
const read = (f) => fs.readFileSync(path.join(demo, f), 'utf8');
const html = build(rec);
const dom = parse(html);

// ---- D5 ----------------------------------------------------------------------------------------------------------
test('D5 the build is deterministic and fails on a missing key', () => {
  assert.equal(build(rec), html);
  assert.equal(build(structuredClone(rec)), html);
  for (const key of ['s6.approve', 'b.check', 's8.tamper']) {
    const bad = structuredClone(rec);
    bad.steps.find((s) => s.key === key).key = 'x.renamed';
    assert.throws(() => build(bad), (e) => e instanceof BuildError && e.message.includes(key));
  }
  const dup = structuredClone(rec);
  dup.steps[3].key = dup.steps[2].key;
  assert.throws(() => build(dup), BuildError);
  const ghost = structuredClone(rec);
  ghost.steps[3].receipts = [{ ledger: 0, index: 9999 }];
  assert.throws(() => build(ghost), BuildError);
  assert.ok(REQUIRED_KEYS.length >= 38);
});

test('D5 the command line exits 1 on a missing key and notes the fixture fallback', () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'demo-'));
  const bad = structuredClone(rec);
  bad.steps.find((s) => s.key === 's5.affected').key = 'gone.key';
  fs.writeFileSync(path.join(tmp, 'bad.json'), JSON.stringify(bad));
  const r = spawnSync(process.execPath, [path.join(site, 'scripts', 'build-demo.mjs'), '--recording', path.join(tmp, 'bad.json'), '--out', path.join(tmp, 'o.html')], { encoding: 'utf8' });
  assert.equal(r.status, 1);
  assert.match(r.stderr, /s5\.affected/);
  const ok = spawnSync(process.execPath, [path.join(site, 'scripts', 'build-demo.mjs'), '--out', path.join(tmp, 'f.html')], { encoding: 'utf8' });
  if (!fs.existsSync(path.join(site, 'data', 'recordings', 'source-withdrawal-python.json'))) {
    assert.match(ok.stderr, /BUILDING THE WALKTHROUGH FROM THE FIXTURE/);
    assert.match(fs.readFileSync(path.join(tmp, 'f.html'), 'utf8'), /Built from the fixture/);
  }
  assert.equal(ok.status, 0);
  assert.ok(/Built from the fixture/.test(build(rec, { fixture: true })));
  assert.ok(!/Built from the fixture/.test(html));
  fs.rmSync(tmp, { recursive: true });
});

// ---- D6 ----------------------------------------------------------------------------------------------------------
test('D6 with scripts off the page is complete: eight sections, both plans, limits, commands', () => {
  const secs = all(dom, (n) => n.tag === 'section' && hasClass(n, 'sec'));
  assert.deepEqual(secs.map((s) => s.attrs.id), ['s1', 's2', 's3', 's4', 's5', 's6', 's7', 's8', 'limits']);
  const body = text(dom);
  for (const c of ['withsay verify ledger --key key.pub', 'withsay lineage --check-bundle bundle-source --key key.pub', 'withsay lineage --check-bundle bundle-source']) assert.ok(body.includes(c), c);
  assert.ok(body.includes('keys taken from the bundle: not independently trusted'));
  for (const w of ['If the sales store is held back', 'All three known channels', 'No model is changed.', 'cannot change model weights', 'SCRIPTED MODEL'.toLowerCase()]) assert.ok(body.toLowerCase().includes(w.toLowerCase()), w);
  const cards = all(dom, (n) => n.tag === 'article' && hasClass(n, 'rc'));
  assert.ok(cards.some((c) => c.attrs['data-l'] === '0') && cards.some((c) => c.attrs['data-l'] === '1'));
  // all four ledger-0 steps 6 receipts and the branch receipts are in the document
  for (const k of ['s6.approve', 's6.apply.finance', 's7.check3', 'b.apply', 'b.check']) {
    const s = rec.steps.find((x) => x.key === k);
    for (const r of s.receipts) assert.ok(cards.some((c) => c.attrs['data-l'] === String(r.ledger) && c.attrs['data-i'] === String(r.index)), `${k} ${r.ledger}/${r.index}`);
  }
  // the download link and the lineage link are plain anchors; controls that need script are not in the markup
  assert.ok(all(dom, (n) => n.tag === 'a' && n.attrs.download !== undefined && n.attrs.href === 'pack.zip').length === 1);
  assert.ok(all(dom, (n) => n.tag === 'a' && n.attrs.href === 'lineage-source.html').length >= 1);
  assert.equal(all(dom, (n) => n.tag === 'button').length, 0, 'no inert button before the script runs');
  assert.equal(all(dom, (n) => n.tag === 'input').length, 0);
  assert.ok(!/class="[^"]*\bjs\b/.test(html.split('<body')[0]), 'the js class is added by the script');
  assert.ok(all(dom, (n) => n.tag === 'li' && n.attrs['data-i']).length === rec.ledgers[0].receipts.length + rec.ledgers[1].receipts.length);
  // the final view of step 7 for each plan: stamp, earlier CONTRADICTED receipts, unobserved, both fixed lists
  const check3 = html.slice(html.indexOf('Check 3'), html.indexOf('id="s8"'));
  assert.match(check3, /stamp u big">UNVERIFIABLE/);
  assert.ok((check3.match(/stamp c tilt">CONTRADICTED/g) ?? []).length >= 2);
  assert.match(check3, /unobserved \(declared by the caller\): crm-export/);
  assert.match(check3, /never observed by this check:/);
  assert.match(check3, /not reached by name:/);
  assert.match(check3, /neither the tested routes nor the unobserved list/);
});

// ---- D7 ----------------------------------------------------------------------------------------------------------
const recText = JSON.stringify(rec);
test('D7 provenance: every receipt, hash, verdict, rule, reason and line comes from the recording', () => {
  const byKey = new Map();
  for (const [l, L] of rec.ledgers.entries()) for (const r of L.receipts) byKey.set(`${l}/${r.index}`, r);
  const cards = all(dom, (n) => n.tag === 'article' && hasClass(n, 'rc'));
  assert.ok(cards.length > 50);
  for (const c of cards) {
    const r = byKey.get(`${c.attrs['data-l']}/${c.attrs['data-i']}`);
    assert.ok(r, 'card names a receipt that exists');
    assert.equal(text(all(c, (n) => hasClass(n, 'claim'))[0]), r.reason);
    const st = all(c, (n) => hasClass(n, 'stamp'))[0];
    assert.equal(st ? text(st) : null, r.verdict);
    const dt = all(c, (n) => n.tag === 'dt');
    const dd = (k) => { const t = dt.find((d) => text(d) === k); return text(t.parent.children[t.parent.children.indexOf(t) + 1]); };
    if (r.rule) assert.equal(dd('rule'), r.rule);
    assert.equal(dd('receipt'), r.receipt);
  }
  for (const h of html.match(/sha256:[0-9a-f]{64}/g) ?? []) assert.ok(recText.includes(h), h);
  for (const s of all(dom, (n) => hasClass(n, 'stamp'))) assert.ok(['VERIFIED', 'CONTRADICTED', 'UNVERIFIABLE'].includes(text(s)));
  const outputs = new Set(rec.output.map((o) => o.text));
  const lines = all(dom, (n) => hasClass(n, 'ln'));
  assert.ok(lines.length > 100);
  for (const l of lines) assert.ok(outputs.has(text(l)), text(l));
  for (const a of all(dom, (n) => hasClass(n, 'ans'))) assert.ok(rec.output.some((o) => o.text.endsWith(text(a).replace(' (struck)', ''))), text(a));
});

test('D7 plan separation: ledger 1 receipts sit only under the branch plan, ledger 0 receipts from step 6 on only under the main plan', () => {
  const planOf = (n) => ancestors(n).find((a) => a.attrs?.['data-p'])?.attrs['data-p'];
  const secOf = (n) => ancestors(n).find((a) => hasClass(a, 'sec'))?.attrs['data-sec'];
  let checked = 0;
  for (const c of all(dom, (n) => n.attrs?.['data-l'] !== undefined && (n.tag === 'article' || n.tag === 'aside' || n.tag === 'ol'))) {
    const l = c.attrs['data-l'], sec = Number(secOf(c));
    if (l === '1') assert.equal(planOf(c), 'branch', `ledger 1 ${c.attrs['data-i']} in step ${sec}`);
    if (l === '0' && sec >= 6) assert.equal(planOf(c), 'main', `ledger 0 ${c.attrs['data-i']} in step ${sec}`);
    checked++;
  }
  assert.ok(checked > 60);
  // the branch is only in steps 6 to 8
  for (const c of all(dom, (n) => n.tag === 'article' && n.attrs['data-l'] === '1')) assert.ok(Number(secOf(c)) >= 6);
});

// ---- D8 ----------------------------------------------------------------------------------------------------------
test('D8 hostile recording text is shown as text; one script, one stylesheet, a CSP with their hashes, no http URL', () => {
  for (const [name, r] of [['fixture', rec], ['hostile', hostile]]) {
    const h = build(r);
    const d = parse(h);
    assert.equal((h.match(/<script/g) ?? []).length, 1, name);
    assert.equal((h.match(/<style/g) ?? []).length, 1, name);
    assert.ok(!/https?:/i.test(h), `${name}: no http URL`);
    assert.ok(!/javascript:\s*[^'"<]*['"]?\s*>/i.test(all(d, (n) => n.attrs?.href).map((n) => n.attrs.href).join('\n')), 'no javascript: href');
    const meta = all(d, (n) => n.tag === 'meta' && n.attrs['http-equiv'] === 'Content-Security-Policy')[0];
    assert.ok(meta, 'CSP meta');
    const sri = (s) => `'sha256-${crypto.createHash('sha256').update(s, 'utf8').digest('base64')}'`;
    const script = text(all(d, (n) => n.tag === 'script')[0]);
    const style = text(all(d, (n) => n.tag === 'style')[0]);
    assert.ok(meta.attrs.content.includes(`script-src ${sri(script)}`));
    assert.ok(meta.attrs.content.includes(`style-src ${sri(style)}`));
    assert.match(meta.attrs.content, /^default-src 'none'; /);
    assert.ok(!/unsafe-/.test(meta.attrs.content));
    // no element and no attribute that could run or load anything
    const allowed = new Set('html head meta title style body a header div svg path span b i nav ol li ul main section h1 h2 h3 h4 h5 p dl dt dd dl details summary pre code figure figcaption table thead tbody tr th td article aside footer script'.split(' '));
    for (const n of walk(d)) {
      if (n.tag === '#root') continue;
      assert.ok(allowed.has(n.tag), `${name}: <${n.tag}>`);
      for (const a of Object.keys(n.attrs)) assert.ok(!/^on/i.test(a) && a !== 'srcdoc' && a !== 'style' && a !== 'src', `${name}: ${n.tag}[${a}]`);
    }
  }
  const h = build(hostile);
  const d = parse(h);
  const body = text(d);
  for (const needle of ['<script>alert(1)</script>', '"><img src=x onerror=alert(document.domain)>', '</script><!-- ]]> <style>*{display:none}</style>', '${x} {{y}}', '‮evil‬', '[x](javascript:alert(1))']) assert.ok(body.includes(needle), needle);
  assert.ok(h.includes('&lt;script&gt;alert(1)&lt;/script&gt;'));
  assert.ok(!h.includes('<img'));
  assert.equal(esc(`<>&"'`), '&lt;&gt;&amp;&quot;&#39;');
  // the title is escaped in <title> and <h1>
  assert.ok(text(all(d, (n) => n.tag === 'title')[0]).includes('<script>alert(1)</script>'));
});

// ---- D10 and the voice rule --------------------------------------------------------------------------------------
const BANNED = /\b(forgot\w*|forget\w*|deleted|erased|purged|clean|compliant|compliance|safe|passed|pass|contained|gone|unlearn\w*|removed|resolved|resolve)\b/gi;
// JS is checked through its string and template literals (an identifier such as path.resolve is not authored prose)
const literals = (src) => (src.match(/'(?:\\.|[^'\\\n])*'|"(?:\\.|[^"\\\n])*"|`(?:\\.|[^`\\])*`/g) ?? []).join('\n');
const authored = {
  'template.html': read('template.html'),
  'demo.js': literals(read('demo.js')),
  'demo.css': read('demo.css'),
  'build-demo.mjs': literals(fs.readFileSync(path.join(site, 'scripts', 'build-demo.mjs'), 'utf8')),
  'demo/page.tsx': fs.readFileSync(path.join(site, 'app', '(docs)', 'demo', 'page.tsx'), 'utf8'),
};
test('D10 wording: no word of the voice list in any authored string; no regulation; no icon, tick or emoji', () => {
  for (const [f, s] of Object.entries(authored)) {
    assert.deepEqual(s.match(BANNED) ?? [], [], f);
    assert.ok(!/\p{Extended_Pictographic}|[✓✔✅☑]/u.test(s), `${f}: no icon, tick or emoji`);
    assert.ok(!/\b(GDPR|CCPA|HIPAA|SOC ?2|EU AI Act|right to erasure|right to be forgotten)\b/i.test(s), `${f}: no regulation named`);
    if (f === 'template.html') assert.ok(!/!/.test(s.replace(/<!--|<!DOCTYPE/g, '')), `${f}: no exclamation mark`);
  }
  // the story captions the page prints are authored too
  const caps = rec.steps.map((s) => s.caption).join('\n');
  assert.deepEqual(caps.match(BANNED) ?? [], [], 'captions');
});

test('D10 HEADER equals the constant in withsay.unlearn, and the page shows the recorded lines', () => {
  const header = rec.output.find((o) => /^Withsay changes no model\./.test(o.text)).text;
  const src = path.join(root, 'crates', 'withsay-unlearn', 'src', 'model.rs');
  if (fs.existsSync(src)) assert.equal(/pub const HEADER: &str = "([^"]+)"/.exec(fs.readFileSync(src, 'utf8'))[1], header);
  assert.ok(text(dom).includes(header));
});

test('D10 the /demo route shows the same HEADER as the constant in withsay.unlearn', () => {
  const header = /const HEADER = '([^']+)'/.exec(authored['demo/page.tsx'])[1];
  assert.equal(header, rec.output.find((o) => /^Withsay changes no model\./.test(o.text)).text);
  const src = path.join(root, 'crates', 'withsay-unlearn', 'src', 'model.rs');
  if (fs.existsSync(src)) assert.equal(/pub const HEADER: &str = "([^"]+)"/.exec(fs.readFileSync(src, 'utf8'))[1], header);
  assert.match(authored['demo/page.tsx'], /sandbox="allow-scripts"/);
  assert.ok(!/allow-same-origin|allow-top-navigation|allow-popups|allow-downloads/.test(authored['demo/page.tsx']));
});

// ---- D9, the half that needs no browser (the browser half is tests/browser, which needs its own npm install) ----
test('D9 static: steps list, live region, radiogroups and arrow keys, focus ring, reduced motion, print, scroll regions, struck text', () => {
  const css = read('demo.css');
  const js = read('demo.js');
  const steps = all(dom, (n) => n.tag === 'ol' && hasClass(n, 'steps'))[0];
  assert.equal(all(steps, (n) => n.tag === 'a').length, 8);
  const live = all(dom, (n) => n.attrs?.id === 'live')[0];
  assert.equal(live.attrs['aria-live'], 'polite');
  assert.equal(live.attrs.role, 'status');
  for (const needle of ['radiogroup', "'role', 'radio'", 'aria-checked', 'ArrowRight', 'ArrowLeft', 'aria-current', 'aria-disabled', 'tabIndex']) assert.ok(js.includes(needle), needle);
  assert.ok(!/innerHTML|outerHTML|insertAdjacentHTML|document\.write|eval\(|new Function/.test(js), 'no markup from script');
  assert.match(css, /:focus-visible\{outline:3px solid var\(--blue\);outline-offset:3px\}/);
  assert.match(css, /scroll-padding-top:\d+px/);
  assert.match(css, /@media \(prefers-reduced-motion:reduce\)\{[^@]*animation:none!important;transition:none!important/);
  assert.match(css, /@media print\{/);
  assert.match(css, /@media \(max-width:900px\)/);
  for (const ms of ['240ms', '140ms', '200ms', '550ms']) assert.ok(css.includes(ms), ms);
  assert.ok(!/opacity|infinite|blur\(|box-shadow|border-radius:[1-9]|linear-gradient/.test(css), 'no fade, loop, blur, shadow, radius or gradient');
  assert.match(css, /\.btn\{[^}]*min-height:40px/);
  const ids = all(dom, (n) => n.attrs?.id).map((n) => n.attrs.id);
  assert.equal(new Set(ids).size, ids.length, 'unique ids');
  // scroll boxes are focusable, named regions with distinct names
  const regions = all(dom, (n) => n.attrs?.role === 'region');
  assert.ok(regions.length >= 4);
  for (const r of regions) assert.ok(r.attrs.tabindex === '0' && r.attrs['aria-label']);
  assert.equal(new Set(regions.map((r) => r.attrs['aria-label'])).size, regions.length, 'region names differ');
  // every stamp and tag carries its word; struck text carries a hidden word and a slip follows it in the same cell
  for (const n of all(dom, (x) => hasClass(x, 'stamp') || hasClass(x, 'tg'))) assert.ok(text(n).trim().length > 2);
  const struck = all(dom, (n) => hasClass(n, 'str'));
  assert.ok(struck.length >= 3);
  for (const st of struck) {
    assert.ok(text(st).endsWith(' (struck)'));
    const kids = [...walk(ancestors(st).find((a) => a.tag === 'td'))];
    assert.ok(kids.findIndex((k) => hasClass(k, 'slip')) > kids.indexOf(st), 'a slip follows the struck figure');
  }
  assert.equal(all(dom, (n) => n.tag === 'h1').length, 1);
  assert.ok(all(dom, (n) => n.tag === 'section' && hasClass(n, 'sec')).every((s) => all(s, (n) => n.tag === 'h2').length === 1));
});

test('the stylesheet has no green hue, no vermilion on a button, and the page says "scripted model" and DECLARED', () => {
  const css = read('demo.css');
  for (const m of css.matchAll(/#([0-9a-f]{6})\b/gi)) {
    const [r, g, b] = [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16) / 255);
    const mx = Math.max(r, g, b), mn = Math.min(r, g, b);
    if (mx - mn < 0.06) continue; // a grey
    const hue = mx === r ? (60 * ((g - b) / (mx - mn)) + 360) % 360 : mx === g ? 60 * (2 + (b - r) / (mx - mn)) : 60 * (4 + (r - g) / (mx - mn));
    assert.ok(hue < 75 || hue > 165, `#${m[1]} has a green hue (${hue.toFixed(0)})`);
  }
  assert.ok(!/\bgreen|lime|teal|mint\b/i.test(css));
  for (const rule of css.matchAll(/([^{}]*\.btn[^{}]*)\{([^}]*)\}/g)) assert.ok(!/var\(--(verm|vt)\)/.test(rule[2]), `vermilion on ${rule[1].trim()}`);
  assert.ok(all(dom, (n) => hasClass(n, 'say')).length >= 8, 'every answer is labelled');
  assert.ok(text(dom).toLowerCase().includes('scripted model'));
  assert.ok(html.includes('class="tg d">DECLARED'));
  assert.ok(!/UNVERIFIABLE[^<]{0,40}(passed|safe|clean)/i.test(html));
});

// ---- sizes (section 3.6; the coordinator adds them to check-budget.mjs) ----------------------------------------
test('sizes stay inside the section 3.6 budget', () => {
  const kb = (n) => n / 1024;
  const bytes = Buffer.byteLength(html);
  const gz = zlib.gzipSync(html).length;
  const js = read('demo.js');
  console.log(`walkthrough ${kb(bytes).toFixed(1)} KB, ${kb(gz).toFixed(1)} KB gzip; demo.js ${kb(Buffer.byteLength(js)).toFixed(1)} KB, ${js.split('\n').length} lines; demo.css ${kb(Buffer.byteLength(read('demo.css'))).toFixed(1)} KB`);
  assert.ok(kb(bytes) <= 300, 'walkthrough 300 KB');
  assert.ok(kb(gz) <= 70, 'walkthrough 70 KB gzip');
  assert.ok(kb(Buffer.byteLength(js)) <= 40 && js.split('\n').length <= 900);
  assert.ok(kb(Buffer.byteLength(read('demo.css'))) <= 16);
  void execFileSync;
});
