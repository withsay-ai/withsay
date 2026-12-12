// Builds the pages the browser tests open, from the fixture and from the hostile fixture, into .out/.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { build, FIXTURE } from '../../../scripts/build-demo.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
export const out = path.join(here, '.out');
const hostile = path.resolve(path.dirname(FIXTURE), 'hostile', 'source-withdrawal-python.json');

export default async function globalSetup() {
  fs.rmSync(out, { recursive: true, force: true });
  fs.mkdirSync(out, { recursive: true });
  fs.writeFileSync(path.join(out, 'walkthrough.html'), build(JSON.parse(fs.readFileSync(FIXTURE, 'utf8'))));
  fs.writeFileSync(path.join(out, 'hostile.html'), build(JSON.parse(fs.readFileSync(hostile, 'utf8'))));
  fs.writeFileSync(path.join(out, 'frame.html'), '<!DOCTYPE html><title>frame</title><iframe sandbox="allow-scripts" src="walkthrough.html" width="1000" height="800"></iframe>\n');
}
