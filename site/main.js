/**
 * dmars · Core War in the browser
 *
 * Drives the editors, the wasm Battle, and the canvas renderer. Kept
 * as a single file because the surface is small enough that splitting
 * it just adds friction.
 */

import init, { Battle, assembleWarrior } from './pkg/dmars.js';
import { PRESETS } from './warriors.js';

// ---------- Constants ---------------------------------------------------------

// Canvas colours come from the CSS custom properties (hex, required —
// `withAlpha` parses them for the age fade) so the core matches the
// page in both light and dark themes.
function readPalette() {
  const s = getComputedStyle(document.documentElement);
  const v = (name) => s.getPropertyValue(name).trim();
  return {
    warriors: [v('--w0'), v('--w1'), v('--w2'), v('--w3')],
    exec: v('--exec'),
    empty: v('--core-empty'),
  };
}
let palette = readPalette();

window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
  palette = readPalette();
  drawAll();
  renderWarriors();
});

// ---------- DOM refs ----------------------------------------------------------

const $ = (id) => document.getElementById(id);
const editors = [$('src-0'), $('src-1')];
const metas = [$('meta-0'), $('meta-1')];
const diags = [$('diag-0'), $('diag-1')];
const presetSelect = $('preset');
const btnReset = $('btn-reset');
const btnStep = $('btn-step');
const btnPlay = $('btn-play');
const speedRange = $('speed');
const speedOut = $('speed-out');
const inpCore = $('core-size');
const inpMaxCycles = $('max-cycles');
const inpMaxProcesses = $('max-processes');
const inpMinDistance = $('min-distance');
const inpRandom = $('random-positions');
const statusOutcome = $('status-outcome');
const statusCycle = $('status-cycle');
const statusAlive = $('status-alive');
const canvas = $('core-canvas');
const ctx = canvas.getContext('2d', { alpha: false });
const hoverline = $('hoverline');
const warriorList = $('warrior-list');

// ---------- State -------------------------------------------------------------

/** @type {Battle | null} */
let battle = null;
/** @type {Uint8Array | null} owner per cell (0xff = none) */
let owner = null;
/** @type {Uint16Array | null} age in steps since last write per cell */
let age = null;
/** Cells touched since the last full repaint — small set we redraw. */
const dirty = new Set();
let pinnedCellInfo = null; // {addr, text}
let playing = false;
let rafHandle = 0;
let stepsPerFrame = 400;

// Renderer geometry, recomputed by `fitCanvas`. Declared up here (not
// next to the renderer functions) so anything called during init —
// in particular `buildBattle` → `fitCanvas` — doesn't trip a TDZ.
let cellCols = 0;
let cellRows = 0;
let cellSize = 4;

// ---------- WASM init ---------------------------------------------------------

await init();

// ---------- Bootstrap UI ------------------------------------------------------

applyPreset(presetSelect.value);
buildBattle();
syncSpeedLabel();
fitCanvas();
window.addEventListener('resize', () => {
  fitCanvas();
  drawAll();
});

// ---------- Editors -----------------------------------------------------------

function applyPreset(key) {
  const preset = PRESETS[key];
  if (!preset) return;
  editors[0].value = preset[1];
  editors[1].value = preset[3];
  metas[0].textContent = preset[0] || '—';
  metas[1].textContent = preset[2] || '—';
}

presetSelect.addEventListener('change', () => {
  applyPreset(presetSelect.value);
  corpusSelects.forEach((sel) => (sel.value = ''));
  buildBattle();
});

// ---------- Corpus presets ------------------------------------------------------

// The build step drops the full hill corpus into corpus/ next to an
// index of names and authors; each editor gets a picker. When the
// site is served without a build (raw dev tree) the fetch fails and
// the pickers just stay empty.
const corpusSelects = [$('corpus-0'), $('corpus-1')];

async function initCorpus() {
  let index;
  try {
    const res = await fetch('corpus/index.json');
    if (!res.ok) return;
    index = await res.json();
  } catch {
    return;
  }
  for (const sel of corpusSelects) {
    for (const w of index) {
      const opt = document.createElement('option');
      opt.value = w.file;
      opt.textContent = w.author ? `${w.name} — ${w.author}` : w.name;
      sel.appendChild(opt);
    }
  }
}

corpusSelects.forEach((sel, i) => {
  sel.addEventListener('change', async () => {
    if (!sel.value) return;
    try {
      const res = await fetch(`corpus/${sel.value}`);
      if (!res.ok) throw new Error(`fetch failed: ${res.status}`);
      editors[i].value = await res.text();
    } catch (e) {
      diags[i].textContent = String(e.message || e);
      diags[i].className = 'diag error';
      return;
    }
    diagnosePreview(i);
    buildBattle();
  });
});

initCorpus();

editors.forEach((textarea, i) => {
  textarea.addEventListener('input', () => {
    // Re-assemble for diagnostics on each input change, but throttle
    // building the actual Battle (which would interrupt playback).
    diagnosePreview(i);
  });
});

// ---------- Controls ----------------------------------------------------------

btnReset.addEventListener('click', () => {
  buildBattle();
});

btnStep.addEventListener('click', () => {
  if (!battle) return;
  setPlaying(false);
  doStep(1);
});

btnPlay.addEventListener('click', () => {
  if (!battle) return;
  if (battle.finished) {
    buildBattle();
  }
  setPlaying(!playing);
});

speedRange.addEventListener('input', () => {
  stepsPerFrame = Number(speedRange.value);
  syncSpeedLabel();
});

[inpCore, inpMaxCycles, inpMaxProcesses, inpMinDistance, inpRandom].forEach((el) => {
  el.addEventListener('change', buildBattle);
});

document.addEventListener('keydown', (e) => {
  if (e.target.tagName === 'TEXTAREA' || e.target.tagName === 'INPUT') return;
  if (e.code === 'Space') {
    e.preventDefault();
    btnPlay.click();
  } else if (e.code === 'KeyS') {
    btnStep.click();
  } else if (e.code === 'KeyR') {
    btnReset.click();
  }
});

canvas.addEventListener('mousemove', onCanvasHover);
canvas.addEventListener('mouseleave', () => {
  if (!pinnedCellInfo) hoverline.textContent = 'hover a cell…';
});
canvas.addEventListener('click', onCanvasClick);

function syncSpeedLabel() {
  speedOut.value = stepsPerFrame.toString();
}

// ---------- Diagnostics-only assembly (no Battle reset) -----------------------

function diagnosePreview(idx) {
  const src = editors[idx].value;
  const diag = diags[idx];
  const meta = metas[idx];
  if (!src.trim()) {
    diag.textContent = '';
    diag.className = 'diag';
    meta.textContent = '—';
    return;
  }
  try {
    const w = assembleWarrior(src, Number(inpCore.value) || 8000, 100);
    const name = w.name || `Warrior ${idx === 0 ? 'A' : 'B'}`;
    const author = w.author ? ` · ${w.author}` : '';
    meta.textContent = `${name}${author} · ${w.length} cells`;
    diag.textContent = w.warnings.length ? w.warnings.join('\n') : 'ok';
    diag.className = w.warnings.length ? 'diag' : 'diag ok';
    w.free();
  } catch (e) {
    diag.textContent = String(e.message || e);
    diag.className = 'diag error';
    meta.textContent = '— error';
  }
}

// ---------- Battle plumbing ---------------------------------------------------

function buildBattle() {
  setPlaying(false);
  if (battle) {
    battle.free();
    battle = null;
  }

  const coreSize = Math.max(100, Number(inpCore.value) || 8000);
  const maxCycles = Math.max(100, Number(inpMaxCycles.value) || 80000);
  const maxProcesses = Math.max(1, Number(inpMaxProcesses.value) || 8000);
  const minDistance = Math.max(1, Number(inpMinDistance.value) || 100);
  const random = inpRandom.checked;

  battle = new Battle(coreSize, maxCycles, maxProcesses);
  owner = new Uint8Array(coreSize).fill(0xff);
  age = new Uint16Array(coreSize);

  // Compile + load each non-empty warrior.
  let firstPos = 0;
  let positions = [];
  const sources = editors
    .map((e, i) => ({ idx: i, src: e.value.trim() }))
    .filter((e) => e.src.length > 0);

  if (sources.length === 0) {
    showOutcome('no warriors');
    drawAll();
    renderWarriors();
    return;
  }

  // Position calculation: the first warrior at 0, the rest at least
  // `minDistance` cells away (and from each other, mod core_size).
  positions.push(0);
  if (random && sources.length > 1) {
    for (let i = 1; i < sources.length; i++) {
      let pos = 0;
      let attempt = 0;
      do {
        pos = Math.floor(Math.random() * coreSize);
        attempt++;
      } while (
        attempt < 200 &&
        positions.some((p) => circDist(p, pos, coreSize) < minDistance)
      );
      positions.push(pos);
    }
  } else {
    for (let i = 1; i < sources.length; i++) {
      positions.push((firstPos + Math.floor(coreSize / sources.length) * i) % coreSize);
    }
  }

  for (let k = 0; k < sources.length; k++) {
    const { idx, src } = sources[k];
    const name = (metas[idx].textContent || '').split(' · ')[0] || `Warrior ${idx === 0 ? 'A' : 'B'}`;
    try {
      battle.loadSource(src, positions[k] >>> 0, name);
      diags[idx].textContent = 'loaded ✓';
      diags[idx].className = 'diag ok';
    } catch (e) {
      diags[idx].textContent = String(e.message || e);
      diags[idx].className = 'diag error';
    }
  }

  // Seed the owner map with each warrior's footprint.
  for (let wid = 0; wid < battle.warriorCount; wid++) {
    const bounds = battle.warriorBounds(wid);
    if (bounds.length < 2) continue;
    const [pos, len] = bounds;
    for (let i = 0; i < len; i++) {
      const a = (pos + i) % coreSize;
      owner[a] = wid;
      age[a] = 0;
    }
  }

  pinnedCellInfo = null;
  hoverline.textContent = 'hover a cell…';
  showOutcome('ready');
  drawAll();
  renderWarriors();
}

function circDist(a, b, n) {
  const d = Math.abs(a - b) % n;
  return Math.min(d, n - d);
}

function doStep(n) {
  if (!battle || battle.finished) return;
  for (let i = 0; i < n; i++) {
    battle.clearWriteLog();
    battle.step();
    const writes = battle.lastWrites();
    const state = battle.warriorState();
    // Bump age of every cell, attribute writes to whichever warrior
    // has the head PC pointing at it (or just mark "exec" for the
    // executing warrior).
    bumpAge();
    // Attribute the writes: round-robin says warrior k executed when
    // offset k from `next_warrior` was dequeued. We don't have access
    // to that easily, so attribute by current PCs instead — close
    // enough for visualisation.
    const wcount = state[0];
    const pcSet = new Map();
    for (let w = 0; w < wcount; w++) {
      const pc = state[1 + w * 3];
      const alive = state[1 + w * 3 + 2];
      if (alive) pcSet.set(pc, w);
    }
    for (let w = 0; w < writes.length; w++) {
      const a = writes[w];
      // Best-effort: pick the warrior whose next PC is nearest to
      // this cell. In practice multi-cell writes within a step come
      // from the same warrior, so we just round-robin attribute to
      // the warrior that just stepped (cyclesDone-1).
      const wid = (battle.cyclesDone - 1) % Math.max(1, battle.warriorCount);
      // Suppress unused 'pcSet' lint by referencing.
      void pcSet;
      owner[a] = wid;
      age[a] = 0;
      dirty.add(a);
    }

    // Mark the about-to-execute PCs so they flash in the next render.
    for (let w = 0; w < wcount; w++) {
      const alive = state[1 + w * 3 + 2];
      if (!alive) continue;
      const pc = state[1 + w * 3];
      // We don't currently distinguish "exec" from "write" in the
      // rendering palette, but bookkeeping is cheap.
      dirty.add(pc);
    }

    if (battle.finished) {
      setPlaying(false);
      break;
    }
  }
  drawDirty();
  updateStatus();
  renderWarriors();
}

function bumpAge() {
  // Aging is cheap because we cap at 600 and use a Uint16Array.
  for (let i = 0; i < age.length; i++) {
    if (age[i] < 600) age[i]++;
  }
}

function setPlaying(p) {
  playing = p;
  btnPlay.textContent = p ? 'Pause ❚❚' : 'Play ▶';
  if (p) {
    cancelAnimationFrame(rafHandle);
    rafHandle = requestAnimationFrame(loop);
  } else {
    cancelAnimationFrame(rafHandle);
  }
}

function loop() {
  if (!playing) return;
  doStep(stepsPerFrame);
  if (playing) rafHandle = requestAnimationFrame(loop);
}

// ---------- Status / list -----------------------------------------------------

function showOutcome(text) {
  statusOutcome.textContent = text;
}

function updateStatus() {
  if (!battle) return;
  statusCycle.textContent = `cycle ${battle.cyclesDone} / ${battle.maxCycles}`;
  statusAlive.textContent = `alive ${battle.aliveCount}`;
  if (battle.finished) {
    const code = battle.outcomeCode;
    let txt = 'finished';
    if (code === 1) {
      const wid = battle.winnerId;
      const name = battle.warriorName(wid) || `warrior ${wid}`;
      txt = `winner: ${name}`;
    } else if (code === 2) txt = 'tie';
    else if (code === 3) txt = 'all dead';
    showOutcome(txt);
  } else {
    showOutcome(playing ? 'running' : 'paused');
  }
}

function renderWarriors() {
  if (!battle) return;
  const state = battle.warriorState();
  const count = state[0];
  warriorList.innerHTML = '';
  for (let w = 0; w < count; w++) {
    const pc = state[1 + w * 3];
    const procs = state[1 + w * 3 + 1];
    const alive = state[1 + w * 3 + 2];
    const name = battle.warriorName(w) || `warrior ${w}`;
    const colour = palette.warriors[w % palette.warriors.length];
    const row = document.createElement('div');
    row.className = `warrior-row${alive ? '' : ' dead'}`;
    row.innerHTML = `
      <span class="warrior-dot" style="--warrior-color: ${colour}"></span>
      <div>
        <div class="wname">${escapeHtml(name)}</div>
        <div class="wmeta">pc=${alive ? pc : '—'} · procs=${procs}</div>
      </div>
      <div class="wpcs">${alive ? '●' : '✕'}</div>
    `;
    warriorList.appendChild(row);
  }
}

function escapeHtml(s) {
  return s.replace(/[&<>"']/g, (c) => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;',
  })[c]);
}

// ---------- Canvas renderer ---------------------------------------------------

function fitCanvas() {
  if (!battle) {
    canvas.width = 800;
    canvas.height = 420;
    return;
  }
  const cs = battle.coreSize;
  const dpr = window.devicePixelRatio || 1;
  // CSS size from the parent panel. `clientWidth` may be 0 on the
  // first call (before layout), so fall back to a reasonable default
  // that the next resize callback will correct.
  const cssW = Math.max(200, canvas.clientWidth || canvas.parentElement.clientWidth);
  const cssH = Math.max(200, canvas.clientHeight || 380);
  // Choose grid dimensions that cover all `cs` cells while filling
  // the canvas. We pick the smallest cell size that both:
  //   * keeps every cell ≥ 2 pixels wide (visible at all),
  //   * fits the entire core into the box without overflow.
  const aspect = cssW / cssH;
  const rows0 = Math.max(1, Math.round(Math.sqrt(cs / aspect)));
  const cols0 = Math.ceil(cs / rows0);
  // Cell size is bounded by both width and height. Then we recompute
  // rows from the integer cellSize so we don't leave a sliver.
  const cellW = Math.floor(cssW / cols0);
  const cellH = Math.floor(cssH / rows0);
  cellSize = Math.max(2, Math.min(cellW, cellH));
  cellCols = Math.max(1, Math.floor(cssW / cellSize));
  cellRows = Math.ceil(cs / cellCols);
  canvas.width = Math.floor(cellCols * cellSize * dpr);
  canvas.height = Math.floor(cellRows * cellSize * dpr);
  canvas.style.width = `${cellCols * cellSize}px`;
  canvas.style.height = `${cellRows * cellSize}px`;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
}

function drawAll() {
  if (!battle) return;
  fitCanvas();
  ctx.fillStyle = palette.empty;
  ctx.fillRect(0, 0, cellCols * cellSize, cellRows * cellSize);
  for (let a = 0; a < battle.coreSize; a++) drawCell(a);
  // Outline the canvas.
  drawPCMarkers();
}

function drawDirty() {
  if (!battle) return;
  // Repaint everything cheaply: aging shifts colours, so a full
  // pass keeps the visualisation consistent without tracking every
  // cell individually.
  for (let a = 0; a < battle.coreSize; a++) drawCell(a);
  drawPCMarkers();
  dirty.clear();
}

function drawCell(addr) {
  const x = (addr % cellCols) * cellSize;
  const y = Math.floor(addr / cellCols) * cellSize;
  const w = owner[addr];
  let fill = palette.empty;
  if (w !== 0xff) {
    const base = palette.warriors[w % palette.warriors.length];
    const a = age[addr];
    // Alpha ramp: bright when fresh, fades to ~0.18 over ~600 steps.
    const alpha = Math.max(0.18, 1 - a / 600);
    fill = withAlpha(base, alpha);
  }
  ctx.fillStyle = fill;
  ctx.fillRect(x, y, cellSize, cellSize);
}

function drawPCMarkers() {
  if (!battle) return;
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

function withAlpha(hex, alpha) {
  const r = parseInt(hex.slice(1, 3), 16);
  const g = parseInt(hex.slice(3, 5), 16);
  const b = parseInt(hex.slice(5, 7), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

// ---------- Hover / click -----------------------------------------------------

function onCanvasHover(e) {
  if (!battle || cellSize === 0) return;
  const rect = canvas.getBoundingClientRect();
  const x = Math.floor((e.clientX - rect.left) / cellSize);
  const y = Math.floor((e.clientY - rect.top) / cellSize);
  const addr = y * cellCols + x;
  if (addr < 0 || addr >= battle.coreSize) return;
  const disasm = battle.disasmAt(addr);
  const w = owner[addr];
  const ownerName = w === 0xff ? '(empty)' : battle.warriorName(w) || `w${w}`;
  hoverline.textContent = `[${addr.toString().padStart(5, '0')}] ${disasm}    ← ${ownerName}`;
}

function onCanvasClick(e) {
  if (!battle || cellSize === 0) return;
  const rect = canvas.getBoundingClientRect();
  const x = Math.floor((e.clientX - rect.left) / cellSize);
  const y = Math.floor((e.clientY - rect.top) / cellSize);
  const addr = y * cellCols + x;
  if (addr < 0 || addr >= battle.coreSize) return;
  const disasm = battle.disasmAt(addr);
  pinnedCellInfo = { addr, text: disasm };
  hoverline.textContent = `pinned [${addr}] ${disasm}`;
}

// ---------- Initial render ----------------------------------------------------

editors.forEach((_, i) => diagnosePreview(i));
updateStatus();
