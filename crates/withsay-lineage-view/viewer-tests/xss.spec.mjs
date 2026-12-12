// T6 browser half: every payload in every slot loads with zero CSP violations, zero dialogs, window.__x unset.
import { test, expect } from '@playwright/test';
import fs from 'node:fs';
import path from 'node:path';
import { out } from './payloads.mjs';

const manifest = JSON.parse(fs.readFileSync(path.join(out, 'xss', 'manifest.json'), 'utf8').toString());

for (const { i, slot, file } of manifest) {
  test(`payload ${i} in ${slot}`, async ({ page }) => {
    const problems = [];
    page.on('dialog', async (d) => { problems.push('dialog: ' + d.message()); await d.dismiss(); });
    page.on('pageerror', (e) => problems.push('pageerror: ' + e.message));
    page.on('console', (m) => { if (m.type() === 'error') problems.push('console: ' + m.text()); });
    page.on('request', (r) => { if (!r.url().startsWith('file:')) problems.push('request: ' + r.url()); });
    await page.addInitScript(() => {
      window.__csp = [];
      document.addEventListener('securitypolicyviolation', (e) => window.__csp.push(e.violatedDirective + ' ' + e.blockedURI));
    });
    await page.goto('file://' + file);
    // exercise every code path that writes ledger text with the script
    await page.locator('#ob-0').click();
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('s');
    await page.getByRole('button', { name: 'Next step' }).click();
    await page.keyboard.press('a');
    await page.keyboard.press('g');
    await page.keyboard.press(']');
    await page.keyboard.press('[');
    await page.keyboard.press('/');
    await page.keyboard.type('x');
    await page.keyboard.press('Escape');
    expect(await page.evaluate(() => window.__x)).toBeUndefined();
    expect(await page.evaluate(() => window.__csp)).toEqual([]);
    expect(problems).toEqual([]);
    // the script never created an element the page did not already have
    expect(await page.evaluate(() => document.querySelectorAll('script').length)).toBe(2);
    expect(await page.evaluate(() => document.querySelectorAll('img,iframe,object,embed,a[href],form').length)).toBe(0);
  });
}
