// T7 browser half: no requests, works from file://, works with scripts disabled, works in a sandboxed frame.
import { test, expect } from '@playwright/test';
import path from 'node:path';
import { out, fixtures } from './payloads.mjs';

const url = (f) => 'file://' + path.join(out, f + '.html');

for (const f of fixtures) {
  test(`${f}: scripts disabled still shows the whole page`, async ({ browser }) => {
    const ctx = await browser.newContext({ javaScriptEnabled: false });
    const page = await ctx.newPage();
    await page.goto(url(f));
    for (const id of ['wl-header', 'wl-graph', 'wl-outline', 'wl-story', 'wl-evidence', 'wl-edges']) {
      await expect(page.locator('#' + id)).toBeAttached();
    }
    await expect(page.locator('#wl-header')).toBeVisible();
    await expect(page.locator('#wl-header')).toContainText('An empty space is not evidence of absence.');
    await expect(page.locator('#wl-evidence')).toBeVisible();
    await expect(page.locator('#wl-edges')).toBeVisible();
    if (f !== 'overview') {
      await expect(page.locator('#wl-story')).toBeVisible();
      await expect(page.locator('#wl-graph')).toBeVisible();
      await expect(page.locator('#wl-outline')).toBeVisible();
      expect(await page.locator('#wl-outline button.ob').count()).toBeGreaterThan(5);
      expect(await page.locator('#wl-graph g[data-node]').count()).toBe(await page.locator('#wl-outline button.ob').count());
    } else {
      await expect(page.locator('#wl-subjects')).toBeVisible();
    }
    await ctx.close();
  });
}

test('loading, stepping, scrubbing, filtering and printing make no request', async ({ page }) => {
  const requests = [];
  page.on('request', (r) => requests.push(r.url()));
  await page.goto(url('claim-struck'));
  await page.keyboard.press('s');
  for (let i = 0; i < 8; i++) await page.getByRole('button', { name: 'Next step' }).click();
  await page.keyboard.press('g');
  await page.keyboard.press('[');
  await page.keyboard.press(']');
  await page.getByRole('button', { name: 'Replay' }).click();
  await page.waitForTimeout(1500);
  await page.getByRole('button', { name: 'Replay' }).or(page.getByRole('button', { name: 'Pause' })).click();
  await page.keyboard.press('/');
  await page.keyboard.type('strike');
  await page.keyboard.press('a');
  await page.emulateMedia({ media: 'print' });
  await page.pdf();
  await page.emulateMedia({ media: 'screen' });
  expect(requests.filter((u) => !u.startsWith('file:'))).toEqual([]);
  expect(requests).toEqual([url('claim-struck')]);
});

test('works in a sandboxed frame without allow-same-origin; copy and fragment may throw', async ({ page }) => {
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.goto('file://' + path.join(out, 'frame.html'));
  const frame = page.frameLocator('iframe');
  await frame.locator('#ob-2').click();
  await expect(frame.locator('#wl-details-body h3')).toContainText('CONTRADICTED');
  // the copy button may be refused by the sandbox: it must not break the next action
  await frame.locator('#ob-2').locator('xpath=..').locator('details summary').click();
  await frame.locator('#wl-details-body button', { hasText: 'Copy hash' }).first().click();
  await frame.locator('#ob-6').click();
  await expect(frame.locator('#wl-details-body h3')).toContainText('erratum');
  await frame.locator('button', { hasText: 'Story (s)' }).click();
  await frame.getByRole('button', { name: 'Next step' }).click();
  await expect(frame.locator('#wl-story li.cur')).toHaveCount(1);
  expect(errors).toEqual([]);
});
