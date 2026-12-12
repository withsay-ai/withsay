// Withsay lineage viewer: hand-written, dependency-free, not minified (design section 9.6).
// The page is complete without this file. Ledger text is only ever written with textContent.
// Pure logic is at the top (loadable with no DOM); the DOM part is guarded at the bottom.
'use strict';

var STAGES = ['origin', 'found', 'action', 'output', 'now'];
var STANDINGS = ['recorded', 'declared', 'local', 'derived', 'not_observed', 'undecided', 'not_tested', 'not_recorded', 'not_shown'];
var CLASSES = ['signed', 'declared', 'local', 'none'];
var MODES = ['graph', 'story', 'audit'];
var ZOOMS = ['fit', '100', 'chain'];
var THEMES = ['light', 'dark'];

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

function initState() {
  return {
    sel: null, mode: 'graph', at: null, theme: null, step: 0,
    hide: { stage: [], cls: [], standing: [] },
    text: '', only: false, zoom: 'fit', playing: false
  };
}

function cloneState(s) {
  var o = {};
  for (var key in s) { if (Object.prototype.hasOwnProperty.call(s, key)) { o[key] = s[key]; } }
  o.hide = { stage: s.hide.stage.slice(), cls: s.hide.cls.slice(), standing: s.hide.standing.slice() };
  return o;
}

// Sorted distinct seq values of the nodes: the steps of the scrubber.
function seqList(doc) {
  var seen = {}, out = [];
  doc.nodes.forEach(function (n) { if (!seen[n.seq]) { seen[n.seq] = true; out.push(n.seq); } });
  out.sort(function (a, b) { return a - b; });
  return out;
}

function clamp(v, lo, hi) { return Math.max(lo, Math.min(hi, v)); }

function reduce(state, a, doc) {
  var s = cloneState(state);
  var n = doc ? doc.nodes.length : 0;
  switch (a && a.t) {
    case 'select':
      if (isInt(a.k) && (!doc || a.k < n)) { s.sel = a.k; }
      return s;
    case 'clear':
      s.sel = null;
      return s;
    case 'move':
      if (!n) { return s; }
      var from = s.sel === null ? (a.d > 0 ? -1 : n) : s.sel;
      s.sel = clamp(from + (a.d > 0 ? 1 : -1), 0, n - 1);
      return s;
    case 'mode':
      if (MODES.indexOf(a.mode) >= 0) { s.mode = a.mode; }
      return s;
    case 'at':
      if (a.at === null) { s.at = null; } else if (isInt(a.at)) { s.at = a.at; }
      return s;
    case 'atstep':
      var seqs = doc ? seqList(doc) : [];
      if (seqs.length < 2) { return s; }
      var cur = seqs.length - 1;
      if (s.at !== null) {
        cur = 0;
        seqs.forEach(function (q, i) { if (q <= s.at) { cur = i; } });
      }
      var nx = clamp(cur + (a.d > 0 ? 1 : -1), 0, seqs.length - 1);
      s.at = nx === seqs.length - 1 ? null : seqs[nx];
      return s;
    case 'theme':
      s.theme = THEMES.indexOf(a.v) >= 0 ? a.v : null;
      return s;
    case 'toggle':
      if (!s.hide[a.group]) { return s; }
      var list = s.hide[a.group];
      var at = list.indexOf(a.value);
      if (at >= 0) { list.splice(at, 1); } else { list.push(a.value); list.sort(); }
      return s;
    case 'text':
      s.text = String(a.v).slice(0, 200);
      return s;
    case 'only':
      s.only = !!a.v;
      return s;
    case 'zoom':
      if (ZOOMS.indexOf(a.v) >= 0) { s.zoom = a.v; }
      return s;
    case 'step':
      var last = Math.max((doc ? doc.story.length : 0) - 1, 0);
      s.step = clamp(isInt(a.n) ? a.n : s.step + (a.d > 0 ? 1 : -1), 0, last);
      return s;
    case 'play':
      s.playing = !!a.v;
      return s;
    case 'reset':
      s.hide = { stage: [], cls: [], standing: [] };
      s.text = '';
      s.only = false;
      s.at = null;
      s.playing = false;
      return s;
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

function nodeClass(n) {
  return n.standing === 'recorded' ? 'signed' : n.standing === 'declared' ? 'declared' : n.standing === 'local' ? 'local' : 'none';
}

// Which nodes are lit by the filters. Gap nodes follow their owners and are never dimmed by a filter of their own.
function visible(doc, state) {
  var ids = indexOfIds(doc);
  var q = state.text.toLowerCase();
  var inChain = null;
  if (state.only && state.sel !== null && state.sel < doc.nodes.length) {
    inChain = {};
    chain(doc, state.sel).forEach(function (k) { inChain[k] = true; });
  }
  var base = doc.nodes.map(function (n, k) {
    if (n.kind === 'gap') { return null; }
    if (state.hide.stage.indexOf(n.stage) >= 0) { return false; }
    if (state.hide.standing.indexOf(n.standing) >= 0) { return false; }
    if (state.hide.cls.indexOf(nodeClass(n)) >= 0) { return false; }
    if (q && (n.label + ' ' + n.tags.join(' ')).toLowerCase().indexOf(q) < 0) { return false; }
    if (inChain && !inChain[k]) { return false; }
    return true;
  });
  var owners = doc.nodes.map(function () { return []; });
  doc.edges.forEach(function (e) {
    if (e.kind === 'gap' && ids[e.to] !== undefined && ids[e.from] !== undefined) { owners[ids[e.to]].push(ids[e.from]); }
  });
  return doc.nodes.map(function (n, k) {
    if (n.kind !== 'gap') { return base[k]; }
    if (!owners[k].length) { return true; }
    return owners[k].some(function (o) { return base[o] === true; });
  });
}

function parseFragment(h) {
  var out = {};
  String(h || '').replace(/^#/, '').split('&').forEach(function (part) {
    var i = part.indexOf('=');
    if (i < 0) { return; }
    var key = part.slice(0, i), val = part.slice(i + 1);
    if (key === 'n' && /^[0-9]{1,6}$/.test(val)) { out.sel = Number(val); }
    if (key === 'mode' && MODES.indexOf(val) >= 0) { out.mode = val; }
    if (key === 'at' && /^[0-9]{1,12}$/.test(val)) { out.at = Number(val); }
    if (key === 'theme' && THEMES.indexOf(val) >= 0) { out.theme = val; }
  });
  return out;
}

function formatFragment(s) {
  var parts = [];
  if (s.sel !== null) { parts.push('n=' + s.sel); }
  if (s.mode !== 'graph') { parts.push('mode=' + s.mode); }
  if (s.at !== null) { parts.push('at=' + s.at); }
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
  var seqs = seqList(doc);
  var reduced = false;
  try { reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches; } catch (err) { reduced = false; }

  var $ = function (id) { return document.getElementById(id); };
  var el = function (tag, cls, txt) {
    var e = document.createElement(tag);
    if (cls) { e.setAttribute('class', cls); }
    if (txt !== undefined && txt !== null) { e.textContent = vis(txt); }
    return e;
  };
  var gs = [], lis = [], btns = [], laterTags = [];
  for (var k = 0; k < N; k++) {
    gs.push($('n-' + k));
    lis.push($('o-' + k));
    btns.push($('ob-' + k));
    var lt = el('span', 'later-tag');
    lt.hidden = true;
    if (btns[k]) { btns[k].appendChild(lt); }
    laterTags.push(lt);
  }
  var edgeEls = [];
  Array.prototype.forEach.call(document.querySelectorAll('g.ed'), function (g) {
    edgeEls[Number(g.getAttribute('data-edge'))] = g;
  });
  var stepNodes = doc.story.map(function (s) {
    return s.nodes.map(function (id) { return ids[id]; }).filter(function (x) { return x !== undefined; });
  });
  var storyLis = Array.prototype.slice.call(document.querySelectorAll('#wl-story li'));

  var st = initState();
  if (!N) { st.mode = 'audit'; }
  var frag = parseFragment(window.location.hash);
  if (frag.sel !== undefined && frag.sel < N) { st.sel = frag.sel; }
  if (frag.mode) { st.mode = frag.mode; }
  if (frag.at !== undefined) { st.at = seqs.length && frag.at >= seqs[seqs.length - 1] ? null : frag.at; }
  if (frag.theme) { st.theme = frag.theme; }

  var live = $('wl-live');
  var say = function (msg) { live.textContent = vis(msg); };

  // ---- toolbar -------------------------------------------------------------------------------
  var tools = $('wl-tools');
  var modeBtns = {}, zoomBtns = {};
  var mkBtn = function (parent, label, onclick) {
    var b = el('button', null, label);
    b.type = 'button';
    b.addEventListener('click', onclick);
    parent.appendChild(b);
    return b;
  };
  var group = function (name) {
    var g = el('div', 'grp');
    g.appendChild(el('span', null, name));
    tools.appendChild(g);
    return g;
  };
  var dispatch;
  var gm = group('View');
  [['graph', 'Graph (g)'], ['story', 'Story (s)'], ['audit', 'Audit (a)']].forEach(function (m) {
    modeBtns[m[0]] = mkBtn(gm, m[1], function () { dispatch({ t: 'mode', mode: m[0] }); });
  });
  var gt = group('Time');
  var prevBtn = mkBtn(gt, 'Earlier ([)', function () { stopPlay(); dispatch({ t: 'atstep', d: -1 }); });
  var range = el('input');
  range.type = 'range';
  range.min = 0;
  range.max = Math.max(seqs.length - 1, 0);
  range.value = range.max;
  range.setAttribute('aria-label', 'Scrubber: position in the ledger');
  range.addEventListener('input', function () {
    stopPlay();
    var i = Number(range.value);
    dispatch({ t: 'at', at: i >= seqs.length - 1 ? null : seqs[i] });
  });
  gt.appendChild(range);
  var nextBtn = mkBtn(gt, 'Later (])', function () { stopPlay(); dispatch({ t: 'atstep', d: 1 }); });
  var playBtn = mkBtn(gt, 'Replay', function () { if (st.playing) { stopPlay(); } else { startPlay(); } });
  playBtn.setAttribute('aria-pressed', 'false');
  var tlabel = el('span', null, 'all recorded');
  gt.appendChild(tlabel);
  var gz = group('Zoom');
  [['fit', 'Fit width'], ['100', '100%'], ['chain', 'Fit chain']].forEach(function (z) {
    zoomBtns[z[0]] = mkBtn(gz, z[1], function () { dispatch({ t: 'zoom', v: z[0] }); });
  });
  var themeBtn = mkBtn(tools, 'Theme: system', function () {
    dispatch({ t: 'theme', v: st.theme === null ? 'light' : st.theme === 'light' ? 'dark' : null });
  });
  var helpBtn = mkBtn(tools, 'Help (?)', function () { toggleHelp(); });
  var prevNode = mkBtn(tools, 'Previous node', function () { dispatch({ t: 'move', d: -1 }); focusSel(); });
  var nextNode = mkBtn(tools, 'Next node', function () { dispatch({ t: 'move', d: 1 }); focusSel(); });

  var fl = el('details');
  fl.appendChild(el('summary', null, 'Filters (/ to search)'));
  var addChecks = function (title, group, values, words) {
    var box = el('div', 'grp');
    box.appendChild(el('strong', null, title));
    values.forEach(function (v, i) {
      var lab = el('label');
      var cb = el('input');
      cb.type = 'checkbox';
      cb.checked = true;
      cb.addEventListener('change', function () { dispatch({ t: 'toggle', group: group, value: v }); });
      lab.appendChild(cb);
      lab.appendChild(el('span', null, ' ' + words[i]));
      box.appendChild(lab);
    });
    fl.appendChild(box);
  };
  addChecks('Stage', 'stage', STAGES, STAGES);
  addChecks('Class', 'cls', CLASSES, ['signed', 'declared', 'unsigned', 'none']);
  addChecks('Standing', 'standing', STANDINGS, ['recorded', 'declared', 'unsigned', 'derived', 'not observed', 'undecided', 'not tested', 'not recorded', 'not shown']);
  var tbox = el('div', 'grp');
  var tin = el('input');
  tin.type = 'text';
  tin.setAttribute('aria-label', 'Filter labels and tags');
  tin.addEventListener('input', function () { dispatch({ t: 'text', v: tin.value }); });
  tbox.appendChild(el('span', null, 'Text'));
  tbox.appendChild(tin);
  var onlyLab = el('label');
  var onlyCb = el('input');
  onlyCb.type = 'checkbox';
  onlyCb.addEventListener('change', function () { dispatch({ t: 'only', v: onlyCb.checked }); });
  onlyLab.appendChild(onlyCb);
  onlyLab.appendChild(el('span', null, " only this node's chain"));
  tbox.appendChild(onlyLab);
  var rst = mkBtn(tbox, 'Reset filters', function () {
    stopPlay();
    dispatch({ t: 'reset' });
    tin.value = '';
    onlyCb.checked = false;
    Array.prototype.forEach.call(fl.querySelectorAll('input[type=checkbox]'), function (c) { if (c !== onlyCb) { c.checked = true; } });
  });
  fl.appendChild(tbox);
  tools.appendChild(fl);
  tools.hidden = false;

  var help = el('div', 'help');
  help.setAttribute('role', 'dialog');
  help.setAttribute('aria-label', 'Keyboard help');
  help.hidden = true;
  [
    'Up and Down: previous and next in time. Left and Right: follow an edge back or forward.',
    'Enter: details of the focused node. [ and ]: scrubber. s: story. a: audit. g: graph. /: filter. Esc: close.',
    'Dimmed rows are filtered or not yet recorded at the scrubber position; they are never dropped.'
  ].forEach(function (t) { help.appendChild(el('p', null, t)); });
  tools.parentNode.insertBefore(help, tools.nextSibling);
  var toggleHelp = function () { help.hidden = !help.hidden; if (!help.hidden) { say('Keyboard help is open'); } };

  // ---- story controls --------------------------------------------------------------------------
  var storyWrap = $('wl-storywrap');
  var stepBox = el('div', 'steps');
  var stepLabel = el('span', null, '');
  mkBtn(stepBox, 'Previous step', function () { dispatch({ t: 'step', d: -1 }); });
  mkBtn(stepBox, 'Next step', function () { dispatch({ t: 'step', d: 1 }); });
  stepBox.appendChild(stepLabel);
  if (doc.story.length) { storyWrap.insertBefore(stepBox, $('wl-story')); }

  // ---- audit tools -----------------------------------------------------------------------------
  var audit = $('wl-audit');
  var evTable = $('wl-evidence'), edTable = $('wl-edges');
  var auditTools = el("div", "audit-tools");
  var mkSelect = function (label, values, onchange) {
    var lab = el('label', null, label + ' ');
    var sel = el('select');
    values.forEach(function (v) {
      var o = el('option', null, v);
      o.value = v === 'all' ? '' : v;
      sel.appendChild(o);
    });
    sel.addEventListener('change', function () { onchange(sel.value); });
    lab.appendChild(sel);
    auditTools.appendChild(lab);
  };
  var rowFilter = { cls: '', chain: '' };
  var applyRows = function () {
    Array.prototype.forEach.call(evTable.tBodies[0].rows, function (r) {
      r.hidden = (rowFilter.cls && r.getAttribute('data-class') !== rowFilter.cls) || (rowFilter.chain && r.getAttribute('data-chain') !== rowFilter.chain);
    });
    Array.prototype.forEach.call(edTable.tBodies[0].rows, function (r) {
      r.hidden = !!rowFilter.cls && r.getAttribute('data-class') !== rowFilter.cls;
    });
  };
  mkSelect('Class', ['all'].concat(CLASSES), function (v) { rowFilter.cls = v; applyRows(); });
  mkSelect('Chain', ['all', 'ok', 'unchecked_tail', 'failed', 'not_run', 'unsigned'], function (v) { rowFilter.chain = v; applyRows(); });
  var tsv = function (table) {
    var lines = [];
    Array.prototype.forEach.call(table.rows, function (r) {
      if (r.hidden) { return; }
      lines.push(Array.prototype.map.call(r.cells, function (c) { return c.textContent.replace(/\s+/g, ' ').trim(); }).join('\t'));
    });
    return lines.join('\n');
  };
  var copy = function (txt, what) {
    try {
      var p = navigator.clipboard.writeText(txt);
      if (p && p.then) { p.then(function () { say('Copied ' + what); }, function () { say('Copy was not possible here'); }); }
    } catch (err) { say('Copy was not possible here'); }
  };
  mkBtn(auditTools, 'Copy evidence as TSV', function () { copy(tsv(evTable), 'the evidence table'); });
  mkBtn(auditTools, 'Copy edges as TSV', function () { copy(tsv(edTable), 'the edge table'); });
  var how = el('p', null, 'A single offline file cannot read the ledger. To export the evidence bundle run: withsay lineage SUBJECT --bundle DIR. To check it later run: withsay lineage --check-bundle DIR.');
  how.hidden = true;
  mkBtn(auditTools, 'How to export the bundle', function () { how.hidden = !how.hidden; });
  audit.insertBefore(how, audit.firstChild);
  audit.insertBefore(auditTools, audit.firstChild);

  // Sortable columns.
  [evTable, edTable, $('wl-subjects')].forEach(function (tb) {
    if (!tb) { return; }
    var body = tb.tBodies[0];
    var original = Array.prototype.slice.call(body.rows);
    Array.prototype.forEach.call(tb.tHead.rows[0].cells, function (th, col) {
      var label = th.textContent;
      th.textContent = '';
      var b = el('button', null, label);
      b.type = 'button';
      b.addEventListener('click', function () {
        var dir = th.getAttribute('aria-sort') === 'ascending' ? -1 : 1;
        Array.prototype.forEach.call(tb.tHead.rows[0].cells, function (o) { o.removeAttribute('aria-sort'); });
        th.setAttribute('aria-sort', dir === 1 ? 'ascending' : 'descending');
        var rows = original.slice();
        rows.sort(function (r1, r2) {
          var x = r1.cells[col].textContent, y = r2.cells[col].textContent;
          var nx = parseFloat(x.replace('#', '')), ny = parseFloat(y.replace('#', ''));
          var c = (!isNaN(nx) && !isNaN(ny)) ? nx - ny : (x < y ? -1 : x > y ? 1 : 0);
          return c * dir;
        });
        rows.forEach(function (r) { body.appendChild(r); });
      });
      th.appendChild(b);
    });
  });

  // ---- details panel ---------------------------------------------------------------------------
  var panel = $('wl-details'), panelBody = $('wl-details-body');
  var showDetails = function (k) {
    panelBody.textContent = '';
    if (k === null) { return; }
    var n = doc.nodes[k];
    panelBody.appendChild(el('h3', null, n.label));
    panelBody.appendChild(el('p', 'tagk', n.stage + ', ' + n.kind + ', ' + n.standing.replace(/_/g, ' ')));
    var src = lis[k];
    ['.of', '.oe', '.ov'].forEach(function (sel) {
      var found = src.querySelector(sel);
      if (!found) { return; }
      var c = found.cloneNode(true);
      Array.prototype.forEach.call(c.querySelectorAll('li[data-receipt]'), function (li) {
        var b = el('button', null, 'Copy hash');
        b.type = 'button';
        b.setAttribute('data-copy', li.getAttribute('data-receipt'));
        li.appendChild(document.createTextNode(' '));
        li.appendChild(b);
      });
      panelBody.appendChild(c);
    });
    var cmd = el('p');
    cmd.appendChild(el('span', null, 'Check with '));
    cmd.appendChild(el('code', null, 'withsay verify'));
    cmd.appendChild(el('span', null, ' and export with '));
    cmd.appendChild(el('code', null, 'withsay lineage SUBJECT --bundle DIR'));
    panelBody.appendChild(cmd);
  };

  // ---- following edges -------------------------------------------------------------------------
  var followBox = null;
  var closeFollow = function () { if (followBox && followBox.parentNode) { followBox.parentNode.removeChild(followBox); } followBox = null; };
  var follow = function (dir) {
    if (st.sel === null) { return; }
    var sel = doc.nodes[st.sel].id;
    var found = [];
    doc.edges.forEach(function (e) {
      var other = dir > 0 ? (e.from === sel ? e.to : null) : (e.to === sel ? e.from : null);
      if (other !== null && ids[other] !== undefined) { found.push(ids[other]); }
    });
    closeFollow();
    if (!found.length) { say(dir > 0 ? 'No edge leads forward from this node' : 'No edge leads back to this node'); return; }
    if (found.length === 1) { dispatch({ t: 'select', k: found[0] }); focusSel(); return; }
    followBox = el('ul', 'follow');
    followBox.setAttribute('aria-label', dir > 0 ? 'Follow an edge forward' : 'Follow an edge back');
    found.forEach(function (j) {
      var li = el('li');
      var b = el('button', 'lnk', doc.nodes[j].label);
      b.type = 'button';
      b.setAttribute('data-node', String(j));
      li.appendChild(b);
      followBox.appendChild(li);
    });
    panel.hidden = false;
    panelBody.appendChild(followBox);
    followBox.querySelector('button').focus();
  };

  // ---- rendering -------------------------------------------------------------------------------
  var statementEl = $('wl-statement'), asofEl = $('wl-asof');
  var scrollTo = function (e) {
    try { if (e && e.scrollIntoView) { e.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: reduced ? 'auto' : 'smooth' }); } } catch (err) { /* ignored */ }
  };
  var focusSel = function () { if (st.sel !== null && btns[st.sel]) { btns[st.sel].focus(); } };
  var timer = null;
  var stopPlay = function () {
    if (timer !== null) { clearInterval(timer); timer = null; }
    if (st.playing) { dispatch({ t: 'play', v: false }); }
  };
  var startPlay = function () {
    if (seqs.length < 2) { return; }
    dispatch({ t: 'play', v: true });
    dispatch({ t: 'at', at: seqs[0] });
    timer = setInterval(function () {
      dispatch({ t: 'atstep', d: 1 });
      if (st.at === null) { stopPlay(); }
    }, 1200);
  };

  var render = function (prev) {
    var lit = visible(doc, st);
    var hl = {};
    if (st.mode === 'story' && stepNodes[st.step]) { stepNodes[st.step].forEach(function (j) { hl[j] = true; }); }
    var inChain = {};
    if (st.zoom === 'chain' && st.sel !== null) { chain(doc, st.sel).forEach(function (j) { inChain[j] = true; }); }
    var later = function (j) { return st.at !== null && doc.nodes[j].seq > st.at; };
    for (var j = 0; j < N; j++) {
      var dim = !lit[j] || (st.zoom === 'chain' && st.sel !== null && !inChain[j]);
      [gs[j], lis[j]].forEach(function (e) {
        if (!e) { return; }
        e.classList.toggle('sel', st.sel === j);
        e.classList.toggle('dim', dim);
        e.classList.toggle('later', later(j));
        e.classList.toggle('hl', !!hl[j]);
      });
      laterTags[j].hidden = !later(j);
      if (later(j)) { laterTags[j].textContent = 'not yet recorded at #' + st.at; }
      if (btns[j]) {
        if (st.sel === j) { btns[j].setAttribute('aria-current', 'true'); } else { btns[j].removeAttribute('aria-current'); }
      }
    }
    doc.edges.forEach(function (e, i) {
      var g = edgeEls[i];
      if (!g) { return; }
      var a = ids[e.from], b = ids[e.to];
      g.classList.toggle('dim', !lit[a] || !lit[b]);
      g.classList.toggle('later', later(a) || later(b));
      g.classList.toggle('hl', st.sel !== null && (a === st.sel || b === st.sel));
    });
    root.setAttribute('data-mode', st.mode);
    if (st.theme) { root.setAttribute('data-theme', st.theme); } else { root.removeAttribute('data-theme'); }
    var wrap = $('wl-graphwrap');
    ZOOMS.forEach(function (z) { wrap.classList.toggle('z-' + z, st.zoom === z); });
    Object.keys(modeBtns).forEach(function (m) { modeBtns[m].setAttribute('aria-pressed', String(st.mode === m)); });
    Object.keys(zoomBtns).forEach(function (z) { zoomBtns[z].setAttribute('aria-pressed', String(st.zoom === z)); });
    themeBtn.textContent = 'Theme: ' + (st.theme || 'system');
    playBtn.setAttribute('aria-pressed', String(st.playing));
    playBtn.textContent = st.playing ? 'Pause' : 'Replay';
    var idx = seqs.length - 1;
    seqs.forEach(function (q, i) { if (st.at !== null && q <= st.at) { idx = i; } });
    range.value = st.at === null ? seqs.length - 1 : idx;
    tlabel.textContent = st.at === null ? 'all recorded' : 'as recorded up to #' + st.at;
    asofEl.hidden = st.at === null;
    asofEl.textContent = st.at === null ? '' : 'as recorded up to #' + st.at + '. The status above is computed for the whole ledger only.';
    storyLis.forEach(function (li, i) { li.classList.toggle('cur', st.mode === 'story' && i === st.step); });
    stepLabel.textContent = doc.story.length ? 'Step ' + (st.step + 1) + ' of ' + doc.story.length : '';
    panel.hidden = st.sel === null || st.mode === 'audit';
    if (prev.sel !== st.sel) {
      closeFollow();
      showDetails(st.sel);
      if (st.sel !== null) {
        scrollTo(gs[st.sel]);
        if (lis[st.sel]) { scrollTo(lis[st.sel]); }
        say('Selected ' + doc.nodes[st.sel].label);
      }
    }
    if (prev.mode !== st.mode) { say(st.mode + ' view'); }
    if ((prev.step !== st.step || prev.mode !== st.mode) && st.mode === 'story' && doc.story.length) {
      say(doc.story[st.step].text);
      var first = stepNodes[st.step] && stepNodes[st.step][0];
      if (first !== undefined) { scrollTo(gs[first]); }
    }
    if (prev.at !== st.at) { say(tlabel.textContent); }
    try { window.history.replaceState(null, '', '#' + formatFragment(st)); } catch (err) { /* ignored in a sandboxed frame */ }
  };

  dispatch = function (a) {
    var prev = st;
    st = reduce(st, a, doc);
    if (st !== prev) { render(prev); }
  };

  // ---- events ----------------------------------------------------------------------------------
  document.addEventListener('click', function (e) {
    var t = e.target;
    if (!t || !t.closest) { return; }
    var c = t.closest('button[data-copy]');
    if (c) { copy(c.getAttribute('data-copy'), 'the receipt hash'); return; }
    var b = t.closest('button[data-node],g[data-node]');
    if (b) {
      var j = Number(b.getAttribute('data-node'));
      if (j >= 0 && j < N) { dispatch({ t: 'select', k: j }); }
    }
  });

  document.addEventListener('keydown', function (e) {
    if (e.ctrlKey || e.metaKey || e.altKey) { return; }
    var t = e.target;
    var typing = t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT');
    if (e.key === 'Escape') {
      if (!help.hidden) { help.hidden = true; return; }
      if (followBox) { closeFollow(); focusSel(); return; }
      if (st.mode !== 'graph') {
        dispatch({ t: 'mode', mode: 'graph' });
        if (st.sel !== null) { focusSel(); } else { modeBtns.graph.focus(); }
        return;
      }
      if (typing && t.blur) { t.blur(); }
      return;
    }
    if (typing) { return; }
    var inNav = t && t.closest && t.closest('#wl-nav,#wl-details,#wl-graphwrap');
    switch (e.key) {
      case 'ArrowDown': if (inNav) { e.preventDefault(); dispatch({ t: 'move', d: 1 }); focusSel(); } break;
      case 'ArrowUp': if (inNav) { e.preventDefault(); dispatch({ t: 'move', d: -1 }); focusSel(); } break;
      case 'ArrowRight': if (inNav) { e.preventDefault(); follow(1); } break;
      case 'ArrowLeft': if (inNav) { e.preventDefault(); follow(-1); } break;
      case '[': stopPlay(); dispatch({ t: 'atstep', d: -1 }); break;
      case ']': stopPlay(); dispatch({ t: 'atstep', d: 1 }); break;
      case 's': dispatch({ t: 'mode', mode: st.mode === 'story' ? 'graph' : 'story' }); break;
      case 'a': dispatch({ t: 'mode', mode: st.mode === 'audit' ? 'graph' : 'audit' }); break;
      case 'g': dispatch({ t: 'mode', mode: 'graph' }); break;
      case '/': e.preventDefault(); fl.open = true; tin.focus(); break;
      case '?': toggleHelp(); break;
      default: break;
    }
  });

  var init = { sel: null, mode: null, at: -1, step: -1 };
  render(init);
  say('');
}

if (typeof document !== 'undefined') {
  boot();
}
