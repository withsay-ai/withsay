// `Client.profile()` and `stopOnIncomplete`: `health.profile` is read once per connection; an explicit argument wins.
import assert from 'node:assert/strict';
import { describe, test } from 'node:test';
import { Client, stopOnIncomplete, WithsayError } from 'withsay';
import { StubServer } from 'withsay/testing';
import { REAL, server } from './fixtures.js';

const healthReads = (s: StubServer) => s.requests.filter((r) => r.op === 'health').length;

describe('Client.profile', () => {
  test('a daemon without the member is standard, and the reply is kept for the connection', async () => {
    const s = await StubServer.start();
    const c = new Client({ endpoint: s.endpoint });
    try {
      assert.equal(await c.profile(), 'standard');
      s.script.profile = 'strict'; // changes after the read: not seen until the next connection
      assert.equal(await c.profile(), 'standard');
      assert.equal(healthReads(s), 1);
      await c.close();
      assert.equal(await c.profile(), 'strict');
      assert.equal(await c.profile(), 'strict');
      assert.equal(healthReads(s), 2);
    } finally {
      await c.close();
      await s.close();
    }
  });

  test('only the exact value strict is strict', async () => {
    for (const [value, want] of [['strict', 'strict'], ['standard', 'standard'], ['lenient', 'standard'], ['', 'standard']] as const) {
      const s = await StubServer.start({ script: { profile: value } });
      const c = new Client({ endpoint: s.endpoint });
      try {
        assert.equal(await c.profile(), want, value);
      } finally {
        await c.close();
        await s.close();
      }
    }
  });

  test('an error reply is standard and is asked again; a recovered daemon is read', async () => {
    let fail = true;
    const s = await StubServer.start({
      handlers: {
        health: () => {
          if (fail) throw new WithsayError('internal', 'no');
          return { version: 'stub', protocol: 1, profile: 'strict' };
        },
      },
    });
    const c = new Client({ endpoint: s.endpoint });
    try {
      assert.equal(await c.profile(), 'standard');
      fail = false;
      assert.equal(await c.profile(), 'strict');
    } finally {
      await c.close();
      await s.close();
    }
  });

  test('an unreachable daemon is standard', async () => {
    const c = new Client({ endpoint: '/nonexistent/serve.json' });
    assert.equal(await c.profile(), 'standard');
  });
});

describe('stopOnIncomplete', () => {
  test('an explicit value wins and reads nothing; left out, strict means stop', async () => {
    const s = await StubServer.start({ script: { profile: 'strict' } });
    const c = new Client({ endpoint: s.endpoint });
    try {
      assert.equal(await stopOnIncomplete(c, 'proceed'), false);
      assert.equal(await stopOnIncomplete(c, 'stop'), true);
      assert.equal(healthReads(s), 0);
      assert.equal(await stopOnIncomplete(c), true);
      assert.equal(await stopOnIncomplete({}), false); // a client without `profile` is standard
    } finally {
      await c.close();
      await s.close();
    }
  });
});

describe('the daemon (the real one with WITHSAY_BIN)', { skip: !REAL && 'needs WITHSAY_BIN' }, () => {
  test('health names the profile standard by default', async () => {
    const srv = await server();
    const c = new Client({ endpoint: srv.endpoint });
    try {
      assert.equal((await c.health()).profile, 'standard');
    } finally {
      await c.close();
      await srv.close();
    }
  });
});
