// Checks the page Liftgate Studio actually serves. main.mjs builds the page
// from a template literal, so `node --check main.mjs` cannot see errors in
// the browser script (an escape such as \' turns into a bare quote there).
// This loads main.mjs with a stand-in sidecar SDK, renders the page and
// compiles every inline <script>.
//
// Usage: node scripts/check-studio.mjs
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const studio = path.join(root, 'gateway', 'plugin', 'sidecars', 'liftgate_studio', 'main.mjs');
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'liftgate-studio-check-'));
try {
  const sdk = path.join(dir, 'node_modules', 'sidecar_sdk');
  fs.mkdirSync(sdk, { recursive: true });
  fs.writeFileSync(path.join(sdk, 'package.json'), JSON.stringify({ name: 'sidecar_sdk', type: 'module', exports: './index.mjs' }));
  fs.writeFileSync(path.join(sdk, 'index.mjs'), `
export class Response { constructor(body, opts = {}) { this.body = body; this.status = opts.status || 200; } }
export class SidecarApp {
  constructor() { this.pages = new Map(); }
  page(p, fn) { this.pages.set(p, fn); }
  api() {}
  run() { globalThis.__studioApp = this; }
}
`);
  fs.copyFileSync(studio, path.join(dir, 'main.mjs'));
  await import(pathToFileURL(path.join(dir, 'main.mjs')).href);
  const page = globalThis.__studioApp?.pages.get('/');
  if (!page) throw new Error('main.mjs registered no page at /');
  const html = String((await page()).body);
  const scripts = [...html.matchAll(/<script>([\s\S]*?)<\/script>/g)].map((m) => m[1]);
  if (!scripts.length) throw new Error('the Studio page has no inline script');
  for (const [i, src] of scripts.entries()) {
    try {
      new vm.Script(src, { filename: `studio-inline-${i}.js` });
    } catch (e) {
      const line = src.split('\n')[(e.stack.match(/studio-inline-\d+\.js:(\d+)/) || [])[1] - 1] || '';
      console.error(`Liftgate Studio page script ${i}: ${e.message}\n  ${line.trim().slice(0, 200)}`);
      process.exitCode = 1;
    }
  }
  if (!process.exitCode) console.log(`Liftgate Studio page OK (${scripts.length} inline script(s), ${html.length} bytes)`);
} finally {
  fs.rmSync(dir, { recursive: true, force: true });
}
