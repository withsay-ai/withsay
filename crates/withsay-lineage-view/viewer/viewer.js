// Withsay lineage viewer: hand-written, dependency-free, not minified (design section 9.6).
// The page is complete without this file: the trail, the outline, the evidence and the walkthrough
// list are all static. This file only adds selection, the walkthrough, edges between the columns,
// the view tabs, the theme button and the logo replay. Ledger text is only ever written with
// textContent. Pure logic is at the top (loadable with no DOM); the DOM part is guarded at the bottom.
'use strict';

var STAGES = ['origin', 'found', 'action', 'output', 'now'];
var VIEWS = ['trail', 'outline', 'evidence'];
var THEMES = ['light', 'dark'];
var AUTO_MS = 4200;
var SVG_NS = 'http://www.w3.org/2000/svg';
var EDGE_WORDS = {
  made_in: 'made in', judged: 'judged by', corrected_by: 'corrected by', acted: 'acted through',
  struck_at: 'struck at', found_at: 'found at', copied_from: 'copied from', same_place: 'same place as',
  seen_again: 'seen again in', checked_against: 'checked against', uses_claim: 'uses claim',
  declares: 'declares', checked_on: 'checked on', control_for: 'control for',
  declared_untested: 'declared not tested on', gap: 'has a gap', folds: 'folds'
};
var STANDING_WORDS = {
  recorded: 'SIGNED', local: 'UNSIGNED', declared: 'DECLARED', derived: 'SUMMARY',
  not_observed: 'NOT OBSERVED', undecided: 'CHECKED, NOTHING DECIDED', not_tested: 'NOT TESTED',
  not_recorded: 'NOT RECORDED', not_shown: 'NOT SHOWN'
};
var STANDING_CLASS = {
  recorded: 's', local: 'u', declared: 'd', derived: 'm', not_observed: 'm', undecided: 'm',
  not_tested: 'm', not_recorded: 'm', not_shown: 'm'
};

// Invisible and control characters are shown as \u{XXXX} (the page already did this; belt and braces).
var HAZARD = new RegExp('[' + [[0, 8], [11, 12], [14, 31], [127, 159], [6158, 6158], [8203, 8207], [8232, 8238], [8288, 8292], [8294, 8297], [65279, 65279]].map(function (r) { return '\\u' + ('0000' + r[0].toString(16)).slice(-4) + '-\\u' + ('0000' + r[1].toString(16)).slice(-4); }).join('') + ']', 'g');
function vis(s) {
  return String(s).replace(HAZARD, function (c) {
    return '\\u{' + c.charCodeAt(0).toString(16).toUpperCase() + '}';
  });
}

function isInt(v) {
  return typeof v === 'number' && isFinite(v) && Math.floor(v) === v && v >= 0;
}

function clamp(v, lo, hi) { return Math.max(lo, Math.min(hi, v)); }

function initState() {
  return { view: 'trail', sel: null, step: -1, playing: false, theme: null };
}

function cloneState(s) {
  var o = {};
  for (var key in s) { if (Object.prototype.hasOwnProperty.call(s, key)) { o[key] = s[key]; } }
  return o;
}

// One transition of the page. `doc` bounds the numbers; nothing here touches the DOM.
function reduce(state, a, doc) {
  var s = cloneState(state);
  var n = doc ? doc.nodes.length : 0;
  var steps = doc ? doc.story.length : 0;
  switch (a && a.t) {
    case 'select':
      // while the walkthrough runs, the walkthrough owns the highlight
      if (!isInt(a.k) || (doc && a.k >= n) || s.step >= 0) { return s; }
      s.sel = s.sel === a.k ? null : a.k;
      return s;
    case 'clear':
      s.sel = null;
      return s;
    case 'view':
      if (VIEWS.indexOf(a.v) >= 0) { s.view = a.v; }
      return s;
    case 'go':
      // go to step n; anything below zero leaves the walkthrough
      if (typeof a.n !== 'number' || !isFinite(a.n)) { return s; }
      if (a.n < 0) { s.step = -1; s.playing = false; return s; }
      if (!steps) { return s; }
      s.step = clamp(Math.floor(a.n), 0, steps - 1);
      s.sel = null;
      return s;
    case 'step':
      if (!steps || typeof a.d !== 'number') { return s; }
      s.step = clamp(s.step + Math.sign(a.d), 0, steps - 1);
      s.sel = null;
      return s;
    case 'play':
      // auto-play only exists inside the walkthrough
      s.playing = !!a.v && s.step >= 0 && s.step < steps - 1;
      return s;
    case 'theme':
      s.theme = THEMES.indexOf(a.v) >= 0 ? a.v : null;
      return s;
    case 'reset':
      return initState();
    default:
      return state;
  }
}

function indexOfIds(doc) {
  var m = {};
  doc.nodes.forEach(function (n, k) { m[n.id] = k; });
  return m;
}

// Ancestors and descendants over edges, plus the node itself, ascending.
function chain(doc, k) {
  var ids = indexOfIds(doc);
  var fwd = doc.nodes.map(function () { return []; });
  var back = doc.nodes.map(function () { return []; });
  doc.edges.forEach(function (e) {
    var a = ids[e.from], b = ids[e.to];
    if (a === undefined || b === undefined) { return; }
    fwd[a].push(b);
    back[b].push(a);
  });
  var seen = {};
  seen[k] = true;
  [fwd, back].forEach(function (adj) {
    var queue = [k], seenDir = {};
    seenDir[k] = true;
    while (queue.length) {
      var x = queue.shift();
      adj[x].forEach(function (y) {
        if (!seenDir[y]) { seenDir[y] = true; seen[y] = true; queue.push(y); }
      });
    }
  });
  return Object.keys(seen).map(Number).sort(function (a, b) { return a - b; });
}

function field(n, name) {
  var f = (n.fields || []).filter(function (x) { return x[0] === name; })[0];
  return f ? f[1] : null;
}

function hasTag(n, names) {
  return (n.tags || []).some(function (t) { return names.indexOf(t) >= 0; });
}

// [word, class] of the stamp a node carries, or null; the same rule as the page.
function stampOf(n) {
  if (hasTag(n, ['CONTRADICTED'])) { return ['CONTRADICTED', 'c']; }
  if (hasTag(n, ['leak_marker', 'leak_tagged'])) { return ['FOUND', 'c']; }
  if (hasTag(n, ['VERIFIED', 'control_found'])) { return ['VERIFIED', 'v']; }
  if (n.standing === 'not_observed') { return ['UNWITNESSED', 's']; }
  return null;
}

// `2026-12-10T09:20:11Z` becomes `2026-12-10 09:20 UTC`; anything else is shown as it is.
function when(doc, n) {
  var owner = doc.nodes.filter(function (x) { return x.seq === n.seq && x.evidence && x.evidence.length; })[0];
  var ev = owner ? doc.evidence.filter(function (e) { return e.n === owner.evidence[0]; })[0] : null;
  if (!ev || !ev.time || ev.time_basis === 'none' || ev.time.indexOf('1970-01-01T00:00:00') === 0) { return null; }
  var m = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2}):\d{2}Z$/.exec(ev.time);
  return m ? m[1] + ' ' + m[2] + ' UTC' : ev.time;
}

function parseFragment(h) {
  var out = {};
  String(h || '').replace(/^#/, '').split('&').forEach(function (part) {
    var i = part.indexOf('=');
    if (i < 0) { return; }
    var key = part.slice(0, i), val = part.slice(i + 1);
    if (key === 'n' && /^[0-9]{1,6}$/.test(val)) { out.sel = Number(val); }
    if (key === 'view' && VIEWS.indexOf(val) >= 0) { out.view = val; }
    if (key === 'step' && /^[0-9]{1,6}$/.test(val)) { out.step = Number(val); }
    if (key === 'theme' && THEMES.indexOf(val) >= 0) { out.theme = val; }
  });
  return out;
}

function formatFragment(s) {
  var parts = [];
  if (s.sel !== null) { parts.push('n=' + s.sel); }
  if (s.view !== 'trail') { parts.push('view=' + s.view); }
  if (s.step >= 0) { parts.push('step=' + s.step); }
  if (s.theme) { parts.push('theme=' + s.theme); }
  return parts.join('&');
}

// ---------------------------------------------------------------------------------------------
// DOM part
// ---------------------------------------------------------------------------------------------

function boot() {
  var island = document.getElementById('withsay-lineage');
  var doc;
  try { doc = JSON.parse(island.textContent); } catch (err) { return; }
  if (!doc || doc.schema !== 'withsay-lineage/1') { return; }
  var root = document.documentElement;
  root.classList.add('js');
  var N = doc.nodes.length;
  var ids = indexOfIds(doc);
  var story = doc.story;
  var reduced = false;
  try { reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches; } catch (err) { reduced = false; }
  var phone = false;
  try { phone = window.matchMedia('(max-width: 760px)').matches; } catch (err) { phone = false; }

  var $ = function (id) { return document.getElementById(id); };
  var el = function (tag, cls, txt) {
    var e = document.createElement(tag);
    if (cls) { e.setAttribute('class', cls); }
    if (txt !== undefined && txt !== null) { e.textContent = vis(txt); }
    return e;
  };
  var svgEl = function (tag, attrs) {
    var e = document.createElementNS(SVG_NS, tag);
    Object.keys(attrs).forEach(function (a) { e.setAttribute(a, attrs[a]); });
    return e;
  };

  // ---- what the static page already holds ----
  var trail = $('wl-graph');
  var rtxt = $('wl-rtxt');
  var live = $('wl-live');
  var rowEl = [];                // node index -> its row button
  var stackOf = [];              // node index -> its <details>
  var items = [];                // { el, ids } for every row and every stack summary
  Array.prototype.forEach.call(document.querySelectorAll('#wl-graph button[data-node]'), function (b) {
    var k = Number(b.getAttribute('data-node'));
    rowEl[k] = b;
    items.push({ el: b, ids: [k] });
  });
  var stacks = Array.prototype.slice.call(document.querySelectorAll('#wl-graph details.stkd'));
  stacks.forEach(function (d, si) {
    var members = d.getAttribute('data-members').split(',').map(Number);
    members.forEach(function (k) { stackOf[k] = si; });
    items.push({ el: d.querySelector('summary'), ids: members, stack: si });
  });
  // every control the page carries disabled until this script runs
  Array.prototype.forEach.call(document.querySelectorAll('button[data-node], #wl-brand'), function (b) { b.disabled = false; });

  // ---- state ----
  var state = initState();
  var frag = {};
  try { frag = parseFragment(window.location.hash); } catch (err) { frag = {}; }
  if (isInt(frag.sel) && frag.sel < N && doc.nodes[frag.sel].kind !== 'gap') { state.sel = frag.sel; }
  if (frag.view) { state.view = frag.view; } else if (phone) { state.view = 'outline'; }
  if (isInt(frag.step) && frag.step < story.length) { state = reduce(state, { t: 'go', n: frag.step }, doc); }
  if (frag.theme) { state.theme = frag.theme; }
  var timer = null;
  var pos = [];
  var edgeSvg = null;
  var edgeObjs = [];
  var frame = 0;

  var play = $('wl-play'), prev = $('wl-prev'), next = $('wl-next'), auto = $('wl-auto'), exit = $('wl-exit'), clr = $('wl-clear');
  var tabs = Array.prototype.slice.call(document.querySelectorAll('#wl-tabs button'));
  var home = Array.prototype.slice.call(rtxt.childNodes);

  var announce = function (msg) { live.textContent = vis(msg); };

  function stackOpen(si) { return stacks[si].open; }
  function keyOf(k) { return stackOf[k] !== undefined && !stackOpen(stackOf[k]) ? 's' + stackOf[k] : k; }

  // ---- edges: ruled lines at right angles, out of the source, along a gutter, into the target ----
  function measure() {
    if (!trail || !N || trail.offsetParent === null) { return; }
    var r0 = trail.getBoundingClientRect();
    pos = {};
    function rect(e, col) {
      var r = e.getBoundingClientRect();
      return { x: r.left - r0.left, y: r.top - r0.top, w: r.width, h: r.height, col: col };
    }
    doc.nodes.forEach(function (n, k) {
      if (!rowEl[k]) { return; }
      var col = STAGES.indexOf(n.stage);
      var key = keyOf(k);
      if (typeof key === 'string') {
        if (!pos[key]) { pos[key] = rect(items.filter(function (i) { return i.stack === stackOf[k]; })[0].el, col); }
      } else {
        pos[key] = rect(rowEl[k], col);
      }
    });
    drawEdges(r0.width, r0.height);
    paint();
  }

  function drawEdges(W, H) {
    if (edgeSvg && edgeSvg.parentNode) { edgeSvg.parentNode.removeChild(edgeSvg); }
    edgeObjs = [];
    edgeSvg = svgEl('svg', { 'class': 'edges', width: W, height: H, viewBox: '0 0 ' + W + ' ' + H, 'aria-hidden': 'true' });
    trail.insertBefore(edgeSvg, trail.firstChild);
    var agg = {}, order = [];
    doc.edges.forEach(function (e) {
      var a = ids[e.from], b = ids[e.to];
      if (a === undefined || b === undefined || e.kind === 'gap') { return; }
      if (doc.nodes[a].kind === 'gap' || doc.nodes[b].kind === 'gap') { return; }
      var ka = keyOf(a), kb = keyOf(b);
      if (ka === kb || !pos[ka] || !pos[kb]) { return; }
      var key = ka + '>' + kb;
      if (!agg[key]) { agg[key] = { a: pos[ka], b: pos[kb], ka: ka, kb: kb, list: [] }; order.push(key); }
      agg[key].list.push([a, b]);
    });
    var outN = {}, inN = {}, oi = {}, ii = {}, lane = {};
    order.forEach(function (key) {
      outN[agg[key].ka] = (outN[agg[key].ka] || 0) + 1;
      inN[agg[key].kb] = (inN[agg[key].kb] || 0) + 1;
    });
    order.sort(function (x, y) { return agg[x].b.y - agg[y].b.y; });
    order.forEach(function (key) {
      var g = agg[key], a = g.a, b = g.b;
      var no = outN[g.ka], ni = inN[g.kb];
      var jo = oi[g.ka] || 0; oi[g.ka] = jo + 1;
      var ji = ii[g.kb] || 0; ii[g.kb] = ji + 1;
      var bus = no > 3 || ni > 3;
      var ya = a.y + Math.min(a.h, 40) * (no > 1 && no <= 3 ? (jo + 1) / (no + 1) : 0.5);
      var yb = b.y + Math.min(b.h, 40) * (ni > 1 && ni <= 3 ? (ji + 1) / (ni + 1) : 0.5);
      var x1, x2, gx, n, ln;
      if (b.col > a.col) {
        x1 = a.x + a.w; x2 = b.x;
        n = lane[b.col] || 0; lane[b.col] = n + 1;
        gx = bus ? x2 - 12 : x2 - 9 - (n % 5) * 6;
      } else if (b.col < a.col) {
        x1 = a.x; x2 = b.x + b.w;
        n = lane['r' + b.col] || 0; lane['r' + b.col] = n + 1;
        gx = x2 + 9 + (n % 5) * 6;
      } else {
        x1 = a.x + a.w; x2 = b.x + b.w;
        n = lane['s' + a.col] || 0; lane['s' + a.col] = n + 1;
        gx = x1 + 9 + (n % 5) * 6;
      }
      var d = 'M' + x1 + ' ' + ya + ' H' + gx + ' V' + yb + ' H' + x2;
      var path = svgEl('path', { d: d, 'class': Math.abs(b.col - a.col) > 1 ? 'far' : '' });
      var dot = svgEl('rect', { x: x2 - 3, y: yb - 3, width: 6, height: 6, 'class': 'off' });
      edgeSvg.appendChild(path);
      edgeSvg.appendChild(dot);
      var label = null;
      if (g.list.length > 1) {
        label = svgEl('text', { x: (x1 + x2) / 2, y: (ya + yb) / 2 + 3, 'class': 'off' });
        label.textContent = '\u00d7' + g.list.length;
        edgeSvg.appendChild(label);
      }
      edgeObjs.push({ path: path, dot: dot, label: label, pairs: g.list });
    });
  }

  // ---- the reader: how to read, the selected item, the walkthrough ----
  function inspector(k) {
    var n = doc.nodes[k];
    var st = stampOf(n);
    var box = el('div');
    box.appendChild(el('p', 'big', n.label));
    var rels = el('div', 'rels');
    if (st) { rels.appendChild(el('span', 'stamp ' + st[1], st[0])); }
    rels.appendChild(el('span', 'tg ' + (STANDING_CLASS[n.standing] || 'm'), STANDING_WORDS[n.standing] || n.standing));
    var ng = chain(doc, k).filter(function (i) {
      var g = doc.nodes[i];
      return g.kind === 'gap' && field(g, 'code') !== 'files_not_reread' && field(g, 'code') !== 'other_ledgers';
    }).length;
    var t = when(doc, n);
    rels.appendChild(el('span', 'fl', n.kind + ' \u00b7 ledger #' + n.seq + (t ? ' \u00b7 ' + t : '') + (ng ? ' \u00b7 ' + ng + ' not recorded' : '')));
    box.appendChild(rels);
    var links = [];
    doc.edges.forEach(function (e) {
      if (e.kind === 'gap' || (e.from !== n.id && e.to !== n.id)) { return; }
      var out = e.from === n.id;
      var o = doc.nodes[ids[out ? e.to : e.from]];
      if (o && o.kind !== 'gap') { links.push({ k: ids[out ? e.to : e.from], w: (EDGE_WORDS[e.kind] || e.kind) + (out ? ' \u2192' : ' \u2190') }); }
    });
    if (links.length) {
      var rl = el('div', 'rels');
      links.slice(0, 8).forEach(function (r) {
        var b = el('button', 'rel');
        b.setAttribute('type', 'button');
        b.appendChild(el('span', 'k', r.w));
        b.appendChild(el('span', 'v', doc.nodes[r.k].label));
        b.addEventListener('click', function () { choose(r.k, true); });
        rl.appendChild(b);
      });
      box.appendChild(rl);
    }
    if (n.fields && n.fields.length) {
      var d = el('details');
      d.appendChild(el('summary', null, 'Receipt details'));
      var dl = el('dl', 'rc');
      n.fields.forEach(function (f) {
        var r = el('div', 'r');
        r.appendChild(el('dt', null, f[0]));
        r.appendChild(el('dd', null, f[1]));
        dl.appendChild(r);
      });
      d.appendChild(dl);
      box.appendChild(d);
    }
    return box;
  }

  function setReader() {
    if (state.step >= 0) {
      var prog = el('div', 'prog');
      prog.setAttribute('aria-hidden', 'true');
      story.forEach(function (x, i) { prog.appendChild(el('i', i <= state.step ? 'on' : '')); });
      rtxt.replaceChildren(el('span', 'fl', 'Step ' + (state.step + 1) + ' of ' + story.length), el('p', 'big', story[state.step].text), prog);
    } else if (state.sel !== null) {
      rtxt.replaceChildren(el('span', 'fl', 'Selected'), inspector(state.sel));
    } else {
      rtxt.replaceChildren.apply(rtxt, home);
    }
  }

  // ---- paint: classes only ----
  function paint() {
    var inStory = state.step >= 0;
    var rev = null, cur = null, ch = null;
    if (inStory) {
      rev = {}; cur = {};
      for (var i = 0; i <= state.step; i++) { (story[i].nodes || []).forEach(function (id) { if (ids[id] !== undefined) { rev[ids[id]] = true; } }); }
      (story[state.step].nodes || []).forEach(function (id) { if (ids[id] !== undefined) { cur[ids[id]] = true; } });
    } else if (state.sel !== null) {
      ch = {};
      chain(doc, state.sel).forEach(function (i) { ch[i] = true; });
    }
    var any = function (list, set) { return list.some(function (i) { return set[i]; }); };
    items.forEach(function (it) {
      var e = it.el, single = it.ids.length === 1 && it.stack === undefined;
      var isSel = !inStory && state.sel !== null && single && it.ids[0] === state.sel;
      e.classList.toggle('ghost-future', !!rev && !any(it.ids, rev));
      e.classList.toggle('cur', !!cur && any(it.ids, cur));
      e.classList.toggle('dim', !!ch && !any(it.ids, ch));
      e.classList.toggle('sel', isSel);
      e.classList.toggle('rel2', !!ch && any(it.ids, ch) && !isSel);
      if (single) { e.setAttribute('aria-pressed', String(isSel)); }
    });
    edgeObjs.forEach(function (o) {
      var seen = !rev || o.pairs.some(function (p) { return rev[p[0]] && rev[p[1]]; });
      var on = (!!ch && o.pairs.some(function (p) { return ch[p[0]] && ch[p[1]]; })) || (!!cur && o.pairs.some(function (p) { return cur[p[0]] || cur[p[1]]; }));
      o.path.classList.toggle('hide', !seen);
      o.path.classList.toggle('on', on);
      o.path.classList.toggle('dim', (!!ch || !!cur) && !on);
      o.dot.classList.toggle('off', !on || !seen);
      if (o.label) { o.label.classList.toggle('off', !on || !seen); }
    });
    if (play) { play.hidden = inStory || state.sel !== null; }
    [prev, next, auto, exit].forEach(function (b) { if (b) { b.hidden = !inStory; } });
    if (clr) { clr.hidden = inStory || state.sel === null; }
    if (prev) { prev.disabled = state.step <= 0; }
    if (next) { next.disabled = state.step >= story.length - 1; }
    if (auto) { auto.textContent = state.playing ? 'Pause' : 'Auto-play'; }
  }

  function render(say) {
    root.setAttribute('data-view', state.view);
    if (state.theme) { root.setAttribute('data-theme', state.theme); }
    tabs.forEach(function (b) { b.setAttribute('aria-pressed', String(b.getAttribute('data-view') === state.view)); });
    setReader();
    paint();
    if (say) { announce(say); }
    try { window.history.replaceState(null, '', '#' + formatFragment(state)); } catch (err) { /* sandboxed frame */ }
    if (state.view === 'trail') { schedule(); }
    if (document.activeElement && document.activeElement.disabled) {
      var to = state.step >= 0 ? (exit || next) : (state.sel !== null ? clr : play);
      if (to && !to.hidden) { to.focus(); }
    }
  }

  function schedule() {
    if (frame) { return; }
    frame = window.requestAnimationFrame(function () { frame = 0; measure(); });
  }

  function say(k) {
    var n = doc.nodes[k], st = stampOf(n);
    return 'Selected: ' + n.label + '. ' + (st ? st[0] + ', ' : '') + (STANDING_WORDS[n.standing] || '').toLowerCase() + ', ledger #' + n.seq + '.';
  }

  function choose(k, scroll) {
    if (state.step >= 0) { state = reduce(state, { t: 'go', n: -1 }, doc); stopAuto(); }
    state = reduce(state, { t: 'select', k: k }, doc);
    if (state.sel === k && stackOf[k] !== undefined) { stacks[stackOf[k]].open = true; }
    render(state.sel === k ? say(k) : 'Selection cleared.');
    if (scroll && state.sel === k && rowEl[k]) { reveal(rowEl[k]); }
  }

  function reveal(e) {
    try { e.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: reduced ? 'auto' : 'smooth' }); } catch (err) { /* old engine */ }
  }

  function stopAuto() {
    if (timer) { window.clearInterval(timer); timer = null; }
    state = reduce(state, { t: 'play', v: false }, doc);
  }

  function goStep(n) {
    state = reduce(state, { t: 'go', n: n }, doc);
    if (state.step < 0) { stopAuto(); render('Walkthrough closed.'); return; }
    render('Step ' + (state.step + 1) + ' of ' + story.length + '. ' + story[state.step].text);
    var first = (story[state.step].nodes || []).map(function (id) { return ids[id]; }).filter(function (k) { return k !== undefined && rowEl[k]; })[0];
    if (first !== undefined) { reveal(stackOf[first] !== undefined && !stackOpen(stackOf[first]) ? items.filter(function (i) { return i.stack === stackOf[first]; })[0].el : rowEl[first]); }
  }

  function toggleAuto() {
    if (timer) { stopAuto(); render(); return; }
    state = reduce(state, { t: 'play', v: true }, doc);
    if (!state.playing) { return; }
    timer = window.setInterval(function () {
      if (state.step >= story.length - 1) { stopAuto(); render(); return; }
      goStep(state.step + 1);
    }, AUTO_MS);
    render();
  }

  function setView(v) {
    state = reduce(state, { t: 'view', v: v }, doc);
    render();
  }

  // ---- wiring ----
  items.forEach(function (it) {
    if (it.stack !== undefined) { return; }
    it.el.addEventListener('click', function (ev) { ev.stopPropagation(); choose(it.ids[0], false); });
  });
  stacks.forEach(function (d) { d.addEventListener('toggle', schedule); });
  if (play) { play.addEventListener('click', function () { goStep(0); }); }
  if (prev) { prev.addEventListener('click', function () { goStep(state.step - 1); }); }
  if (next) { next.addEventListener('click', function () { goStep(state.step + 1); }); }
  if (auto) { auto.addEventListener('click', toggleAuto); }
  if (exit) { exit.addEventListener('click', function () { goStep(-1); }); }
  if (clr) {
    clr.addEventListener('click', function () {
      var k = state.sel;
      state = reduce(state, { t: 'clear' }, doc);
      render('Selection cleared.');
      if (k !== null && rowEl[k]) { rowEl[k].focus(); }
    });
  }
  tabs.forEach(function (b) { b.addEventListener('click', function () { setView(b.getAttribute('data-view')); }); });
  var theme = $('wl-theme');
  if (theme) {
    theme.addEventListener('click', function () {
      var dark = false;
      try { dark = window.matchMedia('(prefers-color-scheme: dark)').matches; } catch (err) { dark = false; }
      var now = root.getAttribute('data-theme') || (dark ? 'dark' : 'light');
      state = reduce(state, { t: 'theme', v: now === 'dark' ? 'light' : 'dark' }, doc);
      render();
    });
  }
  // evidence and edge tables: a node link opens the trail on that node
  Array.prototype.forEach.call(document.querySelectorAll('button.lnk'), function (b) {
    b.disabled = false;
    b.addEventListener('click', function () {
      var k = Number(b.getAttribute('data-node'));
      state = reduce(state, { t: 'view', v: 'trail' }, doc);
      if (state.sel !== k) { choose(k, true); } else { render(); reveal(rowEl[k]); }
    });
  });
  var brand = $('wl-brand');
  if (brand) {
    brand.setAttribute('aria-label', 'Withsay.ai lineage. Replay the logo animation.');
    brand.addEventListener('click', function () {
      brand.classList.remove('go');
      void brand.offsetWidth;
      brand.classList.add('go');
    });
  }
  trail.addEventListener('click', function (ev) {
    var t = ev.target;
    while (t && t !== trail) { if (t.tagName === 'BUTTON' || t.tagName === 'SUMMARY') { return; } t = t.parentNode; }
    if (state.sel !== null) { state = reduce(state, { t: 'clear' }, doc); render(); }
  });
  document.addEventListener('keydown', function (ev) {
    if (ev.key === 'Escape' && state.sel !== null && state.step < 0) {
      state = reduce(state, { t: 'clear' }, doc);
      render('Selection cleared.');
    }
  });
  if (typeof ResizeObserver !== 'undefined' && trail) { new ResizeObserver(schedule).observe(trail); }
  window.addEventListener('beforeprint', measure);
  if (document.fonts && document.fonts.ready) { document.fonts.ready.then(schedule); }

  if (state.sel !== null && stackOf[state.sel] !== undefined) { stacks[stackOf[state.sel]].open = true; }
  render();
}

if (typeof document !== 'undefined') { boot(); }
