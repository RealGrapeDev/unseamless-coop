'use strict';
// Port tooling: for single old code addresses, every shift in [LO, HI] at which
// the new build has a function start there, or at which a function the map is
// sure about calls it. Used to settle the few rows the automatic pass leaves.
//
// usage: node scripts/port/probe-shift.cjs NEW_EXE MAP_JSON LO HI OLD [OLD...]
const fs = require('fs');
const { PE } = require('./pe.cjs');

const [exe, mapFile, lo, hi, ...olds] = process.argv.slice(2);
const BASE = 0x140000000;
const hex = (n) => '0x' + n.toString(16);
const pe = new PE(exe);
pe.functions();
const rows = JSON.parse(fs.readFileSync(mapFile, 'utf8')).rows;
const text = pe.sections.find((s) => s.name === '.text');

const callers = new Map();
for (const r of rows) {
  if (r.section !== 'text' || r.confidence !== 'sure' || !r.on_start) continue;
  const fn = pe.functionAt(parseInt(r.new, 16) - BASE);
  if (!fn) continue;
  for (let at = fn.begin; at + 5 <= fn.end; at++) {
    const op = pe.image[at];
    if (op !== 0xe8 && op !== 0xe9) continue;
    const target = at + 5 + pe.image.readInt32LE(at + 1);
    if (target < text.rva || target >= text.rva + text.size) continue;
    if (!callers.has(target)) callers.set(target, new Set());
    callers.get(target).add(r.old);
  }
}
for (const o of olds) {
  const rva = parseInt(o, 16) - BASE;
  console.log(`== ${o}`);
  for (let d = parseInt(lo, 16); d <= parseInt(hi, 16); d += rva % 16 === 0 ? 0x10 : 1) {
    const at = rva + d;
    const start = pe.isFunctionStart(at);
    const by = callers.get(at);
    if (!start && !by) continue;
    const fn = pe.functionAt(at);
    console.log(`  shift ${hex(d)} -> ${hex(BASE + at)}  ${start ? `function start (size ${hex(fn.end - fn.begin)})` : 'no table entry'}  ${by ? 'called by ' + [...by].slice(0, 6).join(',') : ''}`);
  }
}
