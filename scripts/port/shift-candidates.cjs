'use strict';
// Port tooling: for a range of old code addresses, lists every shift in
// [LO, HI] that puts each 16-aligned one on a new function start, and how many
// rows of the range accept each shift. Used to settle sparse stretches by hand.
//
// usage: node scripts/port/shift-candidates.cjs NEW_EXE MAP_JSON OLD_FROM OLD_TO SHIFT_LO SHIFT_HI
const fs = require('fs');
const { PE } = require('./pe.cjs');

const [exe, mapFile, from, to, lo, hi] = process.argv.slice(2);
const BASE = 0x140000000;
const hex = (n) => '0x' + n.toString(16);
const pe = new PE(exe);
pe.functions();
const rows = JSON.parse(fs.readFileSync(mapFile, 'utf8')).rows;
const a = parseInt(from, 16);
const b = parseInt(to, 16);
const dLo = parseInt(lo, 16);
const dHi = parseInt(hi, 16);

const tally = new Map();
const picked = rows.filter((r) => r.section === 'text' && parseInt(r.old, 16) >= a && parseInt(r.old, 16) <= b);
for (const r of picked) {
  const rva = parseInt(r.old, 16) - BASE;
  const aligned = rva % 16 === 0;
  const shifts = [];
  if (aligned)
    for (let d = dLo; d <= dHi; d += 0x10)
      if (pe.isFunctionStart(rva + d)) {
        shifts.push(d);
        tally.set(d, (tally.get(d) || 0) + 1);
      }
  const names = (r.names || []).join(',');
  console.log(`${r.old} ${aligned ? 'aligned' : 'inside '} ${shifts.map(hex).join(' ') || '-'}  ${names} ${r.kinds.join('+')}`);
}
console.log('--- shifts by rows accepting them');
for (const [d, n] of [...tally.entries()].sort((x, y) => y[1] - x[1]).slice(0, 8)) console.log(`${hex(d)}: ${n}`);
