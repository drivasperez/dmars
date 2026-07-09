#!/usr/bin/env node
// End-to-end browser smoke test for the dmars site.
//
// Serves the built site from `site/dist/` over HTTP, opens it in
// headless chromium via playwright, and asserts that:
//   * the landing page's auto-running demo battle advances cycles,
//   * the {{VERSION}} placeholder was substituted,
//   * the playground loads without console / page errors,
//   * the playground canvas was sized by `fitCanvas`,
//   * `Step ›` advances the cycle counter,
//   * `Play ▶` runs many cycles per second.
//
// Usage:
//   ./site/build.sh
//   PLAYWRIGHT_BROWSERS_PATH=/opt/pw-browsers node site/smoke-test.mjs
//
// Run from the repo root.

import { chromium } from 'playwright';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const PORT = Number(process.env.PORT || 8767);
const SITE_DIR = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.join(SITE_DIR, 'dist');

if (!fs.existsSync(path.join(ROOT, 'index.html'))) {
  console.error(`no built site at ${ROOT} — run ./site/build.sh first`);
  process.exit(1);
}

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.wasm': 'application/wasm',
  '.json': 'application/json; charset=utf-8',
  '.woff2': 'font/woff2',
};

const server = http.createServer((req, res) => {
  let urlPath = decodeURIComponent(req.url.split('?')[0]);
  if (urlPath === '/') urlPath = '/index.html';
  const filePath = path.join(ROOT, urlPath);
  if (!filePath.startsWith(ROOT)) {
    res.statusCode = 403;
    res.end();
    return;
  }
  fs.readFile(filePath, (err, data) => {
    if (err) {
      res.statusCode = 404;
      res.end(String(err));
      return;
    }
    res.setHeader('content-type', MIME[path.extname(filePath)] || 'application/octet-stream');
    res.end(data);
  });
});

await new Promise((r) => server.listen(PORT, '127.0.0.1', r));
console.log(`server up on http://127.0.0.1:${PORT}`);

let exitCode = 0;
try {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`));
  page.on('console', (msg) => {
    if (msg.type() === 'error') errors.push(`console.error: ${msg.text()}`);
  });

  // ---------- Landing page ----------
  console.log('landing page:');
  await page.goto(`http://127.0.0.1:${PORT}/`, { waitUntil: 'networkidle' });

  const body = await page.textContent('body');
  if (body.includes('{{VERSION}}')) {
    throw new Error('{{VERSION}} placeholder was not substituted');
  }

  await page.waitForFunction(
    () => {
      const s = document.getElementById('demo-status');
      return s && /cycle [1-9]/.test(s.textContent);
    },
    { timeout: 5000 },
  );
  const status1 = await page.textContent('#demo-status');
  await page.waitForTimeout(800);
  const status2 = await page.textContent('#demo-status');
  console.log('  demo status:', status1, '→', status2);
  if (status1 === status2 && !/winner|tie|all dead/.test(status2)) {
    throw new Error(`demo battle is not advancing: ${status2}`);
  }

  const landingShot = path.join(SITE_DIR, '..', 'docs', 'site-screenshot.png');
  fs.mkdirSync(path.dirname(landingShot), { recursive: true });
  await page.screenshot({ path: landingShot, fullPage: true });
  console.log('  screenshot →', landingShot);

  // ---------- Playground ----------
  console.log('playground:');
  await page.goto(`http://127.0.0.1:${PORT}/playground.html`, { waitUntil: 'networkidle' });
  await page.waitForFunction(
    () => {
      const c = document.getElementById('core-canvas');
      return c && c.width > 200;
    },
    { timeout: 5000 },
  );

  const canvasSize = await page.evaluate(() => {
    const c = document.getElementById('core-canvas');
    return { w: c.width, h: c.height };
  });
  console.log('  canvas:', canvasSize);

  await page.click('#btn-step');
  await page.click('#btn-step');
  const cycleText = await page.textContent('#status-cycle');
  console.log('  cycle status:', cycleText);
  if (!/cycle [1-9]/.test(cycleText)) {
    throw new Error(`expected cycle > 0, got: ${cycleText}`);
  }

  await page.click('#btn-play');
  await page.waitForTimeout(800);
  await page.click('#btn-play');
  const cycleText2 = await page.textContent('#status-cycle');
  console.log('  after ~0.8s play:', cycleText2);
  const cycles = Number(cycleText2.match(/cycle (\d+)/)[1]);
  if (cycles < 1000) {
    throw new Error(`play only ran ${cycles} cycles in 0.8s — too slow`);
  }

  // Corpus presets: the index populated both pickers, and choosing a
  // warrior fetches its source into the editor and rebuilds.
  await page.waitForFunction(
    () => document.querySelectorAll('#corpus-0 option').length > 400,
    { timeout: 5000 },
  );
  await page.selectOption('#corpus-0', 'mice.red');
  await page.waitForFunction(
    () => document.getElementById('src-0').value.includes(';name mice'),
    { timeout: 5000 },
  );
  console.log('  corpus preset: mice.red loaded into editor A');

  const playgroundShot = path.join(SITE_DIR, '..', 'docs', 'playground-screenshot.png');
  await page.screenshot({ path: playgroundShot, fullPage: true });
  console.log('  screenshot →', playgroundShot);

  if (errors.length) {
    console.error('PAGE ERRORS:');
    for (const e of errors) console.error('  -', e);
    exitCode = 1;
  } else {
    console.log('\nALL OK');
  }

  await browser.close();
} catch (e) {
  console.error('FAIL:', e);
  exitCode = 1;
} finally {
  server.close();
}
process.exit(exitCode);
