#!/usr/bin/env node
'use strict';
// Compares a sampler file of the dummy game with the times that game measured itself:
//   node tool/verify.cjs OUT.csp DUMMY_GAME.exe
const fs = require('fs');
const { analyze } = require('./report.cjs');

const [file, exe] = process.argv.slice(2);
const truthFile = file + '.truth.json';
const truth = JSON.parse(fs.readFileSync(truthFile, 'utf8'));
const r = analyze(file, { exe, names: truthFile });
for (const w of r.warnings) console.log('NOTE: ' + w);
const frames = [r.classes.normal.frames, r.classes.slow.frames];
const real = [truth.frames - truth.slow_frames, truth.slow_frames];
console.log(`frames: measured ${frames}, really ${real}`);
console.log(`${'function'.padEnd(18)}          normal ms/frame                     slow ms/frame`);
console.log(`${''.padEnd(18)}     real  sampled  off by    +-      real  sampled  off by    +-  samples`);
const jobs = /^job_/;
let bad = 0;
for (const f of truth.functions.filter((f) => f.normal_ms !== undefined)) {
  const side = jobs.test(f.name) ? r.sides.workers : r.sides.main;
  const v = [...side.self].find(([k]) => k.name === f.name)?.[1] || [0, 0, 0, 0, 0];
  let s = f.name.padEnd(18);
  [f.normal_ms, f.slow_ms].forEach((t, i) => {
    const want = t / Math.max(1, real[i]);
    const got = v[i] / Math.max(1, frames[i]);
    // The expected scatter: samples count between once and several times.
    const sigma = Math.sqrt(v[3 + i]) / Math.max(1, frames[i]);
    // Holds lengthen what they hit by about 1 %, which both sides see.
    if (Math.abs(got - want) > 3 * sigma + 0.03 * want + 0.01) bad++;
    s += `${want.toFixed(3).padStart(9)}${got.toFixed(3).padStart(9)}${want > 0.001 ? ((100 * (got - want)) / want).toFixed(1).padStart(7) + '%' : '       -'}${sigma.toFixed(3).padStart(6)} `;
  });
  console.log(s + String(v[2]).padStart(8));
}
const deep = [...r.sides.main.whole].find(([k]) => k.name === 'draw_tree')?.[1];
const leaf = [...r.sides.main.self].find(([k]) => k.name === 'record_list')?.[1];
const step = [...r.sides.main.whole].find(([k]) => k.name === 'physics_step')?.[1];
const parts = ['integrate', 'collide'].map((n) => [...r.sides.main.self].find(([k]) => k.name === n)?.[1][0] || 0);
if (deep && leaf && step) console.log(`chains: record_list under draw_tree ${((100 * leaf[0]) / deep[0]).toFixed(1)} %, integrate + collide under physics_step ${((100 * (parts[0] + parts[1])) / step[0]).toFixed(1)} %`);
console.log(`not looked at: ${((100 * r.sides.main.blind[0]) / r.sides.main.total[0]).toFixed(1)} % of the main thread in normal frames`);
console.log(bad ? `${bad} values outside 3 sigma + 3 %` : 'all values within 3 sigma + 3 %');
process.exitCode = bad ? 1 : 0;
