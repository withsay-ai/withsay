// The walkthrough's script. The page is complete without it: every section, receipt and command is already in the
// document. This adds controls that switch between states the run recorded, and nothing else. It builds controls
// and sets text with textContent only; it never reads markup from a recording and creates no element from a string.
(() => {
  'use strict';
  const D = document, R = D.documentElement;
  const $ = (s, c = D) => c.querySelector(s);
  const $$ = (s, c = D) => Array.from(c.querySelectorAll(s));
  R.classList.add('js');
  let framed;
  try { framed = window.top !== window.self; } catch (e) { framed = true; }
  if (framed) R.classList.add('framed');
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const live = $('#live');
  const say = (t) => { live.textContent = ''; setTimeout(() => { live.textContent = t; }, 40); };
  const el = (tag, cls, text) => { const e = D.createElement(tag); if (cls) e.className = cls; if (text) e.textContent = text; return e; };

  const S = { plan: 'main', moment: 'before', a: '', theme: '' };
  const syncs = [];
  const PLANS = [['main', 'All three known channels'], ['branch', 'Hold back the sales store']];
  const MOMENTS = [['before', 'Before'], ['r1', 'After round 1'], ['r2', 'After round 2']];
  const AGENTS = [['', 'All agents'], ['support', 'Support'], ['sales', 'Sales'], ['finance', 'Finance desk'], ['desk', 'Internal assistant']];
  const THEMES = [['', 'Auto'], ['light', 'Light'], ['dark', 'Dark']];
  const LABEL = { approve: 'Approve this plan', ask: 'Ask the agents again', check: 'Run the check', plan2: 'Approve round 2' };

  // ---- state -----------------------------------------------------------------------------------------------
  const vis = (p) => (p.dataset.p === 'both' || p.dataset.p === S.plan) && (!p.dataset.m || p.dataset.m === S.moment);
  function apply(user) {
    if (S.plan === 'branch' && S.moment === 'r2') S.moment = 'r1';
    if (S.theme) R.dataset.theme = S.theme; else delete R.dataset.theme;
    R.dataset.plan = S.plan; R.dataset.moment = S.moment; R.dataset.a = S.a;
    $$('.pane').forEach((p) => { const h = $('.hint', p); if (h) h.hidden = !!$('[data-btn].on', p); });
    syncs.forEach((f) => f());
    if (user && !framed) {
      try { history.replaceState(null, '', '#' + ['plan=' + S.plan, 'moment=' + S.moment, 'a=' + S.a].join('&')); } catch (e) { /* no history in this context */ }
    }
  }
  const set = (k) => (v) => { S[k] = v; apply(true); };

  // ---- segmented choices: radiogroup, arrow keys, one tab stop ------------------------------------------------
  function seg(label, opts, key, onSync) {
    const g = el('div', 'seg'); g.setAttribute('role', 'radiogroup'); g.setAttribute('aria-label', label);
    const bs = opts.map(([v, t]) => {
      const b = el('button', 'btn', t); b.type = 'button'; b.setAttribute('role', 'radio'); b.dataset.v = v;
      b.onclick = () => set(key)(v);
      b.onkeydown = (e) => {
        const d = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
        if (!d) return;
        e.preventDefault();
        const live2 = bs.filter((x) => !x.hidden); const n = live2[(live2.indexOf(b) + d + live2.length) % live2.length];
        set(key)(n.dataset.v); n.focus();
      };
      g.appendChild(b); return b;
    });
    syncs.push(() => { bs.forEach((b) => { const on = b.dataset.v === S[key]; b.setAttribute('aria-checked', on); b.tabIndex = on ? 0 : -1; }); if (onSync) onSync(bs); });
    return g;
  }
  const mount = (name, make) => $$(`[data-ctl="${name}"]`).forEach((n) => n.appendChild(make()));
  mount('plan', () => seg('Plan', PLANS, 'plan'));
  mount('agent', () => seg('Agent', AGENTS, 'a'));
  mount('moment', () => seg('Moment', MOMENTS, 'moment', (bs) => { bs[1].textContent = S.plan === 'branch' ? 'After the plan' : 'After round 1'; bs[2].hidden = S.plan === 'branch'; }));
  mount('theme', () => seg('Theme', THEMES, 'theme'));

  // ---- buttons that reveal recorded items in recorded order -----------------------------------------------------
  function next(kind, sec) {
    for (const p of $$('.pane', sec).filter(vis)) {
      for (const it of $$(`[data-btn="${kind}"]:not(.on)`, p)) {
        const need = it.dataset.after;
        if (!need || $(`[data-btn="${need}"].on`, p)) return it;
      }
    }
    return null;
  }
  const plan2 = () => $('[data-btn="plan2"]');
  const avail = (k, sec) => (k === 'plan2' ? S.plan === 'main' && S.moment !== 'before' && !plan2().classList.contains('on') : !!next(k, sec));
  function press(k, sec) {
    let it;
    if (k === 'plan2' && avail(k)) { S.moment = 'r2'; apply(true); it = plan2(); } else if (k !== 'plan2') it = next(k, sec);
    if (!it) { say(S.moment === 'before' && sec.id === 's7' ? 'Nothing was asked at this moment. Choose After round 1 or After the plan.' : 'Nothing more is recorded for this state.'); return; }
    it.classList.add('on'); apply(true); say(it.dataset.say);
  }
  function acts(host, kinds, primary) {
    const sec = host.closest('.sec');
    kinds.forEach((k) => {
      const b = el('button', 'btn' + (k === primary ? ' p' : ''), LABEL[k]); b.type = 'button'; b.setAttribute('aria-disabled', 'false');
      b.onclick = () => press(k, sec);
      host.appendChild(b);
      syncs.push(() => b.setAttribute('aria-disabled', avail(k, sec) ? 'false' : 'true'));
    });
  }
  $$('[data-ctl="acts6"]').forEach((h) => acts(h, ['approve'], 'approve'));
  $$('[data-ctl="acts7"]').forEach((h) => acts(h, ['ask', 'check', 'plan2'], 'ask'));

  // ---- steps: previous and next, the current step, the section rise ------------------------------------------------
  const IDS = ['s1', 's2', 's3', 's4', 's5', 's6', 's7', 's8', 'limits'];
  function go(id) {
    const t = D.getElementById(id); if (!t) return;
    t.scrollIntoView({ behavior: reduce ? 'auto' : 'smooth', block: 'start' });
    const h = $('h2', t); if (h) h.focus({ preventScroll: true });
    cur(id);
  }
  function cur(id) { $$('.steps a').forEach((a) => { if (a.getAttribute('href') === '#' + id) a.setAttribute('aria-current', 'step'); else a.removeAttribute('aria-current'); }); }
  $$('.steps a').forEach((a) => a.addEventListener('click', (e) => { e.preventDefault(); go(a.getAttribute('href').slice(1)); }));
  $$('[data-ctl="pn"]').forEach((h) => {
    const i = IDS.indexOf(h.closest('.sec').id);
    const mk = (t, to) => { const b = el('button', 'btn', t); b.type = 'button'; b.onclick = () => go(IDS[to]); return b; };
    h.appendChild(i > 0 ? mk('Previous step', i - 1) : el('span'));
    h.appendChild(mk(i === 7 ? 'Limits' : 'Next step', i + 1));
  });
  if ('IntersectionObserver' in window) {
    const io = new IntersectionObserver((es) => es.forEach((e) => { if (e.isIntersecting) { e.target.classList.add('in'); if (e.target.id !== 'limits') cur(e.target.id); } }), { rootMargin: '-30% 0px -60% 0px' });
    const rise = new IntersectionObserver((es) => es.forEach((e) => { if (e.isIntersecting) e.target.classList.add('in'); }), { rootMargin: '0px 0px -8% 0px' });
    $$('.sec').forEach((s) => { io.observe(s); rise.observe(s); });
  } else $$('.sec').forEach((s) => s.classList.add('in'));

  // ---- the ledger timeline: receipts up to the chosen index, and the step that wrote the one at the handle ---------
  $$('[data-ctl="tl"]').forEach((host) => {
    const max = +host.dataset.max, rows = $$('li', host.parentNode);
    const w = el('div', 'tlc'), lab = el('label', '', 'Ledger index'), inp = el('input'), out = el('output');
    inp.type = 'range'; inp.min = 0; inp.max = max; inp.value = max; inp.step = 1; inp.id = 'tl' + host.dataset.l; lab.htmlFor = inp.id;
    const draw = (mark) => {
      const v = +inp.value; let at = null;
      rows.forEach((r) => { const i = +r.dataset.i; r.hidden = i > v; if (i === v) { r.setAttribute('aria-current', 'true'); at = r; } else r.removeAttribute('aria-current'); });
      $$('.steps a.mk').forEach((a) => a.classList.remove('mk'));
      const s = at && at.dataset.s;
      if (s && mark === true) $(`.steps a[href="#s${s}"]`).classList.add('mk');
      out.textContent = `Index ${v} of ${max}: ${at ? $('.rec', at).textContent : ''}${s ? `, written in step ${s}` : ''}`;
    };
    inp.oninput = () => draw(true); draw();
    w.append(lab, inp, out); host.appendChild(w);
  });

  // ---- evidence: copy a command, change one byte ---------------------------------------------------------------
  if (!framed) {
    $$('code.cmd').forEach((c) => {
      const b = el('button', 'btn nf', 'Copy'); b.type = 'button'; b.setAttribute('aria-label', 'Copy the command: ' + c.textContent);
      b.onclick = () => { const t = c.textContent; (navigator.clipboard ? navigator.clipboard.writeText(t) : Promise.reject()).then(() => say('Copied: ' + t), () => say('Copy is not available here. Select the command and copy it.')); };
      c.parentNode.appendChild(D.createTextNode(' ')); c.parentNode.appendChild(b);
    });
  }
  mount('tamper', () => {
    const box = $('.tamper'), b = el('button', 'btn', 'Change one byte'); b.type = 'button'; b.setAttribute('aria-expanded', 'false');
    b.onclick = () => { const o = box.classList.toggle('open'); b.setAttribute('aria-expanded', o); if (o) say('One byte of a copy was changed. The recorded check exits 4.'); };
    return b;
  });

  // ---- brand, print, fragment ---------------------------------------------------------------------------------
  const brand = $('#brand');
  brand.setAttribute('role', 'button'); brand.tabIndex = 0; brand.setAttribute('aria-description', 'Replays the logo animation.');
  const replay = () => { brand.classList.remove('go'); void brand.offsetWidth; brand.classList.add('go'); };
  brand.onclick = replay; brand.onkeydown = (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); replay(); } };
  addEventListener('beforeprint', () => $$('details').forEach((d) => { d.open = true; }));

  const frag = new URLSearchParams(location.hash.replace(/^#/, ''));
  if (!framed) {
    if (['main', 'branch'].includes(frag.get('plan'))) S.plan = frag.get('plan');
    if (['before', 'r1', 'r2'].includes(frag.get('moment'))) S.moment = frag.get('moment');
    if (['support', 'sales', 'finance', 'desk'].includes(frag.get('a'))) S.a = frag.get('a');
  }
  apply(false);
  const first = frag.get('step') || (/^s[1-8]$/.test(location.hash.slice(1)) ? location.hash.slice(1) : '');
  if (first) go(/^s/.test(first) ? first : 's' + first); else cur('s1');
})();
