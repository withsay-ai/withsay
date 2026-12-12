// T7 browser half: no requests, works from file://, works with scripts disabled, works in a sandboxed frame.
import { test, expect } from '@playwright/test';
import path from 'node:path';
import { out, fixtures } from './payloads.mjs';

const url = (f) => 'file://' + path.join(out, f + '.html');
const ROW = '#wl-graph button.rw[data-node]';

for (const f of fixtures) {
  test(`${f}: scripts disabled still shows the whole page`, async ({ browser }) => {
    const ctx = await browser.newContext({ javaScriptEnabled: false });
    const page = await ctx.newPage();
    await page.goto(url(f));
    // all three views are on the page at once, and the JS-only controls are not
    const shown = f === 'overview' ? ['wl-header', 'wl-outline', 'wl-subjects', 'wl-footer'] : ['wl-header', 'wl-graph', 'wl-outline', 'wl-evidence', 'wl-edges', 'wl-footer'];
    for (const id of shown) await expect(page.locator('#' + id)).toBeVisible();
    await expect(page.locator('#wl-tabs')).toBeHidden();
    await expect(page.locator('#wl-play')).toBeHidden();
    await expect(page.locator('#wl-footer')).toContainText('An empty space is not evidence of absence.');
    if (f !== 'overview') {
      const rows = await page.locator(ROW).count();
      expect(rows).toBeGreaterThan(5);
      expect(await page.locator('#wl-outline li.orow').count()).toBeGreaterThan(5);
      await expect(page.locator('#wl-story')).toBeVisible();
      // stacks open and close with no script
      const stk = page.locator('#wl-graph details.stkd').first();
      if (await stk.count()) {
        await stk.locator('summary').click();
        await expect(stk).toHaveAttribute('open', '');
      }
    }
    await ctx.close();
  });
}

test('loading, selecting, stepping, switching, theme and printing make no request', async ({ page }) => {
  const requests = [];
  page.on('request', (r) => requests.push(r.url()));
  await page.goto(url('claim-struck'));
  await page.locator(ROW).nth(2).click();
  await page.locator('#wl-tabs button[data-view=outline]').click();
  await page.locator('#wl-tabs button[data-view=evidence]').click();
  await page.locator('#wl-tabs button[data-view=trail]').click();
  await page.locator('#wl-clear').click();
  await page.locator('#wl-play').click();
  for (let i = 0; i < 8; i++) {
    if (await page.locator('#wl-next').isEnabled()) await page.locator('#wl-next').click();
  }
  await page.locator('#wl-auto').click();
  await page.waitForTimeout(500);
  await page.locator('#wl-exit').click();
  await page.locator('#wl-theme').click();
  await page.locator('#wl-brand').click();
  await page.emulateMedia({ media: 'print' });
  await page.pdf();
  await page.emulateMedia({ media: 'screen' });
  expect(requests.filter((u) => !u.startsWith('file:'))).toEqual([]);
  expect(requests).toEqual([url('claim-struck')]);
});

test('the fonts come from the page itself', async ({ page }) => {
  await page.goto(url('claim-struck'));
  await page.evaluate(() => document.fonts.ready);
  const faces = await page.evaluate(() => [...document.fonts].map((f) => f.family.replace(/"/g, '') + ' ' + f.weight + ' ' + f.status));
  expect(faces.length).toBe(8);
  expect(faces.filter((f) => f.endsWith('loaded')).length).toBeGreaterThan(0);
});

test('works in a sandboxed frame without allow-same-origin; the fragment may throw', async ({ page }) => {
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.goto('file://' + path.join(out, 'frame.html'));
  const frame = page.frameLocator('iframe');
  await frame.locator(ROW).nth(2).click();
  await expect(frame.locator('#wl-rtxt')).toContainText('Selected');
  await frame.locator('#wl-tabs button[data-view=outline]').click();
  await frame.locator('#wl-tabs button[data-view=trail]').click();
  await frame.locator('#wl-clear').click();
  await frame.locator('#wl-play').click();
  await frame.locator('#wl-next').click();
  await expect(frame.locator('#wl-rtxt')).toContainText('Step 2 of');
  await frame.locator('#wl-theme').click();
  expect(errors).toEqual([]);
});
