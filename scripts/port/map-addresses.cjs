'use strict';
// Port tooling: carries the addresses this project charted on one game version
// (2.6.2.0) to another executable (2.7.2.0) WITHOUT the old executable.
//
// How: between two builds of the game, code that did not change only moves.
// Every charted function start must land on a function start of the new
// build's function table (.pdata), and neighbours that did not change move by
// the same amount. We walk the old code addresses in order and pick, for each,
// the shift that keeps the most charted function starts on new function starts
// while changing as rarely as possible (a Viterbi pass). The game library's own
// address tables for both versions pin the shift at fixed points.
//
// A second pass adds evidence the first one cannot see (small leaf functions
// have no function-table entry): the functions the first pass is sure about
// are read in the new build, and a charted address that one of them calls at
// the predicted place counts too.
//
// A whole run of charted functions agreeing on one shift is the evidence; one
// address alone proves nothing, so every row reports how well it is supported.
// Read-only data (vtables) is matched against the new build's RTTI vtables.
// Writable data is not mapped here (verify-map.cjs proposes it).
//
// usage: node scripts/port/map-addresses.cjs NEW_EXE OLD_SDK_RVAS NEW_SDK_RVAS [--docs] [--anchors FILE] [--out FILE]
const fs = require('fs');
const path = require('path');
const { PE } = require('./pe.cjs');

const args = process.argv.slice(2);
const outAt = args.indexOf('--out');
const outFile = outAt >= 0 ? args[outAt + 1] : null;
const [exe, oldSdk, newSdk] = args.filter((a, i) => !a.startsWith('--') && args[i - 1] !== '--out' && args[i - 1] !== '--anchors');
const withDocs = args.includes('--docs');
if (!exe || !oldSdk || !newSdk) {
  console.error('usage: node scripts/port/map-addresses.cjs NEW_EXE OLD_SDK_RVAS NEW_SDK_RVAS [--docs] [--anchors FILE] [--out FILE]');
  process.exit(2);
}

const BASE = 0x140000000;
const hex = (n) => (n < 0 ? '-0x' + (-n).toString(16) : '0x' + n.toString(16));
const ADDR = /0x14[0-9a-fA-F]{7}\b|0x1_4[0-9a-fA-F_]{7,9}\b|0x14[0-9a-fA-F]_[0-9a-fA-F_]{6,8}\b/g;
const norm = (s) => parseInt(s.replace(/^0x/i, '').replace(/_/g, ''), 16);

function walk(dir, ext, out) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) {
      if (!['target', 're-output', '.git', 'node_modules'].includes(e.name)) walk(p, ext, out);
    } else if (ext.some((x) => e.name.endsWith(x))) out.push(p);
  }
  return out;
}

// ---- old addresses and where they are named --------------------------------
const old = new Map();
const add = (a, kind, where) => {
  if (a < BASE + 0x1000 || a >= BASE + 0x6000000) return null;
  if (!old.has(a)) old.set(a, { addr: a, rva: a - BASE, where: [], kinds: new Set(), names: [] });
  const e = old.get(a);
  e.kinds.add(kind);
  if (e.where.length < 3) e.where.push(where);
  return e;
};
// `0x1423f84a0/8420/8620` names three addresses: each /suffix replaces the last
// digits of the one before the list.
const SHORTHAND = /(0x14[0-9a-fA-F]{7})((?:\/[0-9a-fA-F]{2,5})+)(?![0-9a-fA-F_x])/g;
function collect(file, kind) {
  const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/);
  lines.forEach((line, n) => {
    const where = `${file.replace(/\\/g, '/')}:${n + 1}`;
    for (const m of line.match(ADDR) || []) add(norm(m), kind, where);
    for (const m of line.matchAll(SHORTHAND)) {
      const head = m[1].slice(2);
      for (const s of m[2].slice(1).split('/')) add(parseInt(head.slice(0, head.length - s.length) + s, 16), kind, where);
    }
  });
}
for (const f of walk('crates', ['.rs'], [])) collect(f, 'source');
if (withDocs) for (const f of walk('docs', ['.md'], [])) collect(f, 'docs');
// Named constants the code really uses: `const X: usize = 0x1_4... - BASE` and
// plain RVAs (`const X_OFFSET: usize = 0x263b6b0;`).
const CONST = /const ([A-Z0-9_]+): usize = (0x[0-9a-fA-F_]{6,12})( - (?:0x1_4000_0000|PREFERRED_BASE))?;/g;
for (const f of walk('crates', ['.rs'], [])) {
  const text = fs.readFileSync(f, 'utf8');
  let m;
  while ((m = CONST.exec(text))) {
    const v = norm(m[2]);
    const a = m[3] ? v : BASE + v;
    if (!m[3] && !/(_RVA|_OFFSET)$/.test(m[1])) continue;
    const e = add(a, 'const', `${f.replace(/\\/g, '/')} ${m[1]}`);
    if (e) e.names.push(m[1]);
  }
}

// RVA lists and `exe_base + 0x...` offsets the code uses.
for (const f of walk('crates', ['.rs'], [])) {
  const text = fs.readFileSync(f, 'utf8');
  const where = f.replace(/\\/g, '/');
  for (const m of text.matchAll(/const ([A-Z0-9_]+_RVAS): \[usize; \d+\] = \[([^\]]+)\];/g))
    for (const lit of m[2].split(',')) {
      const e = add(BASE + norm(lit.trim()), 'const', `${where} ${m[1]}`);
      if (e) e.names.push(m[1]);
    }
  for (const m of text.matchAll(/exe_base \+ (0x[0-9a-fA-F]{6,7})\b/g)) add(BASE + norm(m[1]), 'const', `${where} exe_base + ${m[1]}`);
}
// ---- the new build ----------------------------------------------------------
const pe = new PE(exe);
pe.functions();
const { byVtable } = pe.rtti();
const text = pe.sections.find((s) => s.name === '.text');
const data = pe.sections.find((s) => s.name === '.data');

// ---- the game library's own tables: fixed points ----------------------------
function sdkTable(file) {
  const out = new Map();
  for (const m of fs.readFileSync(file, 'utf8').matchAll(/^\s*([a-z0-9_]+): (0x[0-9a-f]+),/gm)) out.set(m[1], parseInt(m[2], 16));
  return out;
}
const sdkOld = sdkTable(oldSdk);
const sdkNew = sdkTable(newSdk);
const fixed = [];
for (const [name, rva] of sdkOld) {
  if (!sdkNew.has(name)) continue;
  fixed.push({ name, rva, shift: sdkNew.get(name) - rva });
}

// Old sections (the old build is not here): the largest fixed shifts bound them.
const OLD_TEXT_END = text.rva + text.size - 0x3fb0;
const OLD_DATA_START = data.rva - 0x7000;
const kindOf = (rva) => (rva < OLD_TEXT_END ? 'text' : rva < OLD_DATA_START ? 'rdata' : 'data');

const rows = [...old.values()].sort((a, b) => a.rva - b.rva);
for (const r of rows) r.section = kindOf(r.rva);

// ---- code: a Viterbi pass over the shifts -----------------------------------
const STEP = 0x10;
const D_LO = -0x200;
const D_HI = 0x4400;
const STATES = (D_HI - D_LO) / STEP + 1;
const shiftOf = (s) => D_LO + s * STEP;

const textRows = rows.filter((r) => r.section === 'text');
// Fixed points in code join the walk as rows of their own.
const walkRows = textRows.map((r) => ({ rva: r.rva, row: r }));
for (const f of fixed) if (kindOf(f.rva) === 'text') walkRows.push({ rva: f.rva, fixed: f });
walkRows.sort((a, b) => a.rva - b.rva || (a.fixed ? -1 : 1));

// A wrong shift still lands about 1 aligned address in 12 on some function
// start, so a change of shift must be paid for by several rows.
const CHANGE = 3.0; // cost of the shift growing between two rows
const BACK = 12.0; // cost of it shrinking (rare: code was removed)

// callers: new rva -> Set(old address of a sure function that calls it); empty
// in the first pass.
function solve(callers) {
  const emit = (w, s) => {
    const d = shiftOf(s);
    if (w.fixed) return w.fixed.shift === d ? 0 : -1e9;
    const at = w.rva + d;
    if (at <= 0 || !pe.isCode(at)) return -1e6;
    if (w.rva % 16 === 0) return (pe.isFunctionStart(at) ? 1 : 0) + (callers.has(at) ? 1.5 : 0);
    // A site inside a function: it must at least be inside a charted function.
    return pe.functionAt(at) ? 0.25 : 0;
  };
  let prev = new Float64Array(STATES);
  const back = [];
  for (let i = 0; i < walkRows.length; i++) {
    const cur = new Float64Array(STATES);
    const from = new Int32Array(STATES);
    // Best earlier state below s (shift grows) and above s (shift shrinks).
    const below = new Float64Array(STATES);
    const belowAt = new Int32Array(STATES);
    let best = -Infinity;
    let bestAt = -1;
    for (let s = 0; s < STATES; s++) {
      below[s] = best;
      belowAt[s] = bestAt;
      if (prev[s] > best) {
        best = prev[s];
        bestAt = s;
      }
    }
    const above = new Float64Array(STATES);
    const aboveAt = new Int32Array(STATES);
    best = -Infinity;
    bestAt = -1;
    for (let s = STATES - 1; s >= 0; s--) {
      above[s] = best;
      aboveAt[s] = bestAt;
      if (prev[s] > best) {
        best = prev[s];
        bestAt = s;
      }
    }
    for (let s = 0; s < STATES; s++) {
      let v = prev[s];
      let f = s;
      if (i > 0) {
        if (below[s] - CHANGE > v) {
          v = below[s] - CHANGE;
          f = belowAt[s];
        }
        if (above[s] - BACK > v) {
          v = above[s] - BACK;
          f = aboveAt[s];
        }
      }
      cur[s] = v + emit(walkRows[i], s);
      from[s] = f;
    }
    back.push(from);
    prev = cur;
  }
  let s = 0;
  for (let k = 1; k < STATES; k++) if (prev[k] > prev[s]) s = k;
  for (let i = walkRows.length - 1; i >= 0; i--) {
    walkRows[i].shift = shiftOf(s);
    s = back[i][s];
  }
  judge(callers);
}

// Per-row evidence. A row is "anchored" when it is a 16-aligned old address that
// lands on a new function start, or that a sure function calls there. "Run" =
// how many anchored rows in a row share its shift around it; "bracketed" = the
// nearest anchored rows before and after both share it (nothing was inserted or
// removed between them).
function judge(callers) {
  for (const w of walkRows) {
    if (w.fixed) {
      w.onStart = true;
      w.anchored = true;
      continue;
    }
    const at = w.rva + w.shift;
    w.onStart = w.rva % 16 === 0 && pe.isFunctionStart(at);
    w.calledBy = w.rva % 16 === 0 && callers.has(at) ? [...callers.get(at)] : [];
    w.anchored = w.onStart || w.calledBy.length > 0;
  }
  for (let i = 0; i < walkRows.length; i++) {
    const w = walkRows[i];
    if (w.fixed) continue;
    let before = null;
    for (let j = i - 1; j >= 0; j--)
      if (walkRows[j].anchored) {
        before = walkRows[j];
        break;
      }
    let after = null;
    for (let j = i + 1; j < walkRows.length; j++)
      if (walkRows[j].anchored) {
        after = walkRows[j];
        break;
      }
    let run = w.anchored ? 1 : 0;
    for (let j = i - 1; j >= 0 && walkRows[j].shift === w.shift; j--) if (walkRows[j].anchored) run++;
    for (let j = i + 1; j < walkRows.length && walkRows[j].shift === w.shift; j++) if (walkRows[j].anchored) run++;
    const r = w.row;
    r.shift = w.shift;
    r.new = r.rva + w.shift;
    r.onStart = w.onStart;
    r.calledBy = w.calledBy;
    r.run = run;
    r.bracketed = !!(before && after && before.shift === w.shift && after.shift === w.shift);
    const fn = pe.functionAt(r.new);
    r.inFunction = fn ? { begin: fn.begin, end: fn.end } : null;
    // Sure: anchored (or bracketed by anchors) inside a run of 5 or more.
    // Likely: the same with a shorter run. Else: needs a hand check.
    const ok = w.anchored || r.bracketed;
    r.confidence = ok && run >= 5 ? 'sure' : ok && run >= 2 ? 'likely' : 'check';
  }
}

// What the sure functions call (direct calls and tail jumps to 16-aligned code).
function sureCallers() {
  const callers = new Map();
  for (const r of textRows) {
    if (r.confidence !== 'sure' || !r.onStart) continue;
    const fn = pe.functionAt(r.new);
    if (!fn || fn.begin !== r.new) continue;
    for (let at = fn.begin; at + 5 <= fn.end; at++) {
      const op = pe.image[at];
      if (op !== 0xe8 && op !== 0xe9) continue;
      const target = at + 5 + pe.image.readInt32LE(at + 1);
      if (target < text.rva || target >= text.rva + text.size || target % 16 !== 0) continue;
      if (!callers.has(target)) callers.set(target, new Set());
      callers.get(target).add(hex(r.addr));
    }
  }
  return callers;
}

solve(new Map());
let passes = 1;
for (; passes < 4; passes++) {
  const before = walkRows.map((w) => w.shift).join(',');
  solve(sureCallers());
  if (walkRows.map((w) => w.shift).join(',') === before) break;
}

// ---- read-only and writable data: fixed points, then what lies between them -----
// There is no function table to line data up against. Fixed points are: the game
// library's own tables, the hand-verified anchors file, and runs of old vtable
// addresses that land on new RTTI vtables together. A row between two fixed
// points with the same shift takes it; where they differ, the row needs evidence
// of its own (a new vtable there, or a sure function touching that address).
const anchorsAt = args.indexOf('--anchors');
const manual = anchorsAt >= 0 ? JSON.parse(fs.readFileSync(args[anchorsAt + 1], 'utf8').replace(/^\uFEFF/, '')) : { data: [], rdata: [] };
const anchors = [];
for (const f of fixed) if (kindOf(f.rva) !== 'text') anchors.push({ rva: f.rva, shift: f.shift, why: `game library table (${f.name})` });
for (const a of [...(manual.rdata || []), ...(manual.data || [])])
  anchors.push({ rva: parseInt(a.old, 16) - BASE, shift: parseInt(a.new, 16) - parseInt(a.old, 16), why: `anchors file: ${a.why}` });

const isVtable = (rva) => byVtable.has(rva);
const vtables = [...byVtable.keys()].sort((a, b) => a - b);
const rdataRows = rows.filter((r) => r.section === 'rdata');
// Runs of old vtable addresses: clusters split at 0x20000 gaps; a cluster whose
// best shift puts 3 or more of its rows on new vtables (and beats the runner-up)
// makes those rows fixed points.
let cluster = [];
const clusters = [];
for (const r of rdataRows) {
  if (cluster.length && r.rva - cluster[cluster.length - 1].rva > 0x20000) {
    clusters.push(cluster);
    cluster = [];
  }
  cluster.push(r);
}
if (cluster.length) clusters.push(cluster);
for (const c of clusters) {
  const tally = new Map();
  for (const r of c) {
    for (const v of vtables) {
      const d = v - r.rva;
      if (d < 0x3000) continue;
      if (d > 0x8000) break;
      tally.set(d, (tally.get(d) || 0) + 1);
    }
  }
  const ranked = [...tally.entries()].sort((a, b) => b[1] - a[1]);
  const [d, votes] = ranked[0] || [null, 0];
  const second = ranked[1] ? ranked[1][1] : 0;
  if (d === null || votes < 3 || votes <= second) continue;
  for (const r of c) if (isVtable(r.rva + d)) anchors.push({ rva: r.rva, shift: d, why: `vtable run (${votes} old vtables land on new ones together)` });
}

// What the sure functions touch: RIP-relative operands (ModRM mod=00 r/m=101). An
// instruction may end in an immediate of 1, 2 or 4 bytes after the displacement,
// so each of those ends is a possible target.
const touches = new Map();
for (const r of textRows) {
  if (r.confidence !== 'sure' || !r.onStart) continue;
  const fn = pe.functionAt(r.new);
  if (!fn || fn.begin !== r.new) continue;
  for (let at = fn.begin + 1; at + 4 <= fn.end; at++) {
    if ((pe.image[at - 1] & 0xc7) !== 0x05) continue;
    const disp = pe.image.readInt32LE(at);
    for (const tail of [0, 1, 2, 4]) {
      const target = at + 4 + tail + disp;
      if (target <= 0 || target >= pe.imageSize) continue;
      const s = pe.section(target);
      if (!s || s.exec) continue;
      if (!touches.has(target)) touches.set(target, new Set());
      touches.get(target).add(hex(r.addr));
    }
  }
}

for (const kind of ['rdata', 'data']) {
  const fixedHere = anchors.filter((a) => kindOf(a.rva) === kind).sort((a, b) => a.rva - b.rva);
  for (const r of rows.filter((x) => x.section === kind)) {
    const exact = fixedHere.find((a) => a.rva === r.rva);
    let below = null;
    let above = null;
    for (const a of fixedHere) {
      if (a.rva <= r.rva) below = a;
      if (a.rva >= r.rva && !above) above = a;
    }
    const evidence = (d) => {
      const at = r.rva + d;
      const out = [];
      if (kind === 'rdata' && isVtable(at)) out.push(`new vtable of ${byVtable.get(at).name}`);
      if (touches.has(at)) out.push(`touched by ${[...touches.get(at)].slice(0, 3).join(', ')}`);
      return out;
    };
    let shift = null;
    let confidence = 'check';
    let why = [];
    if (exact) {
      shift = exact.shift;
      confidence = 'sure';
      why = [exact.why, ...evidence(shift)];
    } else if (below && above && below.shift === above.shift) {
      shift = below.shift;
      why = evidence(shift);
      confidence = why.length ? 'sure' : 'likely';
      why.push(`between fixed points ${hex(BASE + below.rva)} and ${hex(BASE + above.rva)}, both ${hex(shift)}`);
    } else {
      const candidates = [...new Set([below, above].filter(Boolean).map((a) => a.shift))];
      const backed = candidates.filter((d) => evidence(d).length);
      if (backed.length === 1) {
        shift = backed[0];
        confidence = 'likely';
        why = evidence(shift);
        why.push('fixed points on each side disagree; only this shift has evidence');
      }
    }
    r.shift = shift;
    r.new = shift === null ? null : r.rva + shift;
    r.onVtable = shift !== null && isVtable(r.new);
    r.class = r.onVtable ? byVtable.get(r.new).name : null;
    r.confidence = confidence;
    r.why = why;
  }
}
// ---- output ---------------------------------------------------------------------
const result = {
  exe: path.basename(exe),
  image_base: hex(BASE),
  passes,
  fixed_points: fixed.filter((f) => kindOf(f.rva) === 'text').map((f) => ({ name: f.name, old: hex(BASE + f.rva), shift: hex(f.shift) })),
  rows: rows.map((r) => ({
    old: hex(r.addr),
    section: r.section,
    new: r.new == null ? null : hex(BASE + r.new),
    shift: r.shift == null ? null : hex(r.shift),
    confidence: r.confidence || 'unmapped',
    on_start: r.onStart,
    called_by: r.calledBy && r.calledBy.length ? r.calledBy.slice(0, 6) : undefined,
    on_vtable: r.onVtable,
    class: r.class || undefined,
    why: r.why && r.why.length ? r.why : undefined,
    run: r.run,
    bracketed: r.bracketed,
    in_function: r.inFunction ? [hex(BASE + r.inFunction.begin), hex(BASE + r.inFunction.end)] : undefined,
    kinds: [...r.kinds],
    names: r.names.length ? r.names : undefined,
    where: r.where,
  })),
};
const summary = { total: rows.length, passes };
for (const r of result.rows) {
  const k = `${r.section}:${r.confidence}`;
  summary[k] = (summary[k] || 0) + 1;
}
if (outFile) fs.writeFileSync(outFile, JSON.stringify(result, null, 1));
console.log(JSON.stringify(summary, null, 1));
