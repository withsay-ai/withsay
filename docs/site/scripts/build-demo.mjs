// Builds public/demo/walkthrough.html: one dependency-free static file generated from the recording of
// examples/source-withdrawal-python (docs/design/enterprise-demo.md section 3). Node built-ins only.
//
//   node scripts/build-demo.mjs [--out FILE] [--recording FILE]
//
// Reads data/recordings/source-withdrawal-python.json; falls back to the phase-0 fixture only when that file does not
// exist, says so loudly, and marks the page footer. Same recording, same bytes. A missing key fails the build.
// Every recorded string reaches the page through esc() as text; there is no innerHTML and no JSON island.
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const site = path.resolve(here, '..');
const demoDir = path.join(site, 'demo');
const EXAMPLE = 'source-withdrawal-python';
export const REAL = path.join(site, 'data', 'recordings', `${EXAMPLE}.json`);
export const FIXTURE = path.resolve(site, '..', '..', 'spec', 'recording', 'fixtures', `${EXAMPLE}.json`);

// The closed key list of section 5. `s7.sighting.grounding` is the one optional key (check K).
export const AGENTS = ['support', 'sales', 'finance', 'desk'];
export const REQUIRED_KEYS = [
  's1.source', ...AGENTS.map((a) => `s2.use.${a}`), 's3.lineage', 's3.trace', 's4.plan', 's5.affected',
  's6.approve', 's6.apply.support', 's6.apply.sales', 's6.apply.finance', 's6.channels',
  's7.check1', ...AGENTS.map((a) => `s7.ask.r1.${a}`), 's7.sighting', 's7.check2',
  's7.plan2', ...AGENTS.map((a) => `s7.ask.r2.${a}`), 's7.check3',
  'b.plan', 'b.apply', ...AGENTS.map((a) => `b.ask.${a}`), 'b.check',
  's8.verify', 's8.bundle', 's8.bundle.nokey', 's8.tamper', 's8.restore', 'all.model', 'all.header',
];
export const OPTIONAL_KEYS = ['s7.sighting.grounding'];

// Story knowledge the recording does not carry: the agents' names and the channel each one keeps memory in. The
// channel strings are checked against the recording text at build time and shown only when they occur there.
const WHO = {
  support: ['Support', 'store:mem0:support'],
  sales: ['Sales', 'store:pgvector:sales'],
  finance: ['Finance desk', 'file:finance/MEMORY.md'],
  desk: ['Internal assistant', 'store:langgraph:desk'],
};
const STEPS = [1, 2, 3, 4, 5, 6, 7, 8];
const WORDS = ['CONTRADICTED', 'UNVERIFIABLE', 'VERIFIED'];
const CLS = { VERIFIED: 'v', CONTRADICTED: 'c', UNVERIFIABLE: 'u' };

export const esc = (s) =>
  String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;').replace(/'/g, '&#39;');

// ---------------------------------------------------------------------------------------------------------------
// the recording: keyed steps resolved to lines and receipts
// ---------------------------------------------------------------------------------------------------------------

export class BuildError extends Error {}
const fail = (m) => {
  throw new BuildError(m);
};

export function index(rec) {
  if (rec.schema !== 'withsay-recording/1' || rec.example !== EXAMPLE) fail(`not a ${EXAMPLE} recording`);
  const lines = new Map(rec.output.map((o) => [o.n, o]));
  const keyed = new Map();
  for (const s of rec.steps) {
    if (typeof s.key !== 'string') continue;
    if (keyed.has(s.key)) fail(`duplicate step key ${s.key}`);
    const ls = s.lines.map((n) => lines.get(n) ?? fail(`step ${s.key}: output line ${n} does not exist`));
    const rs = s.receipts.map((ref) => {
      const r = rec.ledgers[ref.ledger]?.receipts.find((x) => x.index === ref.index);
      return r ? { ...r, l: ref.ledger } : fail(`step ${s.key}: receipt ${ref.ledger}/${ref.index} does not exist`);
    });
    keyed.set(s.key, { key: s.key, caption: s.caption, lines: ls, receipts: rs });
  }
  const missing = REQUIRED_KEYS.filter((k) => !keyed.has(k));
  if (missing.length) fail(`recording is missing step keys: ${missing.join(', ')}`);
  return keyed;
}

// ---------------------------------------------------------------------------------------------------------------
// small renderers
// ---------------------------------------------------------------------------------------------------------------

const stampCls = (v) => CLS[v] ?? 's';
const stamp = (v, x = '') => (v ? `<span class="stamp ${stampCls(v)}${x}">${esc(v)}</span>` : '');
const marked = (escaped) => escaped.replace(/\b(CONTRADICTED|UNVERIFIABLE|VERIFIED)\b/g, '<b class="w $1">$1</b>');
const rid = (r) => `r_${String(r.index).padStart(4, '0')}`;
const channelOfExcerpt = (r) => {
  const m = /withheld as (W-\d+): (file|store|ledger) (\S+)/.exec(r.excerpt ?? '');
  return m ? { w: m[1], name: `${m[2]}:${m[3]}` } : null;
};
const routeOf = (r) => /tested route (\S+?)(?::? |$)/.exec(r.reason ?? '')?.[1] ?? /retrieval route (\S+)|resume route (\S+)/.exec(r.excerpt ?? '')?.slice(1).find(Boolean) ?? null;

/** The agent a receipt or line belongs to, from its session prefix or the channel it names; '' when neither. */
function agentOf(text) {
  const m = /^(support|sales|finance|desk)-\d/.exec(text ?? '');
  if (m) return m[1];
  for (const a of AGENTS) if ((text ?? '').includes(WHO[a][1])) return a;
  return '';
}
const agentAttr = (a) => (a ? ` data-agent="${a}"` : '');

function card(r, o = {}) {
  const a = agentOf(r.session) || agentOf(`${r.reason} ${r.excerpt}`);
  const decl = r.rule === 'declared' || r.rule === 'applied_reported';
  const rows = [['probe', r.probe], ['rule', r.rule], ['session', r.session]]
    .filter(([, v]) => v)
    .map(([k, v]) => `<div><dt>${k}</dt><dd>${esc(v)}</dd></div>`);
  if (r.harness) rows.push(`<div><dt>harness</dt><dd>${esc(r.harness)} <span class="tg d">DECLARED</span></dd></div>`);
  if (r.excerpt) rows.push(`<div class="x"><dt>excerpt</dt><dd class="rec">${esc(r.excerpt)}</dd></div>`);
  const det = [['index', r.index], ['receipt', r.receipt], ['kind', r.kind], ['type', r.type], ['time', r.time], ['erratum', r.erratum_id], ['action', r.action]]
    .filter(([, v]) => v !== null && v !== undefined && v !== '')
    .map(([k, v]) => `<dt>${k}</dt><dd>${esc(v)}</dd>`)
    .join('');
  const short = String(r.receipt ?? '').slice(0, 19);
  return (
    `<article class="rc" data-l="${r.l}" data-i="${r.index}"${agentAttr(a)}>` +
    `<p class="rh"><span>${rid(r)}</span><span class="rec">${esc(r.type)}</span>${decl ? '<span class="tg d">DECLARED</span>' : ''}</p>` +
    `<p class="claim rec">${esc(r.reason)}</p><dl class="ev">${rows.join('')}</dl>` +
    `<p class="rf"><span class="hash">${esc(short)}</span>${stamp(r.verdict, ' tilt')}</p>` +
    `<details><summary>Receipt details</summary><dl class="det">${det}</dl><pre class="rec">${esc(r.check_line)}</pre></details></article>`
  );
}

/** An erratum receipt, drawn as a duplicate-yellow slip attached under what it corrects. */
function erratum(r) {
  return `<aside class="slip rec" data-l="${r.l}" data-i="${r.index}"><b>ERRATUM ${esc(r.erratum_id ?? '')}</b> ${esc(r.action ?? '')}. ${esc(r.reason)} <span class="hash">${esc(String(r.receipt ?? '').slice(0, 19))}</span></aside>`;
}
const slip = (head, body) => `<aside class="slip rec"><b>${esc(head)}</b> ${body}</aside>`;
const cardOrSlip = (r) => (r.kind === 'erratum' ? erratum(r) : card(r));

function term(lines, label = 'Printed by the example', tag = 'u') {
  const body = lines.map((l) => `<span class="ln${l.stream === 'stderr' ? ' err' : ''}">${marked(esc(l.text))}</span>`).join('');
  return `<figure class="term"><figcaption><span class="tg ${tag}">UNSIGNED</span> ${esc(label)}</figcaption><pre class="rec">${body}</pre></figure>`;
}
const gap = (title, text) => `<p class="gap"><b>NOT RECORDED</b> <span>${esc(title)} ${esc(text)}</span></p>`;
const cap = (s) => (s?.caption ? `<p class="cap rec">${esc(s.caption)}</p>` : '');

// "never reached:" style lists: header line, then lines indented deeper
function listAfter(lines, header) {
  const i = lines.findIndex((l) => header.test(l.text));
  if (i < 0) return [];
  const out = [];
  for (const l of lines.slice(i + 1)) {
    if (!/^ {5,}\S/.test(l.text)) break;
    out.push(l.text.trim());
  }
  return out;
}

const verdictOf = (rs) => {
  const w = rs.filter((r) => r.type === 'source.withdrawn');
  return w.find((r) => r.verdict === 'CONTRADICTED')?.verdict ?? w.find((r) => r.verdict === 'UNVERIFIABLE')?.verdict ?? null;
};

// ---------------------------------------------------------------------------------------------------------------
// the page
// ---------------------------------------------------------------------------------------------------------------

export function render(rec, opts = {}) {
  const K = index(rec);
  const S = (k) => K.get(k);
  const text = (k) => S(k).lines.map((l) => l.text).join('\n');
  const all = JSON.stringify(rec);
  const known = (name) => all.includes(JSON.stringify(name).slice(1, -1));

  // facts derived from recorded lines; each falls back to nothing when the line has another shape
  const v1line = S('s1.source').lines.find((l) => /v1 text/.test(l.text))?.text ?? '';
  const oldFig = /(\d+%)/.exec(v1line)?.[1] ?? null;
  const agentName = (a) => WHO[a][0];
  const harnessOf = (a) => S(`s2.use.${a}`).receipts[0]?.harness ?? null;

  // an answer as the example printed it: "<session> [scripted model; harness H, declared] grounded on V: <text>"
  function answerBlock(line, post) {
    const m = /^\s*(\S+) \[scripted model; harness ([^,\]]+), declared\] grounded on (\S+?): (.*)$/s.exec(line.text);
    if (!m) return `<figure class="term say"><figcaption><span class="tg u">UNSIGNED</span> Scripted model</figcaption><pre class="rec">${esc(line.text)}</pre></figure>`;
    let t = esc(m[4]);
    if (post && oldFig && m[4].includes(oldFig)) t = t.replace(esc(oldFig), `<span class="str">${esc(oldFig)}<span class="sr"> (struck)</span></span>`);
    return (
      `<figure class="term say"><figcaption><span class="tg u">UNSIGNED</span> Scripted model</figcaption>` +
      `<p class="who rec">${esc(m[1])} grounded on ${esc(m[3])}</p><p class="ans rec">${t}</p></figure>`
    );
  }

  // the agent strip: a table, one column per agent. `keys` maps agent -> step key; extra[agent] = {slips, receipts}
  function strip(keyOf, { post = false, cards = true, extra = {}, label = 'Agents' } = {}) {
    const steps = Object.fromEntries(AGENTS.map((a) => [a, S(keyOf(a))]));
    const th = AGENTS.map((a) => `<th scope="col" data-agent="${a}">${esc(agentName(a))}</th>`).join('');
    const row = (label, f) => `<tr><th scope="row">${label}</th>${AGENTS.map((a) => `<td data-agent="${a}">${f(a)}</td>`).join('')}</tr>`;
    const body = [
      row('Harness', (a) => (harnessOf(a) ? `<span class="rec">${esc(harnessOf(a))}</span> <span class="tg d">DECLARED</span>` : '<span class="sub">not recorded</span>')),
      row('Channel', (a) => (known(WHO[a][1]) ? `<span class="rec">${esc(WHO[a][1])}</span> <span class="tg u">UNSIGNED</span>` : '<span class="sub">not recorded</span>')),
      row('Answer', (a) => {
        const sent = steps[a].receipts.find((r) => r.rule === 'found_in_output');
        const auto = !extra[a]?.slips && sent ? slip('REPLY RECORDED', esc(sent.reason)) : '';
        return `${steps[a].lines[0] ? answerBlock(steps[a].lines[0], post) : ''}${extra[a]?.slips ?? auto}`;
      }),
    ];
    if (cards) {
      body.push(
        row('Receipts', (a) => {
          const seen = new Set();
          return [...steps[a].receipts, ...(extra[a]?.receipts ?? [])]
            .filter((r) => (seen.has(`${r.l}/${r.index}`) ? false : seen.add(`${r.l}/${r.index}`)))
            .map(cardOrSlip)
            .join('');
        }),
      );
    }
    return `<div class="tscroll" tabindex="0" role="region" aria-label="${esc(label)}, one column each"><table class="strip"><thead><tr><th scope="col"><span class="sr">Field</span></th>${th}</tr></thead><tbody>${body.join('')}</tbody></table></div>`;
  }

  // the three lists: acted on, looked at, not reached, derived from receipts
  const fixedNotReached = listAfter(S('s4.plan').lines, /^\s*never reached:/);
  function lists(l, upTo, checkRs, checkLines) {
    const rs = rec.ledgers[l].receipts.filter((r) => r.index <= upTo);
    const acted = rs.filter((r) => r.type === 'subject.withheld' && (r.rule === 'applied' || r.rule === 'applied_reported')).map((r) => ({ ...channelOfExcerpt(r), rule: r.rule }));
    const looked = [...new Set(checkRs.filter((r) => r.type === 'source.withdrawn').map(routeOf).filter(Boolean))];
    const unobs = /unobserved \(declared by the caller\): (.*)$/m.exec(checkLines.map((x) => x.text).join('\n'))?.[1];
    const notr = rs.filter((r) => r.rule === 'not_reached').map((r) => `${channelOfExcerpt(r)?.name ?? 'channel'}: ${r.reason}`);
    const ul = (items) => (items.length ? `<ul>${items.map((x) => `<li class="rec">${x}</li>`).join('')}</ul>` : '<p class="sub">Nothing yet.</p>');
    return (
      `<div class="lists"><section><h4>Acted on</h4>${ul(acted.filter((x) => x.name).map((x) => `${esc(x.name)} (${esc(x.w)}, ${esc(x.rule)})`))}</section>` +
      `<section><h4>Looked at</h4>${ul([...looked.map(esc), ...(unobs ? [`declared, not tested: ${esc(unobs)}`] : [])])}</section>` +
      `<section><h4>Not reached</h4>${ul([...notr.map(esc), ...fixedNotReached.map(esc)])}</section></div>`
    );
  }

  const say = (s) => ` data-say="${esc(s)}"`;
  const earlierContradicted = (l, before) => rec.ledgers[l].receipts.filter((r) => r.verdict === 'CONTRADICTED' && r.index < before).map((r) => ({ ...r, l }));

  // a check: terminal output, the stamp it ends on, its receipts; the last one adds earlier receipts and the lists
  function check(key, n, { after, last }) {
    const s = S(key);
    const word = verdictOf(s.receipts);
    const first = s.receipts[0];
    const l = first?.l ?? 0;
    const decisive = s.receipts.find((r) => r.verdict === word && r.type === 'source.withdrawn');
    const earlier = last && first ? earlierContradicted(l, first.index).filter((r) => !s.receipts.some((x) => x.index === r.index)) : [];
    return (
      `<div class="item chk" data-btn="check"${after ? ` data-after="${after}"` : ''}${say(`Check ${n}: ${word ?? 'recorded'}. ${decisive?.reason ?? ''}`)}>` +
      `<h4>Check ${n} ${word ? `<span class="verdict">${stamp(word, ' big')}</span>` : ''}</h4>${cap(s)}${term(s.lines)}` +
      `<div class="rcs">${s.receipts.map(card).join('')}</div>` +
      (last
        ? `<h5>Earlier in this ledger: CONTRADICTED</h5><div class="rcs">${earlier.map(card).join('') || '<p class="sub">None.</p>'}</div>` +
          lists(l, s.receipts.at(-1).index, s.receipts, s.lines) +
          `<p class="note">A route nobody declared appears in neither the tested routes nor the unobserved list.</p>`
        : '') +
      `</div>`
    );
  }

  // ---- step 6 and 7 panes ----
  const planLines = S('s4.plan').lines.slice(0, Math.max(1, S('s4.plan').lines.findIndex((l) => /never reached:/.test(l.text))));
  const pane6main =
    `<div class="pane" data-p="main"><h3 class="ph">All three known channels</h3>${term(planLines, 'The plan, as printed in step 4')}` +
    `<p class="hint jsonly">Press Approve to show what the ledger recorded.</p>` +
    `<div class="item" data-btn="approve"${say('Plan approved by its hash. Receipts shown: one declared, then one for each channel acted on.')}>` +
    `${cap(S('s6.approve'))}${term(S('s6.approve').lines)}<div class="rcs">${[...S('s6.approve').receipts, ...S('s6.apply.finance').receipts, ...S('s6.apply.support').receipts, ...S('s6.apply.sales').receipts, ...S('s6.channels').receipts].map(card).join('')}</div>` +
    `${term(S('s6.apply.finance').lines.concat(S('s6.apply.support').lines, S('s6.apply.sales').lines, S('s6.channels').lines), 'Printed by the example')}` +
    `${lists(0, S('s6.channels').receipts[0]?.index ?? 0, [], [])}</div></div>`;
  const pane6branch =
    `<div class="pane" data-p="branch"><h3 class="ph">If the sales store is held back</h3>${term(S('b.plan').lines, 'The plan of the held-back run')}` +
    `<p class="hint jsonly">Press Approve to show what the ledger recorded.</p>` +
    `<div class="item" data-btn="approve"${say('Plan approved by its hash. Receipts shown for the held-back run.')}>` +
    `${term(S('b.apply').lines)}<div class="rcs">${S('b.apply').receipts.map(card).join('')}</div>${lists(1, S('b.apply').receipts.at(-1)?.index ?? 0, [], [])}</div></div>`;

  const sight = S('s7.sighting');
  const sightG = K.get('s7.sighting.grounding');
  const desk1 = {
    desk: {
      receipts: [...sight.receipts, ...(sightG?.receipts ?? [])],
      slips: slip('SENT BACK', sight.lines.slice(1).map((l) => esc(l.text.trim())).join(' ')),
    },
  };
  const noticeBase = 'The guard matched the figure word for word. A paraphrase, a translation or other units would not have been sighted.';
  const notice = `<p class="note">${noticeBase} Withsay did not find the store: it sighted an answer that repeated the figure, and the operator then named the store.</p>`;
  const noticeB = `<p class="note">${noticeBase} In this run the sales store was left out of the plan and the sighting is what showed it.</p>`;
  const deskSight = sight.lines.find((l) => /^ok/.test(l.text));
  const paneBefore =
    `<div class="pane" data-p="both" data-m="before"><h3 class="ph">Before: the four answers of step 2</h3>${strip((a) => `s2.use.${a}`, { cards: false, label: 'Agents before the plan' })}` +
    `<p class="note">No withholding exists yet; no check has run.</p></div>`;
  const askMain = (r) => `<div class="item" data-btn="ask"${r === 'r2' ? ' data-after="plan2"' : ''}${say(r === 'r1' ? 'The four agents were asked again. Three state the new figure. The internal assistant repeats the old one; the guard recorded it as contradicted and sent the answer back.' : 'The four agents were asked again after round 2. All four state the new figure.')}>${strip((a) => `s7.ask.${r}.${a}`, { post: true, extra: r === 'r1' ? desk1 : {}, label: r === 'r1' ? 'Agents after round 1' : 'Agents after round 2' })}${r === 'r1' ? `${deskSight ? `<div class="term-wrap">${term([deskSight])}</div>` : ''}${notice}` : ''}</div>`;
  const paneR1 =
    `<div class="pane" data-p="main" data-m="r1"><h3 class="ph">After round 1</h3><p class="hint jsonly">Press Run the check or Ask the agents again.</p>` +
    `${check('s7.check1', 1, {})}${askMain('r1')}${check('s7.check2', 2, { after: 'ask' })}</div>`;
  const plan2 = S('s7.plan2');
  const paneR2 =
    `<div class="pane" data-p="main" data-m="r2"><h3 class="ph">After round 2</h3><p class="hint jsonly">Press Approve round 2 to show the second plan.</p>` +
    `<div class="item" data-btn="plan2"${say('Round 2 approved: a second plan, a new hash and a second withholding.')}>${cap(plan2)}${term(plan2.lines)}<div class="rcs">${plan2.receipts.map(card).join('')}</div></div>` +
    `${askMain('r2')}${check('s7.check3', 3, { after: 'ask', last: true })}</div>`;
  const paneBranch =
    `<div class="pane" data-p="branch" data-m="r1"><h3 class="ph">After the plan that held back the sales store</h3><p class="hint jsonly">Press Ask the agents again.</p>` +
    `<div class="item" data-btn="ask"${say('The four agents were asked again in the held-back run. Sales and the internal assistant repeat the old figure and were sighted.')}>${strip((a) => `b.ask.${a}`, { post: true, label: 'Agents in the held-back run' })}${noticeB}</div>` +
    `${check('b.check', 1, { after: 'ask', last: true })}</div>`;

  // ---- step 8 ----
  const rel = (p) => path.posix.relative('demo', p);
  const arts = rec.artifacts ?? [];
  for (const a of arts) if (!/^[A-Za-z0-9][A-Za-z0-9._/-]*$/.test(a.path) || a.path.includes('..')) fail(`artifact ${a.key}: unsafe path`);
  const pack = arts.find((a) => a.kind === 'pack');
  const lineages = arts.filter((a) => a.kind === 'lineage');
  const lin = lineages.length
    ? lineages.map((a) => `<li><a href="${esc(rel(a.path))}" class="nf">Open the lineage of ${esc(a.subject ?? a.key)}</a></li>`).join('')
    : '<li class="sub">The lineage viewer file is not part of this build.</li>';
  const withholding = lineages.some((a) => /withholding/.test(a.key))
    ? ''
    : '<li class="sub">A lineage of the withholding itself: not available in this version.</li>';
  const cmds = [
    ['withsay verify ledger --key key.pub', 's8.verify'],
    ['withsay lineage --check-bundle bundle-source --key key.pub', 's8.bundle'],
    ['withsay lineage --check-bundle bundle-source', 's8.bundle.nokey'],
  ];
  const step8 =
    `<ol class="cmds">${cmds.map(([c, k]) => `<li><p><code class="cmd">${esc(c)}</code></p><details open><summary>Recorded output</summary>${cap(S(k))}${term(S(k).lines)}</details></li>`).join('')}</ol>` +
    `<div class="tamper"><p class="fl">One changed byte</p><div data-ctl="tamper"></div><div class="tamper-out">${cap(S('s8.tamper'))}${term(S('s8.tamper').lines)}</div></div>` +
    `<h3>A dry run of restore</h3>${term(S('s8.restore').lines)}`;
  const stepNo = (key) => (key.startsWith('b.') ? (/^b\.(plan|apply)$/.test(key) ? 6 : 7) : /^s(\d)/.test(key) ? Number(key[1]) : null);
  const stepOf = new Map();
  for (const [k, v] of K) for (const r of v.receipts) if (stepNo(k) && !stepOf.has(`${r.l}/${r.index}`)) stepOf.set(`${r.l}/${r.index}`, stepNo(k));
  const ledgerRows = (l) =>
    `<ol class="tl" data-l="${l}">${rec.ledgers[l].receipts
      .map((r) => `<li data-i="${r.index}"${stepOf.has(`${l}/${r.index}`) ? ` data-s="${stepOf.get(`${l}/${r.index}`)}"` : ''}><span class="ix">${r.index}</span> <span class="rec">${esc(r.type)}</span> ${stamp(r.verdict)} <span class="rec">${esc(r.rule ?? r.action ?? '')}</span> <span class="time">${esc(r.time)}</span></li>`)
      .join('')}</ol>`;
  const timeline = rec.ledgers
    .slice(0, 2)
    .map((L, l) => `<div class="pane" data-p="${l ? 'branch' : 'main'}"><div data-ctl="tl" data-l="${l}" data-max="${L.receipts.length - 1}"></div>${ledgerRows(l)}</div>`)
    .join('');

  // ---- stubs ----
  const count = (rs, f) => rs.filter(f).length;
  const s2r = AGENTS.flatMap((a) => S(`s2.use.${a}`).receipts);
  const s6r = [...S('s6.approve').receipts, ...S('s6.apply.finance').receipts, ...S('s6.apply.support').receipts, ...S('s6.apply.sales').receipts, ...S('s6.channels').receipts];
  const aff = /(\d+) sessions grounded on this version; (\d+) channels/.exec(text('s5.affected'));
  const plan = /(\d+) occurrences/.exec(text('s4.plan'));
  const entries = /before and after the plan: (\d+) and (\d+)/.exec(text('s4.plan'));
  const uses = /(\d+) use nodes/.exec(text('s3.lineage'));
  const last = S('s7.check3');
  const lastB = S('b.check');
  const routes = (c) => new Set(c.receipts.map(routeOf).filter(Boolean)).size;
  const facts = {
    1: ['0 LEDGER ENTRIES', 'NOT RECORDED'],
    2: [`${s2r.length} RECEIPTS`, `${count(s2r, (r) => r.verdict === 'VERIFIED')} VERIFIED`, `${AGENTS.length} HARNESSES DECLARED`],
    3: [uses ? `${uses[1]} USES` : 'USES', 'STORE COPIES NOT RECORDED'],
    4: [plan ? `${plan[1]} OCCURRENCES` : 'PLAN', entries ? `${Number(entries[2]) - Number(entries[1])} ENTRIES ADDED` : 'NO ENTRY ADDED'],
    5: aff ? [`${aff[1]} SESSIONS`, `${aff[2]} CHANNELS`] : ['SESSIONS AND CHANNELS'],
    6: [`${s6r.length} RECEIPTS`, `${count(s6r, (r) => r.verdict === 'VERIFIED')} VERIFIED`, `${count(s6r, (r) => r.rule === 'not_reached')} CHANNEL NOT REACHED`],
    7: [`${routes(last)} ROUTES TESTED`, `${verdictOf(last.receipts) ?? 'RECORDED'}`, `${earlierContradicted(0, 1e9).length} CONTRADICTED`],
    8: ['3 COMMANDS', `EXIT ${/exits? (\d+)/.exec(text('s8.tamper'))?.[1] ?? '4'} ON ONE CHANGED BYTE`],
  };
  const factsB = {
    6: [`${S('b.apply').receipts.length} RECEIPTS`, `${count(S('b.apply').receipts, (r) => r.verdict === 'VERIFIED')} VERIFIED`, `${count(S('b.apply').receipts, (r) => r.rule === 'not_reached')} CHANNEL NOT REACHED`],
    7: [`${routes(lastB)} ROUTES TESTED`, `${verdictOf(lastB.receipts) ?? 'RECORDED'}`, `${earlierContradicted(1, 1e9).length} CONTRADICTED`],
  };
  const ul = (a, plan) => `<ul class="facts${plan === 'branch' ? ' jsonly' : ''}"${plan ? ` data-p="${plan}"` : ''}>${a.map((f) => `<li class="rec">${esc(f)}</li>`).join('')}</ul>`;

  const metaRow = (k, v) => `<div><dt class="fl">${k}</dt><dd class="rec">${esc(v)}</dd></div>`;
  const stat = (n, label) => `<p class="stat"><b>${esc(n)}</b> <span>${label}</span></p>`;
  const slots = {
    csp: () => '',
    title: () => esc(rec.title),
    lead: () => esc(rec.problem),
    header: () => S('all.header').lines.map((l) => `<p class="rec">${esc(l.text)}</p>`).join(''),
    meta: () =>
      [metaRow('Example', rec.example), metaRow('Command', rec.command), metaRow('withsay', rec.withsay), metaRow('Recorded', rec.recorded), metaRow('Exit', rec.exit), metaRow('Ledgers', rec.ledgers.map((L) => `${L.receipts.length} receipts`).join(' and '))].join(''),
    footer: () =>
      `Recorded from <code>${esc(rec.example)}</code> with withsay <code>${esc(rec.withsay)}</code> on ${esc(rec.recorded)}. Regenerated and compared in CI.` +
      (opts.fixture ? ' <b class="fixture">Built from the fixture: this is hand-written sample data, not a recording.</b>' : ''),
    fixture: () => (opts.fixture ? '<p class="note fixture"><b>BUILT FROM THE FIXTURE</b> This page shows hand-written sample data, not a recording of the example.</p>' : ''),
    'facts': (n) => ul(facts[n], n === '6' || n === '7' ? 'main' : '') + (factsB[n] ? ul(factsB[n], 'branch') : ''),
    term: (k) => `${cap(S(k))}${term(S(k).lines)}`,
    s2: () => strip((a) => `s2.use.${a}`, { label: 'Agents in step 2' }),
    s3links: () => `<ul class="links">${lin}${withholding}</ul>`,
    s5: () => (aff ? stat(aff[1], 'sessions grounded on this version') + stat(aff[2], 'channels given to the plan') : ''),
    s6: () => pane6main + pane6branch,
    s7: () => paneBefore + paneR1 + paneR2 + paneBranch,
    s8: () => step8,
    pack: () =>
      pack
        ? `<p><a class="btn p nf" href="${esc(rel(pack.path))}" download>Download the pack</a></p><p class="sub rec">pack.zip: ${esc(pack.bytes)} bytes, sha256 ${esc(pack.sha256)}</p>`
        : '<p class="sub">The evidence pack is not part of this build.</p>',
    timeline: () => timeline,
    lists8: () =>
      `<div class="pane" data-p="main">${lists(0, last.receipts.at(-1).index, last.receipts, last.lines)}</div>` +
      `<div class="pane" data-p="branch">${lists(1, lastB.receipts.at(-1).index, lastB.receipts, lastB.lines)}</div>`,
    model: () => `${term(S('all.model').lines)}`,
    oldfig: () => esc(oldFig ?? 'old'),
  };
  return { slots, K };
}

// ---------------------------------------------------------------------------------------------------------------
// assembly
// ---------------------------------------------------------------------------------------------------------------

const b64 = (f) => fs.readFileSync(path.join(demoDir, 'fonts', f)).toString('base64');
const FACES = [
  ['Libre Franklin', 300, 'lf-300'], ['Libre Franklin', 400, 'lf-400'], ['Libre Franklin', 700, 'lf-700'], ['Libre Franklin', 800, 'lf-800'],
  ['Sometype Mono', 400, 'sm-400'], ['Sometype Mono', 700, 'sm-700'],
];
function fontCss() {
  const head = '/* Libre Franklin and Sometype Mono, Latin subsets, SIL Open Font License 1.1; licence texts are in docs/site/demo/fonts. */\n';
  return head + FACES.map(([f, w, file]) => `@font-face{font-family:"${f}";font-style:normal;font-weight:${w};font-display:swap;src:url(data:font/woff2;base64,${b64(`${file}.woff2`)}) format("woff2")}`).join('\n') + '\n';
}
const sha = (s) => `'sha256-${crypto.createHash('sha256').update(s, 'utf8').digest('base64')}'`;

export function build(rec, { fixture = false, template, css, js } = {}) {
  template ??= fs.readFileSync(path.join(demoDir, 'template.html'), 'utf8');
  css ??= fs.readFileSync(path.join(demoDir, 'demo.css'), 'utf8');
  js ??= fs.readFileSync(path.join(demoDir, 'demo.js'), 'utf8');
  const { slots } = render(rec, { fixture });
  const style = fontCss() + css;
  const csp = `default-src 'none'; script-src ${sha(js)}; style-src ${sha(style)}; img-src data:; font-src data:; base-uri 'none'; form-action 'none'`;
  slots.csp = () => esc(csp);
  slots.style = () => style;
  slots.script = () => js;
  // one pass: slot output is never scanned again, so recorded text cannot name a slot
  return template.replace(/<!--@([a-z0-9]+)(?: ([^>]*?))?-->/g, (_, name, arg) => {
    const f = slots[name];
    if (!f) fail(`template names an unknown slot "${name}"`);
    return f(arg);
  });
}

export function main(argv = process.argv.slice(2)) {
  const flag = (n) => argv.includes(n) ? argv[argv.indexOf(n) + 1] : undefined;
  const explicit = flag('--recording');
  const file = explicit ?? (fs.existsSync(REAL) ? REAL : FIXTURE);
  const fixture = !explicit && file === FIXTURE;
  if (fixture) {
    const bar = '='.repeat(100);
    console.error(`${bar}\nbuild-demo: ${path.relative(process.cwd(), REAL)} does not exist.\nbuild-demo: BUILDING THE WALKTHROUGH FROM THE FIXTURE (hand-written sample data). The page footer says so.\n${bar}`);
  }
  let html;
  try {
    html = build(JSON.parse(fs.readFileSync(file, 'utf8')), { fixture });
  } catch (e) {
    if (e instanceof BuildError) {
      console.error(`build-demo: ${e.message}`);
      process.exit(1);
    }
    throw e;
  }
  const out = flag('--out') ?? path.join(site, 'public', 'demo', 'walkthrough.html');
  fs.mkdirSync(path.dirname(out), { recursive: true });
  fs.writeFileSync(out, html);
  console.log(`build-demo: wrote ${path.relative(process.cwd(), out)} (${(Buffer.byteLength(html) / 1024).toFixed(0)} KB) from ${fixture ? 'the fixture' : path.relative(process.cwd(), file)}`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) main();
