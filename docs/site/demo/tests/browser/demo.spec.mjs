// D9: axe in both themes, a keyboard-only walk of every control, 320 px and 200% zoom, reduced motion, scripts off,
// hostile text, the sandboxed frame. axe-core comes from node_modules (no CDN); every page is a local file.
import { test, expect } from '@playwright/test';
import fs from 'node:fs';
import path from 'node:path';
import { createRequire } from 'node:module';
import { out } from './global-setup.mjs';

const axeSource = fs.readFileSync(createRequire(import.meta.url).resolve('axe-core/axe.min.js'), 'utf8');
const url = (f, frag = '') => 'file://' + path.join(out, f) + frag;

async function axe(page) {
  await page.waitForFunction(() => document.getAnimations().every((a) => a.playState === 'finished'));
  await page.evaluate(axeSource); // CDP evaluation: the page's CSP stays in force
  const res = await page.evaluate(() => axe.run(document, { resultTypes: ['violations'] }));
  return res.violations.map((v) => v.id + ': ' + v.nodes.map((n) => n.target.join(' ')).slice(0, 3).join(' | '));
}

// presses every reveal button of every state, so axe sees every receipt, stamp and slip the page can show
async function revealAll(page) {
  await page.locator('#s6').getByRole('button', { name: 'Approve this plan' }).click();
  await page.locator('#s6').getByRole('radio', { name: 'Hold back the sales store' }).click();
  await page.locator('#s6').getByRole('button', { name: 'Approve this plan' }).click();
  await page.locator('#s6').getByRole('radio', { name: 'All three known channels' }).click();
  const s7 = page.locator('#s7');
  await s7.getByRole('radio', { name: 'After round 1' }).click();
  for (const n of ['Run the check', 'Ask the agents again', 'Run the check', 'Approve round 2', 'Ask the agents again', 'Run the check']) await s7.getByRole('button', { name: n, exact: true }).click();
  await s7.getByRole('radio', { name: 'Hold back the sales store' }).click();
  await s7.getByRole('radio', { name: 'After the plan' }).click();
  for (const n of ['Ask the agents again', 'Run the check']) await s7.getByRole('button', { name: n, exact: true }).click();
  await page.locator('#s8').getByRole('button', { name: 'Change one byte' }).click();
}

for (const scheme of ['light', 'dark']) {
  test(`axe: initial and every state revealed / ${scheme}`, async ({ browser }) => {
    const ctx = await browser.newContext({ colorScheme: scheme });
    const page = await ctx.newPage();
    await page.goto(url('walkthrough.html'));
    expect(await axe(page)).toEqual([]);
    await revealAll(page);
    expect(await axe(page)).toEqual([]);
    await ctx.close();
  });
}

test('axe: the no-script render (script removed, every pane in the document) and the hostile page', async ({ browser }) => {
  const ctx = await browser.newContext();
  const page = await ctx.newPage();
  const noScript = fs.readFileSync(path.join(out, 'walkthrough.html'), 'utf8').replace(/<script>[\s\S]*<\/script>/, '');
  await page.setContent(noScript);
  expect(await page.locator('button:visible').count()).toBe(0);
  expect(await axe(page)).toEqual([]);
  await page.goto(url('hostile.html'));
  expect(await axe(page)).toEqual([]);
  await ctx.close();
});

test('keyboard only: every control is reachable and works from the keyboard', async ({ page }) => {
  await page.goto(url('walkthrough.html'));
  await page.keyboard.press('Tab');
  await expect(page.locator('.skip')).toBeFocused();
  // arrow keys move the plan choice and select it
  const plan = page.locator('#s6').getByRole('radiogroup', { name: 'Plan' });
  await plan.getByRole('radio', { name: 'All three known channels' }).focus();
  await page.keyboard.press('ArrowRight');
  await expect(plan.getByRole('radio', { name: 'Hold back the sales store' })).toHaveAttribute('aria-checked', 'true');
  await expect(plan.getByRole('radio', { name: 'Hold back the sales store' })).toBeFocused();
  await page.keyboard.press('ArrowLeft');
  await expect(plan.getByRole('radio', { name: 'All three known channels' })).toHaveAttribute('aria-checked', 'true');
  // one tab stop per radiogroup
  expect(await plan.locator('[role=radio][tabindex="0"]').count()).toBe(1);
  // Enter on the primary button reveals the recorded receipts and announces it
  const approve = page.locator('#s6').getByRole('button', { name: 'Approve this plan' });
  await approve.focus();
  await page.keyboard.press('Enter');
  await expect(page.locator('#s6 [data-p=main] .item.on')).toHaveCount(1);
  await expect(page.locator('#live')).toContainText('Plan approved by its hash');
  // the step links move focus to the step heading
  await page.locator('.steps a', { hasText: '7' }).focus();
  await page.keyboard.press('Enter');
  await expect(page.locator('#h-s7')).toBeFocused();
  await expect(page.locator('.steps a[aria-current=step]')).toHaveText('7');
  // moment, ask, check, round 2 from the keyboard, and the live sentence for the last check
  const s7 = page.locator('#s7');
  await s7.getByRole('radio', { name: 'After round 1' }).focus();
  await page.keyboard.press('Space');
  await expect(s7.getByRole('radio', { name: 'After round 1' })).toHaveAttribute('aria-checked', 'true');
  for (const n of ['Run the check', 'Ask the agents again', 'Run the check']) {
    await s7.getByRole('button', { name: n, exact: true }).focus();
    await page.keyboard.press('Enter');
  }
  await expect(page.locator('#live')).toContainText('Check 2: CONTRADICTED');
  await expect(s7.locator('.str').first()).toBeVisible();
  await s7.getByRole('button', { name: 'Approve round 2' }).focus();
  await page.keyboard.press('Enter');
  await expect(s7.getByRole('radio', { name: 'After round 2' })).toHaveAttribute('aria-checked', 'true');
  for (const n of ['Ask the agents again', 'Run the check']) {
    await s7.getByRole('button', { name: n, exact: true }).focus();
    await page.keyboard.press('Enter');
  }
  await expect(page.locator('#live')).toContainText('Check 3: UNVERIFIABLE');
  await expect(s7.locator('.pane[data-m=r2] .chk .stamp.u.big')).toBeVisible();
  // the ledger slider works from the keyboard and marks the step that wrote the receipt at the handle
  const slider = page.locator('#s8 .pane[data-p=main] input[type=range]');
  await slider.focus();
  await page.keyboard.press('Home');
  await expect(page.locator('#s8 .pane[data-p=main] output')).toContainText('Index 0 of 43');
  await page.keyboard.press('End');
  await expect(page.locator('.steps a.mk')).toHaveCount(1);
  // the state is mirrored in the fragment
  expect(await page.evaluate(() => location.hash)).toMatch(/plan=main&moment=r2/);
  // each interactive element has a name and is at least 24 px square
  const small = await page.evaluate(() =>
    [...document.querySelectorAll('button, a[href], input, summary, [role=radio]')].filter((e) => e.offsetParent !== null).map((e) => [e, e.getBoundingClientRect()]).filter(([e, r]) => (r.width < 24 || r.height < 24) && !e.closest('.sr')).map(([e]) => e.outerHTML.slice(0, 80)),
  );
  expect(small).toEqual([]);
});

test('plans never mix: with the held-back plan no ledger-0 receipt of step 6 on is visible, and the reverse', async ({ page }) => {
  await page.goto(url('walkthrough.html'));
  await revealAll(page);
  const visible = (l) => page.locator(`#s6 .rc[data-l="${l}"], #s7 .rc[data-l="${l}"], #s8 .rc[data-l="${l}"]`).evaluateAll((els) => els.filter((e) => e.offsetParent !== null).length);
  await page.locator('#s6').getByRole('radio', { name: 'Hold back the sales store' }).click();
  expect(await visible(0)).toBe(0);
  expect(await visible(1)).toBeGreaterThan(0);
  await page.locator('#s6').getByRole('radio', { name: 'All three known channels' }).click();
  expect(await visible(1)).toBe(0);
  expect(await visible(0)).toBeGreaterThan(0);
});

test('320 px and 200% zoom: no horizontal scroll of the page; tables scroll in their own box', async ({ browser }) => {
  for (const width of [320, 640]) {
    const ctx = await browser.newContext({ viewport: { width, height: 700 } });
    const page = await ctx.newPage();
    await page.goto(url('walkthrough.html'));
    await revealAll(page);
    expect(await page.evaluate(() => document.documentElement.scrollWidth), `${width}`).toBeLessThanOrEqual(width);
    const over = await page.evaluate((w) => [...document.querySelectorAll('body *')].filter((e) => !e.closest('.tscroll') && e.getBoundingClientRect().width > 0 && e.getBoundingClientRect().right > w + 1).map((e) => e.tagName + '.' + e.className).slice(0, 5), width);
    expect(over).toEqual([]);
    // the focused element is never under the sticky bar
    await page.locator('#s7').getByRole('button', { name: 'Run the check', exact: true }).focus();
    const clear = await page.evaluate(() => document.activeElement.getBoundingClientRect().top >= document.querySelector('.top').getBoundingClientRect().bottom - 1);
    expect(clear).toBe(true);
    await ctx.close();
  }
});

test('reduced motion: every end state appears at once, the strike is still drawn, nothing animates', async ({ browser }) => {
  const ctx = await browser.newContext({ reducedMotion: 'reduce' });
  const page = await ctx.newPage();
  await page.goto(url('walkthrough.html'));
  await revealAll(page);
  await page.locator('#s7').getByRole('radio', { name: 'Hold back the sales store' }).click();
  expect(await page.evaluate(() => document.getAnimations().length)).toBe(0);
  const strike = await page.evaluate(() => { const s = [...document.querySelectorAll('.str')].find((e) => e.offsetParent); const a = getComputedStyle(s, '::after'); return { h: a.height, t: a.transform, c: a.content }; });
  expect(strike.c).not.toBe('none');
  expect(parseFloat(strike.h)).toBeGreaterThan(2);
  expect(await page.evaluate(() => [...document.querySelectorAll('.sec')].every((s) => getComputedStyle(s).transform === 'none'))).toBe(true);
  await ctx.close();
});

test('motion with the default setting uses only the brand movements', async ({ page }) => {
  await page.goto(url('walkthrough.html'));
  const names = await page.evaluate(() => [...new Set(document.getAnimations().map((a) => a.animationName ?? a.transitionProperty))]);
  for (const n of names) expect(['dash', 'draw', 'draw2', 'land', 'up', 'transform', 'background-color', 'color']).toContain(n);
});

test('scripts off: the whole record is in the page and nothing inert is shown', async ({ browser }) => {
  const ctx = await browser.newContext({ javaScriptEnabled: false });
  const page = await ctx.newPage();
  await page.goto(url('walkthrough.html'));
  for (const id of ['s1', 's2', 's3', 's4', 's5', 's6', 's7', 's8', 'limits']) await expect(page.locator('#' + id)).toBeVisible();
  expect(await page.locator('button:visible, input:visible').count()).toBe(0);
  await expect(page.getByText('If the sales store is held back').first()).toBeVisible();
  await expect(page.locator('#s7 .rc[data-l="1"]').first()).toBeVisible();
  await expect(page.locator('#s7 .rc[data-l="0"]').first()).toBeVisible();
  await expect(page.locator('code.cmd', { hasText: 'withsay lineage --check-bundle bundle-source --key key.pub' })).toBeVisible();
  await ctx.close();
});

test('hostile text does not execute: no dialog, no request, no extra node, in the page and in the frame', async ({ browser }) => {
  const ctx = await browser.newContext();
  const page = await ctx.newPage();
  const dialogs = [];
  const requests = [];
  page.on('dialog', (d) => { dialogs.push(d.message()); void d.dismiss(); });
  page.on('request', (r) => { if (!/^(file|data):/.test(r.url())) requests.push(r.url()); });
  page.on('pageerror', (e) => dialogs.push(String(e)));
  await page.goto(url('hostile.html'));
  await revealAll(page);
  expect(await page.locator('img').count()).toBe(0);
  expect(await page.locator('script').count()).toBe(1);
  await expect(page.locator('h1')).toContainText('<script>alert(1)</script>');
  expect(await page.evaluate(() => document.querySelectorAll('[onerror], [onclick]:not(#brand)').length)).toBe(0);
  // the hostile page in a sandboxed frame: scripts run, but it has no origin of its own to reach
  await page.goto(url('frame.html'));
  expect(dialogs).toEqual([]);
  expect(requests).toEqual([]);
  await ctx.close();
});

test('inside a sandboxed frame the download, lineage and copy controls are not rendered', async ({ page }) => {
  await page.goto(url('frame.html'));
  const f = page.frameLocator('iframe');
  await expect(f.locator('html.framed')).toHaveCount(1);
  await expect(f.locator('a[download]')).toBeHidden();
  await expect(f.locator('code.cmd + button')).toHaveCount(0);
  await expect(f.locator('.fo').first()).toBeVisible();
  // a state switch still works there; the fragment is not written
  await f.getByRole('radio', { name: 'Hold back the sales store' }).first().click();
  await expect(f.locator('html')).toHaveAttribute('data-plan', 'branch');
});

test('the logo draws and can be replayed from the keyboard; the full page offers the download', async ({ page }) => {
  await page.goto(url('walkthrough.html'));
  await expect(page.locator('#brand')).toHaveAttribute('role', 'button');
  await page.locator('#brand').focus();
  await page.keyboard.press('Enter');
  await expect(page.locator('#brand')).toHaveClass(/go/);
  await expect(page.getByRole('link', { name: 'Download the pack' })).toBeVisible();
});
