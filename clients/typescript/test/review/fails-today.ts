// The expected-failure form of the framework review tests. `test(name, failsToday(why, body))` passes only while
// `body` fails an assertion; a setup error fails the test. A fix removes the wrapper: `test(name, body)`.
import assert from 'node:assert/strict';
import type { TestContext } from 'node:test';

/** A promise and its resolver: `Promise.withResolvers` is not on Node 20. */
export function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>((ok) => (resolve = ok));
  return { promise, resolve };
}

export const failsToday = (why: string, body: () => unknown) => async (t: TestContext) => {
  await assert.rejects(
    async () => {
      await body();
    },
    (e: unknown) => {
      t.diagnostic(`${why}: ${(e as Error).message}`);
      return e instanceof assert.AssertionError;
    },
    `${why}: holds now, remove failsToday`,
  );
};
