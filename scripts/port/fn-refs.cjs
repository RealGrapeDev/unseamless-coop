'use strict';
// Port tooling: for a function of the new executable, lists the direct calls it
// makes and the data addresses it references (RIP-relative), in order, mapped
// back to our old names where the address map knows them. Addresses only.
//
// usage: node scripts/port/fn-refs.cjs EXE VERIFY_JSON ADDR [ADDR ...]
const fs = require('fs');
const { PE } = require('./pe.cjs');

const [exe, verifyFile, ...addrs] = process.argv.slice(2);
const pe = new PE(exe);
pe.functions();
const BASE = pe.base;
const hex = (n) => '0x' + n.toString(16);
const rows = JSON.parse(fs.readFileSync(verifyFile, 'utf8')).rows;
const known = new Map();
for (const r of rows) {
  const at = r.new || r.proposed;
  if (at) known.set(parseInt(at, 16) - BASE, r);
}
const label = (rva) => {
  const r = known.get(rva);
  return r ? `  = old ${r.old}${r.names ? ' ' + r.names.join(',') : ''}` : '';
};

for (const a of addrs) {
  const [addr, len] = a.split(':');
  const rva = parseInt(addr, 16) - BASE;
  const fn = len ? null : pe.functionAt(rva);
  const begin = fn ? fn.begin : rva;
  const end = fn ? fn.end : rva + (len ? parseInt(len, 16) : 0x40);
  console.log(`== ${hex(BASE + begin)}..${hex(BASE + end)}${fn ? '' : ' (no table entry: first 0x40 bytes)'}`);
  const events = [];
  for (let at = begin; at + 5 <= end; at++) {
    const op = pe.image[at];
    if (op === 0xe8 || op === 0xe9) {
      const t = at + 5 + pe.image.readInt32LE(at + 1);
      if (t > 0 && t < pe.imageSize && pe.isCode(t) && (pe.isFunctionStart(t) || t % 16 === 0)) events.push({ at, text: `${op === 0xe8 ? 'call' : 'jmp '} ${hex(BASE + t)}${label(t)}` });
    }
  }
  for (const ref of pe.dataRefs(begin, end)) {
    // Keep references that look like real operands: preceded by a ModRM byte
    // with mod=00 r/m=101 (RIP-relative).
    const modrm = pe.image[ref.site - 1];
    if ((modrm & 0xc7) !== 0x05) continue;
    const s = pe.section(ref.target);
    events.push({ at: ref.site, text: `data ${hex(BASE + ref.target)} (${s.name})${label(ref.target)}` });
  }
  events.sort((x, y) => x.at - y.at);
  for (const e of events) console.log(`  +${hex(e.at - begin).padEnd(6)} ${e.text}`);
}
