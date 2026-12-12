// Daemon launcher, exercised with a fake `withsay` (init + a stub-backed serve) until the real binary exists.
import assert from 'node:assert/strict';
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, test } from 'node:test';
import { Client } from 'withsay';
import { Daemon } from 'withsay/testing';

const dir = mkdtempSync(join(tmpdir(), 'ws-fake-'));
after(() => rmSync(dir, { recursive: true, force: true }));

function fakeBin(): string {
  const bin = join(dir, 'withsay.mjs'); // .mjs: Node 20 does not detect ESM in extensionless files
  const testing = new URL('../dist/testing.js', import.meta.url).href;
  writeFileSync(
    bin,
    `#!/usr/bin/env node
import { mkdirSync, writeFileSync } from 'node:fs';
const root = process.env.WITHSAY_ROOT, run = root + '/.withsay/run';
if (process.argv[2] === 'init') {
  mkdirSync(run, { recursive: true, mode: 0o700 });
  writeFileSync(root + '/env.json', JSON.stringify({ argv: process.argv.slice(2), env: process.env }));
} else {
  const { StubServer } = await import(${JSON.stringify(testing)});
  const s = await StubServer.start();
  writeFileSync(run + '/serve.json', JSON.stringify(s.info));
  process.on('SIGTERM', () => s.close().then(() => process.exit(0)));
}
`,
  );
  chmodSync(bin, 0o755);
  return bin;
}

test('Daemon: temp root, full temp env, init then serve, torn down on close', async () => {
  const d = await Daemon.start({ bin: fakeBin() });
  const c = new Client({ endpoint: d.endpoint });
  assert.equal((await c.health()).protocol, 1);
  await c.close();
  const { argv, env } = JSON.parse(readFileSync(join(d.root, 'w', 'env.json'), 'utf8'));
  assert.deepEqual(argv, ['init', '--harness', 'none']);
  for (const k of ['HOME', 'WITHSAY_HOME', 'XDG_CONFIG_HOME', 'WITHSAY_KEY_DIR', 'CLAUDE_CONFIG_DIR', 'CODEX_HOME', 'WITHSAY_SYSTEM_CONFIG', 'WITHSAY_ROOT', 'GIT_CONFIG_GLOBAL']) {
    assert.ok(String(env[k]).startsWith(d.root), `${k}=${env[k]}`);
  }
  assert.equal(env.WITHSAY_SERVE, undefined);
  assert.ok(Buffer.byteLength(join(d.root, 'w', '.withsay', 'run', 'serve.sock')) <= 100);
  await d.close();
  assert.equal(existsSync(d.root), false);
});

test('Daemon: a failing init is reported', async () => {
  const bin = join(dir, 'broken');
  writeFileSync(bin, '#!/bin/sh\necho "not initialised" >&2\nexit 1\n');
  chmodSync(bin, 0o755);
  await assert.rejects(Daemon.start({ bin }), /withsay init failed \(1\): not initialised/);
});
