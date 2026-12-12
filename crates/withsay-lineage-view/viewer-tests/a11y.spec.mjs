// T9 browser half: axe-core (from node_modules, no CDN), a keyboard walk, target sizes, reduced motion.
import { test, expect } from '@playwright/test';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { out, fixtures } from './payloads.mjs';

const axeSource = fs.readFileSync(createRequire(import.meta.url).resolve('axe-core/axe.min.js'), 'utf8');
const url = (f, frag = '') => 'file://' + path.join(out, f + '.html') + frag;
const ROW = '#wl-graph button.rw[data-node]';

async function axe(page) {
  await page.waitForFunction(() => document.getAnimations().every((a) => a.playState === 'finished'));
  await page.evaluate(axeSource); // CDP evaluation: the page's CSP stays in force
  const res = await page.evaluate(() => axe.run(document, { resultTypes: ['violations'] }));
  return res.violations.map((v) => v.id + ': ' + v.nodes.map((n) => n.target.join(' ')).slice(0, 3).join(' | '));
}

for (const f of fixtures) {
  for (const scheme of ['light', 'dark']) {
    for (const view of ['trail', 'outline', 'evidence']) {
      test(`axe: ${f} / ${scheme} / ${view}`, async ({ browser }) => {
        const ctx = await browser.newContext({ colorScheme: scheme });
        const page = await ctx.newPage();
        await page.goto(url(f, '#view=' + view));
        await expect(page.locator('html')).toHaveAttribute('data-view', view);
        expect(await axe(page)).toEqual([]);
        await ctx.close();
      });
    }
  }
}

for (const scheme of ['light', 'dark']) {
  test(`axe: a selection and a walkthrough step / ${scheme}`, async ({ browser }) => {
    const ctx = await browser.newContext({ colorScheme: scheme });
    const page = await ctx.newPage();
    await page.goto(url('claim-struck'));
    await page.locator(ROW).nth(2).click();
    await expect(page.locator('#wl-rtxt')).toContainText('Selected');
    expect(await axe(page)).toEqual([]);
    await page.locator('#wl-clear').click();
    await page.locator('#wl-play').click();
    await page.locator('#wl-next').click();
    await expect(page.locator('#wl-rtxt')).toContainText('Step 2 of');
    expect(await axe(page)).toEqual([]);
    await ctx.close();
  });
}

test('keyboard walk: rows are named buttons, selecting reports, Escape clears and keeps focus, the walkthrough steps', async ({ page }) => {
  await page.goto(url('claim-struck'));
  const rows = page.locator(ROW);
  expect(await rows.count()).toBeGreaterThan(5);
  // every row has an accessible name that carries the ledger number
  const names = await rows.evaluateAll((els) => els.map((e) => e.getAttribute('aria-label')));
  for (const n of names) expect(n).toMatch(/ledger #\d+/);
  await rows.nth(0).focus();
  await page.keyboard.press('Enter');
  await expect(page.locator('#wl-rtxt')).toContainText('Selected');
  await expect(page.locator('#wl-live')).not.toBeEmpty();
  expect(await rows.nth(0).getAttribute('aria-pressed')).toBe('true');
  await page.keyboard.press('Tab');
  await page.keyboard.press('Space');
  await expect(page.locator('#wl-rtxt')).toContainText('Selected');
  await page.keyboard.press('Escape');
  await expect(page.locator('#wl-rtxt')).not.toContainText('Selected');
  expect(await page.evaluate(() => document.activeElement.tagName)).toBe('BUTTON');
  // the tabs are buttons with aria-pressed
  await page.locator('#wl-tabs button[data-view=outline]').click();
  await expect(page.locator('html')).toHaveAttribute('data-view', 'outline');
  expect(await page.locator('#wl-tabs button[data-view=outline]').getAttribute('aria-pressed')).toBe('true');
  await page.locator('#wl-tabs button[data-view=trail]').click();
  // the walkthrough steps with the keyboard
  await page.locator('#wl-play').focus();
  await page.keyboard.press('Enter');
  const steps = await page.locator('#wl-story li').count();
  for (let i = 1; i < steps; i++) {
    await page.locator('#wl-next').focus();
    await page.keyboard.press('Enter');
  }
  await expect(page.locator('#wl-rtxt')).toContainText('Step ' + steps + ' of ' + steps);
  await expect(page.locator('#wl-next')).toBeDisabled();
  // focus was moved off the disabled button, never lost to <body>
  expect(await page.evaluate(() => document.activeElement && document.activeElement.tagName)).not.toBe('BODY');
  await page.locator('#wl-exit').click();
  await expect(page.locator('#wl-rtxt')).not.toContainText('Step ');
});

test('targets are at least 24px, and the primary action 40px', async ({ page }) => {
  await page.goto(url('claim-struck'));
  const small = await page.evaluate(() =>
    [...document.querySelectorAll('button, summary')]
      .filter((e) => e.getClientRects().length)
      .map((e) => [e.id || e.className || e.tagName, e.getBoundingClientRect().height])
      .filter(([, h]) => h < 24),
  );
  expect(small).toEqual([]);
  const h = await page.locator('#wl-play').evaluate((e) => e.getBoundingClientRect().height);
  expect(h).toBeGreaterThanOrEqual(40);
});

test('focus shows a 3px solid outline with a 3px offset', async ({ page }) => {
  await page.goto(url('claim-struck'));
  await page.keyboard.press('Tab');
  const o = await page.evaluate(() => {
    const s = getComputedStyle(document.activeElement);
    return [s.outlineWidth, s.outlineOffset, s.outlineStyle];
  });
  expect(o).toEqual(['3px', '3px', 'solid']);
});

test('reduced motion: nothing is transitioning or animating', async ({ browser }) => {
  const ctx = await browser.newContext({ reducedMotion: 'reduce' });
  const page = await ctx.newPage();
  await page.goto(url('claim-struck'));
  await page.locator('#wl-play').click();
  await page.locator('#wl-next').click();
  await page.locator('#wl-brand').click();
  const res = await page.evaluate(() => ({
    animations: document.getAnimations().length,
    transitions: [...document.querySelectorAll('*')].filter((e) => getComputedStyle(e).transitionDuration.split(',').some((d) => parseFloat(d) > 0)).length,
  }));
  expect(res).toEqual({ animations: 0, transitions: 0 });
  await ctx.close();
});

test('the logo plays its four timings and settles', async ({ page }) => {
  await page.goto(url('claim-struck'));
  const dur = await page.evaluate(() => document.getAnimations().map((a) => a.effect.getComputedTiming().duration));
  for (const d of [140, 220, 240, 550]) expect(dur).toContain(d);
  await page.waitForFunction(() => document.getAnimations().every((a) => a.playState === 'finished'), null, { timeout: 4000 });
});

test('forced colors and print keep the content', async ({ page }) => {
  await page.goto(url('claim-struck'));
  await page.emulateMedia({ forcedColors: 'active' });
  await expect(page.locator('#wl-graph')).toBeVisible();
  await page.emulateMedia({ forcedColors: 'none', media: 'print' });
  for (const id of ['wl-graph', 'wl-outline', 'wl-evidence']) await expect(page.locator('#' + id)).toBeVisible();
  await expect(page.locator('#wl-tabs')).toBeHidden();
  await expect(page.locator('#wl-play')).toBeHidden();
});
