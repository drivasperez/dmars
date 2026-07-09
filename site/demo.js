/**
 * Landing-page demo: auto-running battles between classic hill
 * warriors, rendered into #demo-core. A trimmed-down cousin of the
 * playground renderer in main.js — no editors, no controls; when a
 * round ends it moves on to the next matchup. Colours come from CSS
 * custom properties so the core matches the page in both light and
 * dark themes.
 */

import init, { Battle } from './pkg/dmars.js';
import { MATCHUPS } from './demo-warriors.js';

const CORE_SIZE = 8000;
const MAX_CYCLES = 80000;
const MAX_PROCESSES = 8000;
const MIN_DISTANCE = 100;
const STEPS_PER_FRAME = 200;
const RESTART_DELAY_MS = 2500;
const AGE_CAP = 600;

const canvas = document.getElementById('demo-core');
const status = document.getElementById('demo-status');
const ctx = canvas.getContext('2d', { alpha: false });

let battle = null;
/** @type {Uint8Array | null} owner per cell (0xff = none) */
let owner = null;
/** @type {Uint16Array | null} age in steps since last write per cell */
let age = null;
// Start at a random matchup so repeat visitors don't always see the
// same opener, then cycle in order.
let matchupIdx = Math.floor(Math.random() * MATCHUPS.length);
let matchup = MATCHUPS[matchupIdx];
let cellCols = 0;
let cellRows = 0;
let cellSize = 4;
let palette = readPalette();

const darkQuery = window.matchMedia('(prefers-color-scheme: dark)');
const reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;

await init();

buildBattle();
fitCanvas();
drawAll();

if (reducedMotion) {
  // No animation: run a chunk of the battle in one go and show the
  // resulting core as a still image.
  doStep(15000);
  drawAll();
  updateStatus();
} else {
  requestAnimationFrame(loop);
}

window.addEventListener('resize', () => {
  fitCanvas();
  drawAll();
});

darkQuery.addEventListener('change', () => {
  palette = readPalette();
  drawAll();
});

// ---------- Battle plumbing ---------------------------------------------------

function buildBattle() {
  if (battle) {
    battle.free();
    battle = null;
  }
  battle = new Battle(CORE_SIZE, MAX_CYCLES, MAX_PROCESSES);
  owner = new Uint8Array(CORE_SIZE).fill(0xff);
  age = new Uint16Array(CORE_SIZE);

  // First warrior at 0, the second somewhere random but at least
  // MIN_DISTANCE away (in both directions around the circle) so each
  // round looks a little different.
  matchup = MATCHUPS[matchupIdx % MATCHUPS.length];
  const bPos = MIN_DISTANCE + Math.floor(Math.random() * (CORE_SIZE - 2 * MIN_DISTANCE));
  battle.loadSource(matchup.a.src, 0, matchup.a.name);
  battle.loadSource(matchup.b.src, bPos >>> 0, matchup.b.name);

  for (let wid = 0; wid < battle.warriorCount; wid++) {
    const bounds = battle.warriorBounds(wid);
    if (bounds.length < 2) continue;
    const [pos, len] = bounds;
    for (let i = 0; i < len; i++) owner[(pos + i) % CORE_SIZE] = wid;
  }
}

function doStep(n) {
  for (let i = 0; i < n && !battle.finished; i++) {
    battle.clearWriteLog();
    battle.step();
    const writes = battle.lastWrites();
    for (let j = 0; j < age.length; j++) {
      if (age[j] < AGE_CAP) age[j]++;
    }
    const wid = (battle.cyclesDone - 1) % Math.max(1, battle.warriorCount);
    for (let w = 0; w < writes.length; w++) {
      owner[writes[w]] = wid;
      age[writes[w]] = 0;
    }
  }
}

function loop() {
  doStep(STEPS_PER_FRAME);
  drawAll();
  updateStatus();
  if (battle.finished) {
    setTimeout(() => {
      matchupIdx++;
      buildBattle();
      drawAll();
      requestAnimationFrame(loop);
    }, RESTART_DELAY_MS);
    return;
  }
  requestAnimationFrame(loop);
}

function updateStatus() {
  if (battle.finished) {
    const code = battle.outcomeCode;
    let txt = 'finished';
    if (code === 1) {
      const wid = battle.winnerId;
      txt = `winner: ${battle.warriorName(wid) || `warrior ${wid}`}`;
    } else if (code === 2) txt = 'tie';
    else if (code === 3) txt = 'all dead';
    status.textContent = `${matchup.label} — cycle ${battle.cyclesDone.toLocaleString()} — ${txt}${
      reducedMotion ? '' : ' — next matchup…'
    }`;
  } else {
    status.textContent = `${matchup.label} — cycle ${battle.cyclesDone.toLocaleString()} / ${MAX_CYCLES.toLocaleString()}`;
  }
}

// ---------- Renderer -----------------------------------------------------------

function readPalette() {
  const s = getComputedStyle(document.documentElement);
  return {
    empty: s.getPropertyValue('--core-empty').trim(),
    warriors: [s.getPropertyValue('--core-w0').trim(), s.getPropertyValue('--core-w1').trim()],
    exec: s.getPropertyValue('--core-exec').trim(),
  };
}

function fitCanvas() {
  const dpr = window.devicePixelRatio || 1;
  const cssW = Math.max(200, canvas.clientWidth || canvas.parentElement.clientWidth || 600);
  const cssH = Math.round(cssW * 0.55);
  const aspect = cssW / cssH;
  const rows0 = Math.max(1, Math.round(Math.sqrt(CORE_SIZE / aspect)));
  const cols0 = Math.ceil(CORE_SIZE / rows0);
  const cellW = Math.floor(cssW / cols0);
  const cellH = Math.floor(cssH / rows0);
  cellSize = Math.max(2, Math.min(cellW, cellH));
  cellCols = Math.max(1, Math.floor(cssW / cellSize));
  cellRows = Math.ceil(CORE_SIZE / cellCols);
  canvas.width = Math.floor(cellCols * cellSize * dpr);
  canvas.height = Math.floor(cellRows * cellSize * dpr);
  canvas.style.height = `${cellRows * cellSize}px`;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
}

function drawAll() {
  ctx.fillStyle = palette.empty;
  ctx.fillRect(0, 0, cellCols * cellSize, cellRows * cellSize);
  for (let a = 0; a < CORE_SIZE; a++) {
    const w = owner[a];
    if (w === 0xff) continue;
    const x = (a % cellCols) * cellSize;
    const y = Math.floor(a / cellCols) * cellSize;
    // Bright when freshly written, fading with age.
    ctx.globalAlpha = Math.max(0.18, 1 - age[a] / AGE_CAP);
    ctx.fillStyle = palette.warriors[w % palette.warriors.length];
    ctx.fillRect(x, y, cellSize, cellSize);
  }
  ctx.globalAlpha = 1;

  // Program counters of live warriors.
  const state = battle.warriorState();
  const count = state[0];
  for (let w = 0; w < count; w++) {
    const alive = state[1 + w * 3 + 2];
    if (!alive) continue;
    const pc = state[1 + w * 3];
    const x = (pc % cellCols) * cellSize;
    const y = Math.floor(pc / cellCols) * cellSize;
    ctx.fillStyle = palette.exec;
    ctx.fillRect(x, y, cellSize, cellSize);
    ctx.strokeStyle = palette.warriors[w % palette.warriors.length];
    ctx.lineWidth = 1;
    ctx.strokeRect(x + 0.5, y + 0.5, cellSize - 1, cellSize - 1);
  }
}
