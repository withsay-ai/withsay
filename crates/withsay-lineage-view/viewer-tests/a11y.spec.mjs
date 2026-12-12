// T9 browser half: axe-core (from node_modules, no CDN), a keyboard walk, reduced motion.
import { test, expect } from '@playwright/test';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { out, fixtures } from './payloads.mjs';

const axeSource = fs.readFileSync(createRequire(import.meta.url).resolve('axe-core/axe.min.js'), 'utf8');
const url = (f, frag = '') => 'file://' + path.join(out, f + '.html') + frag;

for (const f of fixtures) {
  for (const scheme of ['light', 'dark']) {
    for (const mode of ['graph', 'story', 'audit']) {
      test(`axe: ${f} / ${scheme} / ${mode}`, async ({ browser }) => {
        const ctx = await browser.newContext({ colorScheme: scheme });
        const page = await ctx.newPage();
        await page.goto(url(f, mode === 'graph' ? '' : '#mode=' + mode));
        await page.evaluate(axeSource); // CDP evaluation: the page's CSP stays in force
        const res = await page.evaluate(() => axe.run(document, { resultTypes: ['violations'] }));
        expect(res.violations.map((v) => v.id + ': ' + v.nodes.map((n) => n.target.join(' ')).slice(0, 3).join(' | '))).toEqual([]);
        await ctx.close();
      });
    }
  }
}

test('keyboard walk: every node is reachable, details open, the story steps, focus returns', async ({ page }) => {
  await page.goto(url('claim-struck'));
  const n = await page.locator('#wl-outline button.ob').count();
  await page.locator('#ob-0').focus();
  await page.keyboard.press('Enter');
  await expect(page.locator('#wl-details')).toBeVisible();
  await expect(page.locator('#wl-details-body h3')).not.toBeEmpty();
  const seen = [];
  for (let k = 0; k < n; k++) {
    seen.push(await page.evaluate(() => document.activeElement.id));
    await page.keyboard.press('ArrowDown');
  }
  expect(seen).toEqual(Array.from({ length: n }, (_, k) => 'ob-' + k));
  await page.keyboard.press('ArrowUp');
  expect(await page.evaluate(() => document.activeElement.id)).toBe('ob-' + (n - 2));
  // following an edge: the claim has several, so a list opens and takes focus
  await page.locator('#ob-0').focus();
  await page.keyboard.press('Enter');
  await page.keyboard.press('ArrowRight');
  expect(await page.evaluate(() => document.activeElement.closest('ul.follow') !== null)).toBe(true);
  await page.keyboard.press('Enter');
  await page.keyboard.press('Escape');
  // story mode steps with the keyboard-reachable buttons
  await page.keyboard.press('s');
  const steps = await page.locator('#wl-story li').count();
  for (let i = 1; i < steps; i++) {
    await page.getByRole('button', { name: 'Next step' }).focus();
    await page.keyboard.press('Enter');
    await expect(page.locator('#wl-story li.cur')).toContainText(/./);
  }
  await expect(page.locator('#wl-live')).not.toBeEmpty();
  await page.keyboard.press('Escape');
  expect(await page.evaluate(() => document.documentElement.getAttribute('data-mode'))).toBe('graph');
  // focus is back on something operable, never lost to <body>
  expect(await page.evaluate(() => document.activeElement && document.activeElement.tagName)).not.toBe('BODY');
});

test('the scrubber dims later nodes and names the position', async ({ page }) => {
  await page.goto(url('claim-struck'));
  await page.keyboard.press('[');
  await expect(page.locator('#wl-asof')).toBeVisible();
  await expect(page.locator('#wl-asof')).toContainText('as recorded up to #');
  expect(await page.locator('#wl-graph .nd.later').count()).toBeGreaterThan(0);
  await expect(page.locator('.later-tag:visible').first()).toContainText('not yet recorded at #');
});

test('reduced motion: nothing is transitioning or animating', async ({ browser }) => {
  const ctx = await browser.newContext({ reducedMotion: 'reduce' });
  const page = await ctx.newPage();
  await page.goto(url('claim-struck'));
  await page.keyboard.press('s');
  await page.getByRole('button', { name: 'Next step' }).click();
  await page.keyboard.press('[');
  const res = await page.evaluate(() => ({
    animations: document.getAnimations().length,
    transitions: [...document.querySelectorAll('*')].filter((e) => getComputedStyle(e).transitionDuration.split(',').some((d) => parseFloat(d) > 0)).length,
  }));
  expect(res).toEqual({ animations: 0, transitions: 0 });
  await ctx.close();
});

test('forced colors and print keep the content', async ({ page }) => {
  await page.goto(url('claim-struck'));
  await page.emulateMedia({ forcedColors: 'active' });
  await expect(page.locator('#wl-graph')).toBeVisible();
  await page.emulateMedia({ forcedColors: 'none', media: 'print' });
  await expect(page.locator('#wl-story')).toBeVisible();
  await expect(page.locator('#wl-evidence')).toBeVisible();
  await expect(page.locator('.tools')).toBeHidden();
});
