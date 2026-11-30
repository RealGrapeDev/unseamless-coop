'use strict';
// Port tooling: looks at a few bytes of the game executable at given addresses
// and decodes the simple things the port needs to check (a call or jump and
// where it goes, the enclosing function from the function table). For local
// study only: never paste its output into the repo (clean-room rule).
//
// usage: node scripts/port/peek.cjs EXE ADDR[:COUNT] [ADDR[:COUNT] ...]
const { PE } = require('./pe.cjs');

const [exe, ...specs] = process.argv.slice(2);
const pe = new PE(exe);
pe.functions();
const BASE = pe.base;
const hex = (n) => '0x' + n.toString(16);

for (const spec of specs) {
  const [a, c] = spec.split(':');
  const rva = parseInt(a, 16) - BASE;
  const count = c ? parseInt(c, 10) : 16;
  const bytes = [...pe.image.subarray(rva, rva + count)].map((b) => b.toString(16).padStart(2, '0')).join(' ');
  const fn = pe.functionAt(rva);
  const where = fn ? `in function ${hex(BASE + fn.begin)}..${hex(BASE + fn.end)} (+${hex(rva - fn.begin)})` : 'no function-table entry';
  console.log(`${hex(BASE + rva)}  ${bytes}`);
  console.log(`    ${where}${pe.isFunctionStart(rva) ? '  [function start]' : ''}`);
  // Calls and jumps in the window, with their targets.
  for (let i = 0; i + 5 <= count; i++) {
    const op = pe.image[rva + i];
    if (op !== 0xe8 && op !== 0xe9) continue;
    const target = rva + i + 5 + pe.image.readInt32LE(rva + i + 1);
    if (target <= 0 || target >= pe.imageSize || !pe.isCode(target)) continue;
    console.log(`    +${hex(i)}: ${op === 0xe8 ? 'call' : 'jmp'} ${hex(BASE + target)}${pe.isFunctionStart(target) ? ' [function start]' : ''}`);
  }
  // The call that returns to this address, if the 5 bytes before are one.
  if (pe.image[rva - 5] === 0xe8) {
    const target = rva + pe.image.readInt32LE(rva - 4);
    if (target > 0 && target < pe.imageSize && pe.isCode(target)) console.log(`    follows: call ${hex(BASE + target)}${pe.isFunctionStart(target) ? ' [function start]' : ''}`);
  }
}
