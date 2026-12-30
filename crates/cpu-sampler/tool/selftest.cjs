#!/usr/bin/env node
'use strict';
// Checks the offline tool against the game's exe on disk (read only) with a made-up sampler file: known places must come
// out under their known names, waits as waits, and a damaged file must still read.
//   node tool/selftest.cjs [EXE]
const assert = require('assert');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { analyze, label } = require('./report.cjs');
const { Image, identity } = require('./names.cjs');

const exe = process.argv[2] || 'c:/program files (x86)/steam/steamapps/common/ELDEN RING/Game/eldenring.exe';
const image = new Image(exe);
const block = (kind, count, time, frame, body) => {
  const h = Buffer.alloc(32);
  h.write('CPUS', 0, 'latin1');
  h.writeUInt16LE(kind, 4);
  h.writeUInt16LE(1, 6);
  h.writeUInt32LE(body.length, 8);
  h.writeUInt32LE(count, 12);
  h.writeBigInt64LE(BigInt(time), 16);
  h.writeUInt32LE(frame, 24);
  let sum = 0x811c9dc5;
  for (const b of body) sum = Math.imul(sum ^ b, 0x01000193);
  h.writeUInt32LE(sum >>> 0, 28);
  return Buffer.concat([h, body]);
};
const json = (o) => block(1, 1, 0, 0, Buffer.from(JSON.stringify(o)));
const rva = (va) => va - 0x140000000;
// Inside: the frame limiter, the join's loop (a chained piece), a virtual function found by class, plain code.
const virtual = [...image.virtuals()].find(([f, v]) => v.name === '.?AVCSTaskImp@CS@@' && v.classes === 1 && image.pe.functionAt(f));
const places = [rva(0x140e86200), rva(0x1426a4500), virtual[0] + 1, rva(0x140ded900)];
const nodes = [[0, rva(0x140c91aa6)], [1, rva(0x140deda34)]];
const nodeBody = Buffer.alloc(24);
nodes.forEach(([p, o], i) => {
  nodeBody.writeUInt32LE(p, i * 12);
  nodeBody.writeUInt32LE(o, i * 12 + 4);
});
const sampleBody = Buffer.alloc(80);
places.forEach((o, i) => {
  sampleBody.writeUInt32LE(o, i * 20);
  sampleBody.writeUInt32LE(2, i * 20 + 4);
  sampleBody.writeUInt16LE(1, i * 20 + 12);
  sampleBody.writeUInt16LE(0x4a, i * 20 + 14);
  sampleBody.writeUInt16LE(1000, i * 20 + 16);
});
const frameBody = Buffer.alloc(12);
frameBody.writeUInt32LE(160000, 4);
frameBody.writeUInt32LE((1 | (1 << 30)) >>> 0, 8);
const all = Buffer.concat([
  json({ k: 'header', exe: 'eldenring.exe', exe_id: identity(exe), qpc_hz: 1e7, frame_budget_us: 200, phases: [] }),
  json({ k: 'module', n: 0, name: 'eldenring.exe', base: '140000000', size: image.pe.imageSize, stamp: 0 }),
  json({ k: 'thread', id: 1, slot: 0, main: true, name: '' }),
  block(3, 2, 0, 1, nodeBody),
  block(2, 4, 0, 0, sampleBody),
  block(4, 1, 0, 0, frameBody),
]);
const file = path.join(os.tmpdir(), `cpu-sampler-selftest-${process.pid}.csp`);
try {
  fs.writeFileSync(file, all);
  let r = analyze(file);
  assert.deepStrictEqual(r.warnings, []);
  const main = r.sides.main;
  const names = [...main.self].map(([f]) => label(f));
  console.log(names.join('\n') + '\n' + [...main.waits.keys()].join('\n') + '\n' + r.phaseName(0x4a));
  assert(names.some((n) => n.startsWith('0x140e85f20 CSFlipper')));
  assert(names.some((n) => n.startsWith('0x1426a44b0 join')));
  assert(names.some((n) => n.includes('CS::CSTaskImp virtual')));
  assert(names.some((n) => n.startsWith('0x140ded8d0 one frame')));
  assert([...main.waits.keys()].some((w) => w.startsWith('spins in 0x1426a44b0')) && [...main.waits.keys()].some((w) => w.startsWith('waits in 0x140e85f20')));
  assert.strictEqual(main.whole.size, 5); // the four, and the main loop above them
  assert.match(r.phaseName(0x4a), /HavokBehavior/);
  assert(Math.abs(main.total[0] - 16) < 1e-6 && Math.abs(main.waiting[0] - 8) < 1e-6);
  fs.writeFileSync(file, all.subarray(0, all.length - 5));
  r = analyze(file);
  assert(r.csp.damaged && r.csp.samples.length === 4 && r.warnings.length === 1);
} finally {
  fs.rmSync(file, { force: true });
}
console.log('ok');
