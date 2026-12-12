// Renders every page the browser tests need with the Rust emitter (examples/render.rs).
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { root, out, here, fixtures, payloads, slots, fixture } from './payloads.mjs';

export default async function globalSetup() {
  fs.rmSync(out, { recursive: true, force: true });
  fs.mkdirSync(path.join(out, 'xss'), { recursive: true });
  const pairs = [];
  for (const f of fixtures) pairs.push(path.join(root, 'spec', 'lineage', 'fixtures', f + '.json'), path.join(out, f + '.html'));
  const list = payloads();
  const manifest = [];
  list.forEach((p, i) => {
    for (const [slot, set] of Object.entries(slots)) {
      const doc = fixture('claim-struck');
      set(doc, p);
      const stem = path.join(out, 'xss', `${i}-${slot.replace(/ /g, '-')}`);
      fs.writeFileSync(stem + '.json', JSON.stringify(doc));
      pairs.push(stem + '.json', stem + '.html');
      manifest.push({ i, slot, file: stem + '.html' });
    }
  });
  fs.writeFileSync(path.join(out, 'xss', 'manifest.json'), JSON.stringify(manifest));
  fs.writeFileSync(
    path.join(out, 'frame.html'),
    '<!DOCTYPE html><title>frame</title><iframe sandbox="allow-scripts" src="claim-struck.html" width="1000" height="800"></iframe>\n',
  );
  execFileSync('cargo', ['run', '--offline', '-q', '-p', 'withsay-lineage-view', '--example', 'render', '--', ...pairs], {
    cwd: root,
    stdio: 'inherit',
  });
  void here;
}
