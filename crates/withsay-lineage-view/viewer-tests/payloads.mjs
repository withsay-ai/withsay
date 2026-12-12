// Payloads and slots shared by global-setup and the XSS spec.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const here = path.dirname(fileURLToPath(import.meta.url));
export const root = path.resolve(here, '..', '..', '..');
export const out = path.join(here, '.out');
export const fixtures = ['claim-struck', 'source-found', 'capped', 'redacted', 'overview'];

export function payloads() {
  const own = [
    '<script>window.__x=1</script>',
    '"><img src=x onerror=window.__x=1>',
    '</script><svg onload=window.__x=1>',
    ']]> --> <!-- <style>*{}</style>',
    'javascript:window.__x=1 data:text/html,<script>window.__x=1</script>',
    '&lt;b&gt; &amp; &#60;script&#62;window.__x=1&#60;/script&#62;',
    'a b c\u0000d‮e​f\r\ng',
    "' onfocus='window.__x=1' autofocus x='",
    'path/with "quotes" and\nnewlines</title></desc><script>window.__x=1</script>',
    '<b>A&B</b>'.repeat(10000) + '‮',
  ];
  // WITHSAY_XSS_CORPUS points read-only at a corpus that lives outside this checkout.
  const file = process.env.WITHSAY_XSS_CORPUS || path.join(root, 'spec', 'lineage', 'xss.json');
  if (!fs.existsSync(file)) return own;
  const found = [];
  const walk = (j) => {
    if (typeof j === 'string') found.push(j);
    else if (Array.isArray(j)) j.forEach(walk);
    else if (j && typeof j === 'object' && j.repeat) found.push(String(j.repeat.unit).repeat(j.repeat.count)); // the corpus's size payloads
    else if (j && typeof j === 'object') for (const k of ['payload', 'value', 'text', 'payloads', 'cases']) if (k in j) walk(j[k]);
  };
  walk(JSON.parse(fs.readFileSync(file, 'utf8')));
  return own.concat(found);
}

export const slots = {
  'node label': (d, v) => { d.nodes[0].label = v; },
  'node field': (d, v) => { d.nodes[0].fields[2][1] = v; },
  'node tag': (d, v) => { d.nodes[0].tags[0] = v; },
  'statement': (d, v) => { d.statement = v; },
  'story text': (d, v) => { d.story[0].text = v; },
  'subject label': (d, v) => { d.subject.label = v; },
  'evidence kind': (d, v) => { d.evidence[0].kind = v; },
  'verify failure': (d, v) => {
    d.ledger.verify = 'failed';
    d.ledger.failures = [{ step: 1, at: v, message: v }];
  },
};

export const fixture = (name) =>
  JSON.parse(fs.readFileSync(path.join(root, 'spec', 'lineage', 'fixtures', name + '.json'), 'utf8'));
