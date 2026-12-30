#!/usr/bin/env node
'use strict';
// What a hold really costs the held thread: matches the clock jumps that `dummy_game overhead` saw with the sampler's
// times.   node tool/overhead.cjs OUT.csp
const fs = require('fs');
const { read } = require('./read.cjs');

const file = process.argv[2];
const csp = read(file);
// [end of the jump in 100 ns ticks, length in us]
const gaps = JSON.parse(fs.readFileSync(file + '.gaps.json', 'utf8')).map(([at, us]) => ({ start: at * (1e7 / csp.header.qpc_hz) - us * 10, us }));
const holds = csp.samples.filter((s) => s.flags === 0 && s.module !== 254).map((s) => s.at * (1e7 / csp.header.qpc_hz)).sort((a, b) => a - b);
const WINDOW = 1500; // 150 us after the tick
const sums = [];
let inside = 0;
let g = 0;
for (const at of holds) {
  while (g < gaps.length && gaps[g].start < at - 20) g++;
  let sum = 0;
  for (; g < gaps.length && gaps[g].start < at + WINDOW; g++) sum += gaps[g].us;
  sums.push(sum);
  inside += sum;
}
const seconds = csp.stats.length;
const total = gaps.reduce((a, x) => a + x.us, 0);
const background = ((total - inside) / (seconds * 1e7 - holds.length * WINDOW)) * WINDOW;
sums.sort((a, b) => a - b);
const q = (p) => sums[Math.floor(p * (sums.length - 1))].toFixed(1);
const mean = inside / holds.length - background;
const st = (k) => csp.stats.reduce((a, s) => a + s[k], 0);
console.log(`${holds.length} holds in ${seconds} s (${(holds.length / seconds).toFixed(0)} a second)`);
console.log(`stolen from the thread per hold: mean ${mean.toFixed(1)} us (background of ${background.toFixed(1)} us taken off), median ${q(0.5)}, 90 % ${q(0.9)}, 99 % ${q(0.99)}, worst ${q(1)}`);
console.log(`per frame: ${((mean * holds.length) / st('frames')).toFixed(0)} us; the sampler itself counts ${(st('held_us') / st('holds')).toFixed(1)} us per hold and ${(st('held_us') / st('covered')).toFixed(0)} us per frame`);
console.log(`the sampler's own processor time: ${(st('cpu') / seconds / 10).toFixed(2)} % of a core, highest second ${(Math.max(...csp.stats.map((s) => s.cpu)) / 10).toFixed(2)} %`);
