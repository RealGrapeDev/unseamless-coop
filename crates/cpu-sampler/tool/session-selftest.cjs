#!/usr/bin/env node
'use strict';
// Checks session.cjs with a made-up session: the frames come from render-tune's own writer (its ignored test
// `a_made_up_session_for_the_report_tool`), the samples are made here, at known places of the game's exe (read only).
//   node tool/session-selftest.cjs FOLDER [EXE]
const assert = require('assert');
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');
const { readParts } = require('./session.cjs');
const { identity } = require('./names.cjs');

const dir = process.argv[2];
const exe = process.argv[3] || 'c:/program files (x86)/steam/steamapps/common/ELDEN RING/Game/eldenring.exe';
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
const parts = readParts(path.join(dir, 'parts.bin'));
const blocks = [
  json({ k: 'header', exe: 'eldenring.exe', exe_id: identity(exe), qpc_hz: 1e7, frame_budget_us: 300, phases: [[257, 'frame limiter']] }),
  json({ k: 'module', n: 0, name: 'eldenring.exe', base: '140000000', size: 0x5dfd600, stamp: 0 }),
  json({ k: 'thread', id: 1, slot: 0, main: true, name: '' }),
];
// In every sampled frame 4 ms in "one frame", then the rest in the limiter; 1 ms more of it in the bone export in the first
// part, and 2 ms in the ray-tracing lists wherever ray tracing is on.
const [frameAt, limiterAt, boneAt, listsAt] = [0x140ded900, 0x140e86200, 0x140b4b260, 0x141ab1c00].map((a) => a - 0x140000000);
for (let i = 0; i < parts.count; i++) {
  if (!(parts.get(i, 'flags') & 1)) continue;
  const first = !(parts.get(i, 'flags') & 32);
  const start = parts.get(i, 'start') + 3000;
  const period = parts.get(i, 'period');
  const rt = parts.get(i, 'ray_tracing') > 0;
  const list = [[frameAt, 0x4a, 4], ...(first ? [[boneAt, 0x5c, 1]] : []), ...(rt ? [[listsAt, 0x83, 2]] : []), [limiterAt, 257, period - 4 - first - 2 * rt]];
  const b = Buffer.alloc(20 * list.length);
  list.forEach(([o, phase, ms], k) => {
    b.writeUInt32LE(o, k * 20);
    b.writeUInt32LE(100 + k, k * 20 + 8);
    b.writeUInt16LE(phase, k * 20 + 14);
    b.writeUInt16LE(Math.round(ms * 250), k * 20 + 16);
  });
  blocks.push(block(2, list.length, start, i + 1, b));
  const f = Buffer.alloc(12);
  f.writeUInt32LE(Math.round(period * 1e4), 4);
  f.writeUInt32LE(((i + 1) | (1 << 30)) >>> 0, 8);
  blocks.push(block(4, 1, start, 0, f));
}
fs.writeFileSync(path.join(dir, 'cpu-1.csp'), Buffer.concat(blocks));
const text = execFileSync(process.execPath, [path.join(__dirname, 'session.cjs'), dir], { encoding: 'utf8' });
fs.writeFileSync(path.join(dir, 'report.txt'), text);
const has = (re) => assert.match(text, re);
has(/first part: cap 60 fps, \d+ undisturbed frames .*1920x1080, ray tracing high: 100 %/);
has(/second part, only 1920x1080, ray tracing off: cap 120 fps, \d+ undisturbed frames .*ray tracing off: 67 %; 1920x1080, ray tracing high: 33 %/);
has(/left out: 20 frames at another cap than their part's \(60 fps\)/);
// 9 ms of work, 1 of them waiting for the graphics card; then 11 with 6 and 6 with 1.
has(/^ +8\.00 .*BUSY/m);
has(/^ +5\.00 .*BUSY/m);
has(/budget 4\.17 ms \(240 fps\).* inside in 0 % .*needs 1\.9 times .*the graphics card needs 2\.6 times/);
has(/budget 8\.33 ms \(120 fps\).* inside in 98 % .*has room; the graphics card needs 1\.3 times/);
// What held the frames back, for each setting on its own.
const only = (setting) => text.split('\n== ').find((x) => x.startsWith(`second part, only 1920x1080, ray tracing ${setting}`));
assert.match(only('high'), /held back by: the graphics card in 100 %[^]*LIMITED BY THE GRAPHICS CARD: about 91 fps[^]*works 11\.00 ms on a frame: 91 fps at most/);
assert.match(only('off'), /held back by: the frame limiter in 98 %, the main thread itself in 2 %[^]*works 4\.00 ms on a frame: 250 fps/);
assert(!/LIMITED BY/.test(only('off')));
has(/\+ +6\.00 {2}0x63 Group99/);
has(/own cost, first part: 0\.20 ms/);
has(/own cost, second part: 0\.20 ms/);
// The rankings: the first part, the second at the same setting, the second without ray tracing. The lists cost what they
// cost while ray tracing is on; that they are gone in the third column is the setting's doing.
has(/A = first part, 60 fps cap, 1920x1080, ray tracing high/);
has(/B = second part, 120 fps cap, 1920x1080, ray tracing high/);
has(/C = second part, 120 fps cap, 1920x1080, ray tracing off/);
has(/A against B shows what the higher frame rate does/);
has(/^ +4\.0\d\d +4\.0\d\d +4\.0\d\d .*0x140ded8d0 one frame/m);
has(/^ +1\.0\d\d +0\.000 +0\.000 .*0x140b4b250 location exporter/m);
has(/^ +2\.0\d\d +2\.0\d\d +0\.000 .*0x141ab1bd0/m);
has(/waits in 0x140e85f20 CSFlipper/);
has(/snap-001: ok snap-001; m60_43_36_00, first part/);
for (const f of ['profile-60.txt', 'profile-120-1920x1080-rt-high.txt', 'profile-120-1920x1080-rt-off.txt']) assert(fs.existsSync(path.join(dir, f)), f);

// The same session with a 120 fps mode that was refused: no second part, and no words about one.
const none = path.join(dir, 'refused');
const logs = path.join(none, 'run', 'unseamless-coop', 'logs');
fs.mkdirSync(logs, { recursive: true });
fs.writeFileSync(path.join(logs, 'render_tune-1-1.log'), '[600.0] profile: second part, the 120 fps mode was refused (a test); it is tried again in a minute\n');
const all = fs.readFileSync(path.join(dir, 'parts.bin'));
fs.writeFileSync(path.join(none, 'parts.bin'), all.subarray(0, all.indexOf('\n\n') + 2 + 8000 * +parts.head.record));
fs.copyFileSync(path.join(dir, 'cpu-1.csp'), path.join(none, 'cpu-1.csp'));
const refused = execFileSync(process.execPath, [path.join(__dirname, 'session.cjs'), none], { encoding: 'utf8' });
assert.match(refused, /120 FPS MODE WAS NOT REACHED[^]*was refused \(a test\)/);
assert(!/against B|profile-120/.test(refused) && !fs.readdirSync(none).some((f) => /^profile-120/.test(f)));

// ---- sessions that played themselves: known times at each stop, a little noise for each visit, and a known gain ----------
const stopsOf = (part) => [['forest', 76111, 0], ['lake', 76201, 0], ['castle', 71005, 0], ['town', 71102, 0], ['forest', 76111, 1]].map((x) => [...x, part]);
const record = +parts.head.record;
const template = all.subarray(all.indexOf('\n\n') + 2).subarray(0, record);
// `gain`: ms less in the bone export at every stop; `died`: the third arrival ends early.
function route(name, seed, gain, { died = false, width = 1280 } = {}) {
  const to = path.join(dir, name);
  fs.mkdirSync(to, { recursive: true });
  let random = seed;
  const next = () => (random = (random * 48271) % 2147483647) / 2147483647 - 0.5;
  const records = [];
  const samples = [blocks[0], blocks[1], blocks[2]];
  const lines = ['run,key,name,part,again,grace,entity,result,notes'];
  let [start, run] = [1e6, 0];
  for (const part of [1, 2]) {
    for (const [key, grace, again] of stopsOf(part)) {
      run++;
      const cut = died && run === 3;
      const visit = 1 + 0.02 * next();
      // Bone export and the rest, by stop; the 120 fps part has a little less to do in each frame.
      const bones = ((grace % 7) * 0.2 + 1) * (part === 2 ? 0.6 : 1) * visit - gain;
      const rest = 4 * visit;
      const fps = part === 2 ? 120 : 60;
      for (const [phase, seconds] of [[1, 1], [2, 20], [3, 60]]) {
        const count = Math.round((cut && phase === 3 ? 5 : seconds) * fps) / 2;
        for (let i = 0; i < count; i++) {
          const on = phase > 1 && [0, 3].includes(Math.floor(((i / count) * seconds) / 5) % 4);
          const work = bones + rest + 0.1 * next();
          const period = 1000 / fps;
          const b = Buffer.from(template);
          const put = (n, v) => {
            const c = parts.columns[n];
            if (c.type === 'i64') b.writeBigInt64LE(BigInt(Math.round(v)), c.at);
            else if (c.type === 'f32') b.writeFloatLE(v, c.at);
            else if (c.type === 'u32') b.writeUInt32LE(v, c.at);
            else b.writeUInt16LE(v, c.at);
          };
          for (const c of Object.keys(parts.columns)) if (/^t_|^part_/.test(c)) put(c, 0);
          const id = records.length + 1;
          for (const [n, v] of Object.entries({ frame: id, start, period, work, wait: period - work, flags: (on ? 1 : 0) | (part === 2 ? 32 : 0), cap: part === 2 ? 3 : 1, width, height: 720, ray_tracing: 0, card: i % 60 ? -1 : 180, stop: run * 16 + phase })) put(n, v);
          records.push(b);
          if (on) {
            const list = [[frameAt, 0x4a, rest], [boneAt, 0x5c, bones], [limiterAt, 257, period - rest - bones]];
            const x = Buffer.alloc(20 * list.length);
            list.forEach(([o, p, ms], k) => {
              x.writeUInt32LE(o, k * 20);
              x.writeUInt32LE(100 + k, k * 20 + 8);
              x.writeUInt16LE(p, k * 20 + 14);
              x.writeUInt16LE(Math.round(ms * 250), k * 20 + 16);
            });
            samples.push(block(2, list.length, start + 3000, id, x));
            const f = Buffer.alloc(12);
            f.writeUInt32LE(Math.round(period * 1e4), 4);
            f.writeUInt32LE((id | (1 << 30)) >>> 0, 8);
            samples.push(block(4, 1, start + 3000, 0, f));
          }
          start += Math.round(period * 1e4);
        }
      }
      lines.push(`${run},${key},${key},${part},${again},${grace},${1e9 + grace},${cut ? 'died' : 'ok'},`);
    }
  }
  const head = all.toString('utf8', 0, all.indexOf('\n\n')) + '\nauto=true\n\n';
  fs.writeFileSync(path.join(to, 'parts.bin'), Buffer.concat([Buffer.from(head), ...records]));
  fs.writeFileSync(path.join(to, 'cpu-1.csp'), Buffer.concat(samples));
  fs.writeFileSync(path.join(to, 'stops.csv'), lines.join('\n') + '\n');
  return to;
}
const tool = (...a) => execFileSync(process.execPath, [path.join(__dirname, 'session.cjs'), ...a], { encoding: 'utf8' });
const [one, two, faster, dead, wide] = [route('one', 11, 0), route('two', 77, 0), route('faster', 1234, 0.5), route('dead', 99, 0, { died: true }), route('wide', 5, 0, { width: 1920 })];
const own = tool(one);
assert.match(own, /The stops[^]*1 {3}forest {10}turn[^]*2 {3}forest again {4}run/);
assert.match(own, /came again 4 time\(s\)/);
assert.match(own, /first part: cap 60 fps/);
// The same build twice: no gain anywhere. Half a millisecond less in one function: a gain, and only that function.
const nothing = tool('--compare', one, two);
assert(!/A GAIN|A LOSS/.test(nothing) && /no difference that is larger than the noise/.test(nothing) && /NOTE: one session on a side/.test(nothing), nothing);
assert(!/yes, (less|MORE) +(main|workers)/.test(nothing), nothing);
const gain = tool('--compare', one, faster);
assert.match(gain, /ALL 10 ARRIVALS: -\d+\.\d % .*A GAIN/);
assert.match(gain, /-0\.\d\d\d \+-0\.\d+ +yes, less +main +0x140b4b250/);
assert(!/yes, \w+ +main +0x140ded8d0/.test(gain), gain);
assert.match(tool('--compare', faster, one), /A LOSS/);
assert.match(tool('--compare', `${one},${two}`, faster), /before = one \+ two[^]*A GAIN/);
// A stop that was not finished is left out by name, and another picture is not compared at all.
assert.match(tool('--compare', one, dead), /not to its end: .*castle \(part 1, run, died\)/);
assert.match(tool(dead), /castle[^\n]*DIED/);
const other = tool('--compare', one, wide);
assert(/NOTHING TO COMPARE at the same settings/.test(other) && !/ARRIVALS/.test(other), other);
console.log('ok');
