'use strict';
// Read a Windows crash dump (.dmp, minidump format) and show what was on the
// stacks: the exception, then for the crashing thread (and with --all every
// thread) each stack slot that holds an address inside a loaded module, as
// module+offset. Return addresses are what a stack walk would find; scanning
// for them needs no symbols and no debugger. With --exe and --dll, a slot is
// marked "after a call" when the bytes just before it in that module's file on
// disk are a call instruction (then it really is a return address).
//
// Reads the dump locally; prints module names and offsets only.
//
// usage: node scripts/win/minidump-stack.cjs DUMP [--all] [--slots N] [--file NAME=PATH ...]
const fs = require('fs');
const path = require('path');

const args = process.argv.slice(2);
const dumpPath = args[0];
const all = args.includes('--all');
const slotsAt = args.indexOf('--slots');
const maxSlots = slotsAt >= 0 ? parseInt(args[slotsAt + 1], 10) : 60;
const files = new Map();
args.forEach((a, i) => {
  if (a === '--file') {
    const [n, p] = args[i + 1].split('=');
    files.set(n.toLowerCase(), p);
  }
});

const fd = fs.openSync(dumpPath, 'r');
const read = (pos, len) => {
  const b = Buffer.alloc(len);
  fs.readSync(fd, b, 0, len, pos);
  return b;
};
const head = read(0, 32);
if (head.toString('latin1', 0, 4) !== 'MDMP') throw new Error('not a minidump');
const nStreams = head.readUInt32LE(8);
const dirRva = head.readUInt32LE(12);
const dir = read(dirRva, nStreams * 12);
const streams = new Map();
for (let i = 0; i < nStreams; i++) streams.set(dir.readUInt32LE(i * 12), { size: dir.readUInt32LE(i * 12 + 4), rva: dir.readUInt32LE(i * 12 + 8) });
const hex = (n) => '0x' + n.toString(16);

// Modules.
const modules = [];
{
  const s = streams.get(4);
  const n = read(s.rva, 4).readUInt32LE(0);
  const b = read(s.rva + 4, n * 108);
  for (let i = 0; i < n; i++) {
    const o = i * 108;
    const base = Number(b.readBigUInt64LE(o));
    const size = b.readUInt32LE(o + 8);
    const nameRva = b.readUInt32LE(o + 20);
    const len = read(nameRva, 4).readUInt32LE(0);
    const name = read(nameRva + 4, len).toString('utf16le');
    modules.push({ base, size, name, short: path.basename(name).toLowerCase() });
  }
}
const moduleAt = (a) => modules.find((m) => a >= m.base && a < m.base + m.size);

// Memory: both the small list (5) and the full list (9).
const ranges = [];
if (streams.has(5)) {
  const s = streams.get(5);
  const n = read(s.rva, 4).readUInt32LE(0);
  const b = read(s.rva + 4, n * 16);
  for (let i = 0; i < n; i++) ranges.push({ start: Number(b.readBigUInt64LE(i * 16)), size: b.readUInt32LE(i * 16 + 8), rva: b.readUInt32LE(i * 16 + 12) });
}
if (streams.has(9)) {
  const s = streams.get(9);
  const h = read(s.rva, 16);
  const n = Number(h.readBigUInt64LE(0));
  let rva = Number(h.readBigUInt64LE(8));
  const b = read(s.rva + 16, n * 16);
  for (let i = 0; i < n; i++) {
    const start = Number(b.readBigUInt64LE(i * 16));
    const size = Number(b.readBigUInt64LE(i * 16 + 8));
    ranges.push({ start, size, rva });
    rva += size;
  }
}
const mem = (addr, len) => {
  const r = ranges.find((x) => addr >= x.start && addr + len <= x.start + x.size);
  return r ? read(r.rva + (addr - r.start), len) : null;
};

// On-disk module files for the "after a call" test.
const pes = new Map();
function fileBytesBefore(m, offset, n) {
  if (!files.has(m.short)) return null;
  if (!pes.has(m.short)) {
    const raw = fs.readFileSync(files.get(m.short));
    const pe = raw.readUInt32LE(0x3c);
    const table = pe + 24 + raw.readUInt16LE(pe + 20);
    const secs = [];
    for (let i = 0; i < raw.readUInt16LE(pe + 6); i++) {
      const s = table + i * 40;
      secs.push({ rva: raw.readUInt32LE(s + 12), size: raw.readUInt32LE(s + 8), raw: raw.readUInt32LE(s + 20) });
    }
    pes.set(m.short, { raw, secs });
  }
  const { raw, secs } = pes.get(m.short);
  const s = secs.find((x) => offset - n >= x.rva && offset < x.rva + x.size);
  if (!s) return null;
  const at = s.raw + (offset - n - s.rva);
  return raw.subarray(at, at + n);
}
function afterCall(m, offset) {
  // From the dump first (the module's code as it ran), else from the file.
  const b = mem(m.base + offset - 7, 7) || fileBytesBefore(m, offset, 7);
  if (!b) return null;
  if (b[2] === 0xe8) return 'call';
  if (b[5] === 0xff && (b[6] & 0x38) === 0x10) return 'call reg';
  if (b[4] === 0xff && (b[5] & 0x38) === 0x10) return 'call [reg+d8]';
  if (b[1] === 0xff && (b[2] & 0x38) === 0x10) return 'call [m32]';
  if (b[0] === 0x41 && b[1] === 0xff) return 'call';
  for (let k = 0; k <= 4; k++) if (b[k] === 0xff && (b[k + 1] & 0x38) === 0x10) return 'call';
  return 'no';
}

// Threads.
const threads = [];
{
  const s = streams.get(3);
  const n = read(s.rva, 4).readUInt32LE(0);
  const b = read(s.rva + 4, n * 48);
  for (let i = 0; i < n; i++) {
    const o = i * 48;
    threads.push({
      id: b.readUInt32LE(o),
      stackStart: Number(b.readBigUInt64LE(o + 24)),
      stackSize: b.readUInt32LE(o + 32),
      stackRva: b.readUInt32LE(o + 36),
      ctxSize: b.readUInt32LE(o + 40),
      ctxRva: b.readUInt32LE(o + 44),
    });
  }
}
// Thread names (stream 24, ThreadNamesStream) when present.
if (streams.has(24)) {
  const s = streams.get(24);
  const n = read(s.rva, 4).readUInt32LE(0);
  const b = read(s.rva + 4, n * 12);
  for (let i = 0; i < n; i++) {
    const id = b.readUInt32LE(i * 12);
    const rva = Number(b.readBigUInt64LE(i * 12 + 4));
    const len = read(rva, 4).readUInt32LE(0);
    const t = threads.find((x) => x.id === id);
    if (t) t.name = read(rva + 4, len).toString('utf16le');
  }
}

let crash = null;
if (streams.has(6)) {
  const s = streams.get(6);
  const b = read(s.rva, s.size);
  crash = {
    thread: b.readUInt32LE(0),
    code: b.readUInt32LE(8),
    address: Number(b.readBigUInt64LE(24)),
    ctxRva: b.readUInt32LE(4 + 4 + 152 + 4),
  };
}
const where = (a) => {
  const m = moduleAt(a);
  return m ? `${path.basename(m.name)}+${hex(a - m.base)}` : hex(a);
};

function walk(t, ctxRva) {
  const ctx = read(ctxRva, 0x100);
  const rsp = Number(ctx.readBigUInt64LE(0x98));
  const rip = Number(ctx.readBigUInt64LE(0xf8));
  console.log(`  rip ${where(rip)}  rsp ${hex(rsp)}`);
  const top = t.stackStart + t.stackSize;
  const from = Math.max(rsp, t.stackStart);
  const stack = read(t.stackRva + (from - t.stackStart), Math.max(0, top - from));
  let shown = 0;
  for (let o = 0; o + 8 <= stack.length && shown < maxSlots; o += 8) {
    const v = Number(stack.readBigUInt64LE(o));
    const m = moduleAt(v);
    if (!m) continue;
    const call = afterCall(m, v - m.base);
    if (call === 'no') continue;
    console.log(`  [rsp+${hex(from - rsp + o).padEnd(7)}] ${path.basename(m.name)}+${hex(v - m.base)}${call ? '' : '  (unchecked)'}`);
    shown++;
  }
}

console.log(`dump: ${path.basename(dumpPath)}, ${threads.length} threads, ${modules.length} modules`);
if (crash) {
  console.log(`exception ${hex(crash.code)} at ${where(crash.address)} on thread ${crash.thread}`);
  const t = threads.find((x) => x.id === crash.thread);
  console.log(`=== crashing thread ${crash.thread}${t && t.name ? ' "' + t.name + '"' : ''}`);
  if (t) walk(t, crash.ctxRva);
}
if (all) {
  for (const t of threads) {
    if (crash && t.id === crash.thread) continue;
    const ctx = read(t.ctxRva, 0x100);
    const rip = Number(ctx.readBigUInt64LE(0xf8));
    console.log(`=== thread ${t.id}${t.name ? ' "' + t.name + '"' : ''}: rip ${where(rip)}`);
  }
}
const ours = modules.filter((m) => /unseamless/i.test(m.name));
console.log(`our module: ${ours.map((m) => `${path.basename(m.name)} at ${hex(m.base)} size ${hex(m.size)}`).join(', ') || 'not loaded'}`);
