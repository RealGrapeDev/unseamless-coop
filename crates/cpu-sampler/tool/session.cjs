#!/usr/bin/env node
'use strict';
// Turns the folder of one profiling session (scripts/win/profile-session.ps1) into a report.
//
//   node session.cjs FOLDER [--top 25] [--exe EXE] [--names NAMES.json]     text on the console; the full rankings go into
//                                                                           profile-60*.txt and profile-120*.txt, one for
//                                                                           each part and graphics setting
//   node session.cjs FOLDER --harvest [--functions 20]                      tries every hot function in every snapshot:
//                                                                           can its real calls be replayed offline?
//   node session.cjs --compare BEFORE AFTER                                 two sessions that played themselves (-Auto), stop
//                                                                           by stop and function by function; more than one
//                                                                           folder on a side: BEFORE1,BEFORE2 AFTER1,AFTER2
//   node session.cjs --check                                                can this tool run here? (exit code 0)
//
// Two sources: parts.bin has every frame, with and without the sampler; its times are honest where the sampler was off.
// cpu-N.csp has the samples; they say where inside the steps the time goes. Node only. Nothing of the game is changed.
const fs = require('fs');
const path = require('path');
const { analyze, print, label, repo } = require('./report.cjs');
const { read } = require('./read.cjs');
const stops = require('./stops.cjs');

const FLAG = { SAMPLING: 1, DISTURBED: 2, MENU: 4, LOADING: 8, CUTSCENE: 16, SECOND: 32 };
const CAPS = [30, 60, 85, 120];
const RT = ['off', 'low', 'medium', 'high', 'maximum'];
// The budgets of the goal, in ms: 240 and 120 real frames a second.
const BUDGETS = [1000 / 240, 1000 / 120];
// Main-thread waits for somebody else; they do not overlap each other.
const WAITS = { t_gpu_wait: 'waits for the graphics card', t_begin_wait: 'waits for the render thread', t_sync73: 'waits for the recording of the frame before' };

// What held one frame back, with the limits of render-tune's own log (cause.rs). `behind` 2: the card was still busy with the
// frame before, the most the game allows.
const HOLDS = { limiter: 'the frame limiter', card: 'the graphics card', recording: 'recording the picture', main: 'the main thread itself' };
function holder({ wait, gpu, behind, sync73, begin }) {
  if (wait > 1) return 'limiter';
  if (gpu > 1 || behind >= 2) return 'card';
  return sync73 > 0.5 || begin > 0.5 ? 'recording' : 'main';
}

// ---- parts.bin ------------------------------------------------------------------------------------------------------

function readParts(file) {
  const b = fs.readFileSync(file);
  const end = b.indexOf('\n\n');
  const text = b.toString('utf8', 0, end).split('\n');
  if (end < 0 || text[0] !== 'render-tune parts 1') throw new Error(`${file} is not a file of a profiling session`);
  const head = Object.fromEntries(text.slice(1).map((l) => [l.slice(0, l.indexOf('=')), l.slice(l.indexOf('=') + 1)]));
  const size = { u32: 4, f32: 4, i64: 8, u16: 2 };
  let at = 0;
  const columns = {};
  for (const c of head.columns.split(',')) {
    const [, name, type, n] = /^(\w+):(\w+?)(?:\[(\d+)\])?$/.exec(c);
    columns[name] = { at, type, n: +(n || 1) };
    at += size[type] * +(n || 1);
  }
  if (at !== +head.record) throw new Error('the columns of parts.bin do not add up');
  const from = end + 2;
  const count = Math.floor((b.length - from) / at);
  const get = (i, name, k = 0) => {
    const c = columns[name];
    const p = from + i * at + c.at + k * size[c.type];
    if (c.type === 'f32') return b.readFloatLE(p);
    if (c.type === 'u32') return b.readUInt32LE(p);
    if (c.type === 'u16') return b.readUInt16LE(p);
    return Number(b.readBigInt64LE(p));
  };
  return { head, columns, count, get, groups: head.groups.split(','), perMs: +head.ticks_per_ms };
}

const middle = (v, p = 0.5) => {
  if (!v.length) return NaN;
  const s = Float64Array.from(v).sort();
  return s[Math.min(s.length - 1, Math.floor(s.length * p))];
};
const mean = (v) => v.reduce((a, x) => a + x, 0) / Math.max(1, v.length);
const ms = (x, w = 8) => (Number.isFinite(x) ? x.toFixed(2) : '-').padStart(w);
const percent = (x) => `${(100 * x).toFixed(0)} %`;

function areaName(id) {
  const b = [id >>> 24, (id >>> 16) & 255, (id >>> 8) & 255, id & 255].map((x) => String(x).padStart(2, '0'));
  return `m${b.join('_')}`;
}

// ---- the session ----------------------------------------------------------------------------------------------------

function load(dir) {
  const parts = readParts(path.join(dir, 'parts.bin'));
  const { get, count, perMs } = parts;
  const starts = new Float64Array(count);
  const frames = [];
  // A session that played itself counts only what lies in its stops: the way there differs with the loads.
  const auto = parts.head.auto === 'true';
  for (let i = 0; i < count; i++) {
    const stop = parts.columns.stop ? get(i, 'stop') : 0;
    starts[i] = get(i, 'start');
    const flags = get(i, 'flags');
    const cap = CAPS[get(i, 'cap')] || 0;
    const waits = Object.keys(WAITS).reduce((a, w) => a + get(i, w), 0);
    frames.push({
      i, flags, cap, start: starts[i], period: get(i, 'period'), work: get(i, 'work'),
      // What the main thread really does in a frame: neither the limiter nor the waits for others.
      busy: Math.max(0, get(i, 'work') - waits),
      raised: (flags & FLAG.SECOND) !== 0, sampling: (flags & FLAG.SAMPLING) !== 0,
      clean: (flags & (FLAG.DISTURBED | FLAG.MENU | FLAG.LOADING | FLAG.CUTSCENE)) === 0 && (!auto || [2, 3].includes(stop & 15)),
      held: holder({ wait: get(i, 'wait'), gpu: get(i, 't_gpu_wait'), behind: get(i, 'gpu_behind'), sync73: get(i, 't_sync73'), begin: get(i, 't_begin_wait') }),
      card: get(i, 'card'),
      // Of a session that played itself: arrival and phase (auto.rs, `mark`).
      stop, weather: get(i, 'weather'),
      setting: `${get(i, 'width')}x${get(i, 'height')}, ray tracing ${RT[get(i, 'ray_tracing')] || '?'}`,
    });
  }
  // Which part a frame belongs to is the cap that was really in force, not the plan: 1 the game's own cap, 2 the 120 fps
  // mode, 0 neither (the settings screen had just put the old mode back, or somebody chose another one).
  const own = middle(frames.filter((f) => !f.raised && f.clean).map((f) => f.cap));
  for (const f of frames) f.part = f.raised ? (f.cap === 120 ? 2 : 0) : f.cap === own ? 1 : 0;
  // The first moments after the sampler was switched belong to neither side.
  let switched = -Infinity;
  for (let i = 1; i < count; i++) {
    if (frames[i].sampling !== frames[i - 1].sampling) switched = starts[i];
    frames[i].settled = starts[i] - switched > 500 * perMs;
  }
  // Which of our frames a moment lies in.
  const find = (at) => {
    let [lo, hi] = [0, count];
    while (lo < hi) {
      const m = (lo + hi) >> 1;
      if (starts[m] <= at) lo = m + 1;
      else hi = m;
    }
    // Behind the last frame, or in one that was not kept: in none.
    const f = frames[lo - 1];
    return f && at < f.start + f.period * perMs ? f : undefined;
  };
  // The halves of the session, and in each every setting the owner played with, the longest first. `long`: those with
  // enough frames for numbers of their own (the longest always).
  const halves = [];
  for (const part of [1, 2]) {
    const all = frames.filter((f) => f.part === part && f.clean);
    const count = new Map();
    for (const f of all) count.set(f.setting, (count.get(f.setting) || 0) + 1);
    const settings = [...count].sort((a, b) => b[1] - a[1]);
    halves.push({
      part, name: part === 2 ? 'second part' : 'first part', cap: middle(all.map((f) => f.cap)), all, off: all.filter((f) => !f.sampling && f.settled),
      settings, long: settings.filter(([, n], i) => i === 0 || n >= Math.max(1000, all.length / 10)).map(([k]) => k),
    });
  }
  const csps = fs.readdirSync(dir).filter((f) => /^cpu-\d+\.csp$/.test(f)).sort().map((f) => ({ name: f, csp: read(path.join(dir, f)) }));
  const snapshots = path.join(dir, 'snapshots');
  const snaps = (fs.existsSync(snapshots) ? fs.readdirSync(snapshots) : []).filter((f) => /^snap-\d+$/.test(f)).sort().map((f) => {
    const text = fs.existsSync(path.join(snapshots, f, 'snapshot.txt')) ? fs.readFileSync(path.join(snapshots, f, 'snapshot.txt'), 'utf8').slice(0, 2000) : '';
    const tag = /\btag=(\d+)/.exec(text)?.[1];
    const beside = (n) => (tag && fs.existsSync(path.join(snapshots, `${n}-tag-${tag}.txt`)) ? fs.readFileSync(path.join(snapshots, `${n}-tag-${tag}.txt`), 'utf8') : '');
    return { folder: path.join(snapshots, f), name: f, tag, state: Object.fromEntries(beside('state').split('\n').filter((l) => l.includes('=')).map((l) => [l.slice(0, l.indexOf('=')), l.slice(l.indexOf('=') + 1)])), verified: beside('verify').split('\n')[0] };
  });
  return { dir, parts, frames, find, halves, csps, snaps };
}

const mix = (h) => h.settings.map(([k, n]) => `${k}: ${percent(n / h.all.length)}`).join('; ');

// Ms the card works on one frame, and how many answers that comes from. It is asked about once a second: an answer counts
// when every frame since the one before it belongs to the same part and setting.
function cardWork(s, h, setting) {
  let [busy, n, answers, frames, whole] = [0, 0, 0, 0, false];
  for (const f of s.frames) {
    whole &&= f.part === h.part && f.clean && f.setting === setting;
    frames++;
    if (f.card < 0) continue;
    if (whole) [busy, n, answers] = [busy + f.card, n + frames, answers + 1];
    [frames, whole] = [0, true];
  }
  return answers >= 5 ? { ms: busy / n, answers } : null;
}

function budget(s, h, line, setting) {
  const { get, columns, groups } = s.parts;
  const f = h.off.filter((x) => x.setting === setting);
  line(`\n== ${h.name}${h.settings.length > 1 ? `, only ${setting}` : ''}: cap ${h.cap || '?'} fps, ${f.length} undisturbed frames without the sampler, of ${h.all.length} (${mix(h)})`);
  if (f.length < 100) return line('   too few frames for numbers');
  const row = (name, v) => line(`${ms(middle(v))}${ms(mean(v))}${ms(middle(v, 0.95))}${ms(middle(v, 0.99))}   ${name}`);
  line('  median    mean     95%     99%   ms on the main thread');
  row(`frame (${(1000 / middle(f.map((x) => x.period))).toFixed(0)} fps)`, f.map((x) => x.period));
  row("without the limiter's wait", f.map((x) => x.work));
  row('BUSY: without the three waits below as well', f.map((x) => x.busy));
  for (const [k, name] of Object.entries(WAITS)) row(`  ${name}`, f.map((x) => get(x.i, k)));
  // First what decided the frame rate: the main thread's verdict below means little while something else did.
  const fps = 1000 / middle(f.map((x) => x.period));
  const held = Object.keys(HOLDS).map((k) => [k, f.filter((x) => x.held === k).length / f.length]).sort((a, b) => b[1] - a[1]);
  const card = cardWork(s, h, setting);
  line(`   held back by: ${held.filter(([, n]) => n >= 0.005).map(([k, n]) => `${HOLDS[k]} in ${percent(n)}`).join(', ')} of the frames`);
  if (held[0][0] === 'card') line(`   THIS PART WAS LIMITED BY THE GRAPHICS CARD: about ${fps.toFixed(0)} fps is its limit here, whatever the main thread does`);
  line(card ? `   the graphics card works ${card.ms.toFixed(2)} ms on a frame: ${(1000 / card.ms).toFixed(0)} fps at most with these settings (${card.answers} answers of Windows; while the limiter waits it may run at a lower clock and could do more)` : "   the graphics card's own time is not known here (too few undisturbed seconds)");
  const verdict = (x, b) => (x > b ? `needs ${(x / b).toFixed(1)} times as much, ${(x - b).toFixed(2)} ms have to go` : 'has room');
  for (const b of BUDGETS) {
    const inside = f.filter((x) => x.busy <= b).length / f.length;
    line(`   budget ${b.toFixed(2)} ms (${(1000 / b).toFixed(0)} fps): the main thread alone stays inside in ${percent(inside)} of the frames and at the median ${verdict(middle(f.map((x) => x.busy)), b)}; the graphics card ${card ? verdict(card.ms, b) : 'is not known'}`);
  }
  line('  The frame in pieces (waits included where they happen):');
  for (const c of Object.keys(columns).filter((c) => c.startsWith('part_')).concat('mods')) row(`  ${c === 'mods' ? "before the first step (other mods' tasks)" : c.slice(5)}`, f.map((x) => get(x.i, c)));
  line('  Timed inside them:');
  for (const [c, name] of [['t_scene', 'scene: set-up, culling, the main share of the recording'], ['t_rt_lists', 'ray-tracing lists'], ['t_present', 'present'], ['t_textures', 'textures made with their data'], ['t_deferred', 'render thread: recording that overlaps the next simulation (not on the main thread)']]) row(`  ${name}`, f.map((x) => get(x.i, c)));
  line('  The heaviest steps (each to the end of its slowest lane):');
  const steps = groups.map((name, g) => ({ name, g, v: f.map((x) => get(x.i, 'steps', g) / 1000) })).map((x) => ({ ...x, mean: mean(x.v) }));
  steps.sort((a, b) => b.mean - a.mean);
  for (const x of steps.slice(0, 20).filter((x) => x.mean >= 0.005)) row(`  0x${x.g.toString(16)} ${x.name}`, x.v);

  // Slow frames: over 1.3 times the usual and 2 ms more, by the work and not by the limiter.
  const usual = middle(f.map((x) => x.work));
  const slow = f.filter((x) => x.work > Math.max(usual * 1.3, usual + 2));
  const normal = f.filter((x) => x.work <= Math.max(usual * 1.3, usual + 2));
  line(`  Slow frames: ${slow.length} (${percent(slow.length / f.length)}), ${ms(mean(slow.map((x) => x.work)), 0)} ms against ${ms(mean(normal.map((x) => x.work)), 0)} usually. What is longer in them, in ms:`);
  if (slow.length < 5) return;
  const more = steps.map((x) => ({ x, d: mean(slow.map((y) => get(y.i, 'steps', x.g) / 1000)) - mean(normal.map((y) => get(y.i, 'steps', x.g) / 1000)) })).sort((a, b) => b.d - a.d);
  for (const { x, d } of more.slice(0, 8).filter((m) => m.d >= 0.01)) line(`   +${d.toFixed(2).padStart(6)}  0x${x.g.toString(16)} ${x.name}`);
}

// What the sampler costs: neighbouring blocks with and without it, the middle of their differences.
function samplerCost(s, h, line) {
  const blocks = [];
  let last;
  for (const f of h.all) {
    if (!f.settled) continue;
    if (!last || last.on !== f.sampling || f.i - last.to > 60 || last.setting !== f.setting) blocks.push((last = { on: f.sampling, setting: f.setting, from: f.i, to: f.i, work: [], busy: [] }));
    last.to = f.i;
    last.work.push(f.work);
    last.busy.push(f.busy);
  }
  const good = blocks.filter((b) => b.work.length >= 200);
  const pairs = [];
  for (let i = 1; i < good.length; i++) if (good[i].on !== good[i - 1].on && good[i].setting === good[i - 1].setting) pairs.push(good[i].on ? [good[i], good[i - 1]] : [good[i - 1], good[i]]);
  if (pairs.length < 3) return line(`   the sampler's own cost, ${h.name}: too few blocks to tell`);
  const d = (k) => pairs.map(([on, off]) => middle(on[k]) - middle(off[k]));
  const v = d('work');
  const m = middle(v);
  const spread = (middle(v.map((x) => Math.abs(x - m))) * 1.4826 * 1.2533) / Math.sqrt(v.length);
  line(`   the sampler's own cost, ${h.name}: ${m.toFixed(2)} ms a frame (+-${spread.toFixed(2)}, ${pairs.length} pairs of blocks). The budget table above is free of it; the rankings below are not.`);
}

// One analysis per part and graphics setting: a function that got cheaper because ray tracing was turned off must not look
// as if 120 fps had done it. The first part's main setting comes first, then the second part at that same setting.
function rankings(s, options, line) {
  const wanted = s.halves.flatMap((h) => h.long.map((setting) => ({ h, setting })));
  const first = wanted[0]?.setting;
  wanted.sort((a, b) => (b.setting === first) - (a.setting === first));
  const out = [];
  for (const { h, setting } of wanted) {
    const title = `${h.name}, ${h.cap} fps cap, ${setting}`;
    // The sampler file with the most frames speaks for it.
    let best;
    for (const { name, csp } of s.csps) {
      const pick = (f) => {
        const mine = s.find(f.at);
        return !!mine && mine.part === h.part && mine.clean && mine.setting === setting;
      };
      const r = analyze(path.join(s.dir, name), { ...options, csp, pick });
      const n = r.classes.normal.frames + r.classes.slow.frames;
      if (n && (!best || n > best.n)) best = { n, r, name };
    }
    if (!best) {
      line(`\n== ${title}: no samples`);
      continue;
    }
    const file = `profile-${h.cap}${h.long.length > 1 ? `-${setting.replace(', ray tracing ', '-rt-')}` : ''}.txt`;
    const text = [`${title}`, ''];
    const log = console.log;
    console.log = (x = '') => text.push(x);
    try {
      print(best.r, 60);
    } finally {
      console.log = log;
    }
    fs.writeFileSync(path.join(s.dir, file), text.join('\n') + '\n');
    out.push({ h, setting, title, file, letter: String.fromCharCode(65 + out.length), ...best });
  }
  return out;
}

// What the columns of the tables stand for, above the first of them.
function columns(s, ranks, line) {
  line('\n== The columns below: each is one part of the session at one graphics setting');
  for (const x of ranks) line(`   ${x.letter} = ${x.title} (${x.n} frames with the sampler)`);
  for (const h of s.halves) {
    const rest = h.settings.filter(([k]) => !h.long.includes(k));
    if (rest.length) line(`   left out of the ${h.name}, too few frames: ${rest.map(([k, n]) => `${k} (${n})`).join('; ')}`);
  }
  const [a, b] = [1, 2].map((part) => ranks.filter((x) => x.h.part === part));
  const same = a.flatMap((x) => b.filter((y) => y.setting === x.setting).map((y) => `${x.letter} against ${y.letter}`));
  if (same.length) line(`   ${same.join(' and ')} shows what the higher frame rate does; every other pair differs in the picture as well`);
  else if (a.length && b.length) line('   NOTE: no graphics setting was played long enough in both parts. A difference between the parts can come from the setting as much as from the frame rate');
}

// Milliseconds a frame over all frames of a part, for a [normal, slow, samples] row.
const perFrame = (r, v) => (v ? (v[0] + v[1]) / Math.max(1, r.classes.normal.frames + r.classes.slow.frames) : 0);
const key = (f) => `${f.module}:${f.root}:${f.name}`;

function compare(s, ranks, top, line) {
  if (!ranks.length) return;
  for (const [side, title] of [['main', 'Main thread'], ['workers', 'Workers (all sampled ones together)']]) {
    line(`\n== ${title}: functions by their own time, ms a frame`);
    line(`${ranks.map((r) => r.letter.padStart(8)).join('')}   slow frames cost more here (ms)   function`);
    const rows = new Map();
    ranks.forEach(({ r }, i) => {
      const [n, w] = [Math.max(1, r.classes.normal.frames), Math.max(1, r.classes.slow.frames)];
      for (const [f, v] of r.sides[side].self) {
        if (f.wait) continue;
        const k = key(f);
        if (!rows.has(k)) rows.set(k, { f, ms: ranks.map(() => 0), slow: 0, by: r.sides[side].callers.get(f) });
        const row = rows.get(k);
        row.ms[i] = perFrame(r, v);
        if (r.classes.slow.frames > 20) row.slow = Math.max(row.slow, v[1] / w - v[0] / n);
      }
    });
    const sorted = [...rows.values()].sort((a, b) => Math.max(...b.ms) - Math.max(...a.ms)).slice(0, top);
    for (const x of sorted) {
      const by = [...(x.by || [])].sort((a, b) => b[1] - a[1])[0];
      line(`${x.ms.map((v) => v.toFixed(3).padStart(8)).join('')}   ${(x.slow > 0.02 ? '+' + x.slow.toFixed(2) : '').padStart(8)}   ${label(x.f)}${by ? `  <- ${label(by[0])}` : ''}`);
    }
  }
  for (const { letter, title, r } of ranks) {
    const name = `${letter}, ${title}`;
    line(`\n== ${name}: where the main thread's samples lie, by phase, with the first functions of each (ms a frame)`);
    const phases = [...r.sides.main.phases].sort((a, b) => b[1].total[0] + b[1].total[1] - a[1].total[0] - a[1].total[1]).slice(0, 15);
    for (const [p, v] of phases) {
      line(`${perFrame(r, v.total).toFixed(3).padStart(8)}   ${r.phaseName(p)}  (waiting ${perFrame(r, v.waiting).toFixed(3)})`);
      for (const [f, x] of [...v.self].sort((a, b) => b[1][0] + b[1][1] - a[1][0] - a[1][1]).slice(0, 4)) line(`${perFrame(r, x).toFixed(3).padStart(14)}   ${label(f)}`);
    }
    line(`\n== ${name}: waits of the main thread (ms a frame)`);
    for (const [w, v] of [...r.sides.main.waits].sort((a, b) => b[1][0] + b[1][1] - a[1][0] - a[1][1]).slice(0, 12)) line(`${perFrame(r, v).toFixed(3).padStart(8)}   ${w}`);
    line(`\n== ${name}: by module, main thread / workers (ms a frame)`);
    const modules = new Set([...r.sides.main.modules.keys(), ...r.sides.workers.modules.keys()]);
    for (const [m, a, b] of [...modules].map((m) => [m, perFrame(r, r.sides.main.modules.get(m)), perFrame(r, r.sides.workers.modules.get(m))]).sort((x, y) => y[1] + y[2] - x[1] - x[2]).slice(0, 12)) line(`${a.toFixed(3).padStart(8)}${b.toFixed(3).padStart(8)}   ${m}${/^unseamless/.test(m) ? '  (ours: the timing, the light and ray-tracing fixes; with -WithCoop also the co-op mod)' : ''}`);
  }
}

// The functions worth replacing: hot by themselves in the game's own code, with the phases they ran in.
function candidates(ranks, most) {
  const rows = new Map();
  for (const { r, letter } of ranks) {
    for (const side of ['main', 'workers']) {
      for (const [f, v] of r.sides[side].self) {
        if (f.module !== 0 || f.wait || !f.where) continue;
        const row = rows.get(f.root) || { f, ms: 0, in: '', phases: new Map() };
        rows.set(f.root, row);
        if (perFrame(r, v) > row.ms) [row.ms, row.in] = [perFrame(r, v), letter];
        for (const [p, q] of r.sides[side].phases) {
          const x = q.self.get(f);
          if (x) row.phases.set(p, (row.phases.get(p) || 0) + x[0] + x[1]);
        }
      }
    }
  }
  return [...rows.values()].sort((a, b) => b.ms - a.ms).slice(0, most);
}

function snapshotLines(s, line) {
  line('\n== Snapshots');
  if (!s.snaps.length) line('   none');
  for (const x of s.snaps) line(`   ${x.name}: ${x.verified || 'not checked'}; ${x.state.area || '?'}, ${x.state.second_part === 'true' ? 'second' : 'first'} part, ${x.state.updated_every_frame ?? '?'} characters updated every frame, ${x.state.resolution || '?'}, ${x.state.clock || '?'}`);
}

function harvest(s, ranks, most, line) {
  const { execFileSync } = require('child_process');
  const replay = [path.join(s.dir, 'tools', 'replay.exe'), path.join(__dirname, '../../../target/x86_64-pc-windows-msvc/release/replay.exe')].find((f) => fs.existsSync(f));
  if (!replay) throw new Error('no replay.exe: cargo build --release');
  const run = (args) => {
    try {
      return execFileSync(replay, args, { encoding: 'utf8', windowsHide: true, timeout: 300000, stdio: ['ignore', 'pipe', 'pipe'] });
    } catch (e) {
      return `${e.stdout || ''}\nSTOPPED: ${String(e.stderr || e.message).trim().split('\n')[0]}`;
    }
  };
  const out = path.join(s.dir, 'harvest');
  fs.mkdirSync(out, { recursive: true });
  line('\n== Harvest: can the real calls of a hot function be replayed from a snapshot?');
  line('  ms a frame (highest column)   calls found (snapshot: number)   function');
  const lists = s.snaps.map((x) => {
    const calls = path.join(out, `${x.name}-tasks.calls`);
    const text = run(['tasks', x.folder, '--out', calls]);
    // "  12  57/0 HavokBehavior class object ..."
    const tasks = [...text.matchAll(/^\s*(\d+)\s+(?:\d+\/\d+|-)\s+(\w+)/gm)].map((m) => ({ index: +m[1], group: m[2] }));
    if (!tasks.length) line(`   ${x.name}: no tasks (${text.trim().split('\n').pop()})`);
    return { x, calls, tasks };
  });
  for (const c of candidates(ranks, most)) {
    const found = [];
    const phases = [...c.phases].sort((a, b) => b[1] - a[1]).slice(0, 3).map(([p]) => s.parts.groups[p]).filter(Boolean);
    let why = '';
    for (const { x, calls, tasks } of lists) {
      let n = 0;
      for (const t of tasks.filter((t) => phases.includes(t.group)).slice(0, 12)) {
        const file = path.join(out, `${x.name}-${c.f.where}-${t.index}.calls`);
        const text = run(['harvest', x.folder, '--calls', calls, '--index', String(t.index), '--at', c.f.where, '--out', file, '--max', '20', '--no-wake', '--timeout', '10']);
        const got = +(/^(\d+) calls written/m.exec(text)?.[1] || 0);
        if (!got && fs.existsSync(file)) fs.unlinkSync(file);
        why = got ? why : /then: (.+)|STOPPED: (.+)/.exec(text)?.slice(1).find(Boolean) || why;
        n += got;
        if (n >= 20) break;
      }
      found.push(`${x.name}: ${n}`);
    }
    const any = found.some((f) => !f.endsWith(': 0'));
    line(`${c.ms.toFixed(3).padStart(10)} ${c.in}   ${any ? 'YES' : 'no '}  ${found.join(', ')}   ${label(c.f)}  in ${phases.join(', ') || 'no step of the task list'}${any || !why ? '' : `  (${why})`}`);
  }
  line(`  The calls found are in ${out}. Test a replacement: replay compare SNAP --calls FILE --all --with my.dll:function`);
}

// There are no frames at 120 fps: why, from render-tune's log of that run.
function noSecondPart(s, line) {
  if (s.parts.head.second_part === 'false') return line('\n== second part: not asked for');
  line('\n== second part: THE 120 FPS MODE WAS NOT REACHED, everything here is from the game\'s own cap');
  const logs = path.join(s.dir, 'run', 'unseamless-coop', 'logs');
  const said = [];
  for (const f of fs.existsSync(logs) ? fs.readdirSync(logs) : []) {
    if (/^render_tune-.*\.log$/.test(f)) said.push(...fs.readFileSync(path.join(logs, f), 'utf8').split(/\r?\n/).filter((l) => /profile: second part/.test(l)));
  }
  if (!said.length) return line('   it was never tried: the game was closed before its time came');
  for (const l of said.slice(0, 6)) line(`   ${l.trim()}`);
}

function report(dir, options) {
  const line = (x = '') => console.log(x);
  const s = load(dir);
  line(`PROFILING SESSION ${path.basename(dir)}  (private)`);
  line(`${s.frames.length} frames; build ${s.parts.head.dll}; co-op features ${s.parts.head.with_coop === 'true' ? 'on' : 'off'}`);
  const areas = new Map();
  for (const f of s.frames) if (f.clean) areas.set(s.parts.get(f.i, 'area'), (areas.get(s.parts.get(f.i, 'area')) || 0) + f.period / 60000);
  line(`played: ${[...areas].sort((a, b) => b[1] - a[1]).slice(0, 12).map(([a, m]) => `${areaName(a)} ${m.toFixed(1)} min`).join(', ')}`);
  const lost = (flag) => (s.frames.reduce((a, f) => a + (f.flags & flag ? f.period : 0), 0) / 60000).toFixed(1);
  line(`left out: snapshots ${lost(FLAG.DISTURBED)} min, menus ${lost(FLAG.MENU)}, loads ${lost(FLAG.LOADING)}, cutscenes ${lost(FLAG.CUTSCENE)}`);
  const other = s.frames.filter((f) => f.clean && f.part === 0);
  if (other.length) line(`left out: ${other.length} frames at another cap than their part's (${[...new Set(other.map((f) => f.cap || '?'))].join(', ')} fps)`);
  for (const h of s.halves) {
    if (h.part === 2 && !h.all.length) {
      noSecondPart(s, line);
      continue;
    }
    // The owner may change the picture on the way: a table over two settings would be true for neither.
    for (const setting of h.long) budget(s, h, line, setting);
  }
  if (s.parts.head.auto === 'true') stops.report(s, line);
  line('\n== How far the numbers can be trusted');
  for (const h of s.halves) if (h.all.length) samplerCost(s, h, line);
  for (const { name, csp } of s.csps) line(`   ${name}: ${csp.end ? `ended: ${csp.end.why}` : 'no closing block (the game ended first)'}`);
  const ranks = rankings(s, options, line);
  for (const { title, r } of ranks) for (const w of r.warnings) line(`   ${title}: ${w}`);
  if (ranks.length) columns(s, ranks, line);
  compare(s, ranks, options.top, line);
  snapshotLines(s, line);
  if (options.harvest) harvest(s, ranks, options.functions, line);
  else {
    line('\n== To try offline (own time, ms a frame, the highest column). `node session.cjs FOLDER --harvest` finds out which of them the snapshots can replay:');
    for (const c of candidates(ranks, options.functions)) line(`${c.ms.toFixed(3).padStart(10)} ${c.in}   ${label(c.f)}  in ${[...c.phases].sort((a, b) => b[1] - a[1]).slice(0, 3).map(([p]) => s.parts.groups[p] || `0x${p.toString(16)}`).join(', ')}`);
  }
  line(`\nFull rankings: ${ranks.map((x) => x.file).join(', ') || 'none'}.`);
  line('A difference under about three times ms / sqrt(samples) means nothing.');
}

module.exports = { readParts, load, budget };

if (require.main === module) {
  const args = process.argv.slice(2);
  const o = { top: 25, functions: 20, dlls: [] };
  let dir;
  const dirs = [];
  while (args.length) {
    const a = args.shift();
    if (a === '--check') {
      console.log(`report tool: node ${process.version}, notes ${fs.existsSync(path.join(repo(), 're-output', 'address-map.json')) ? 'found' : 'NOT found (fewer names)'}`);
      process.exit(0);
    } else if (a === '--harvest') o.harvest = true;
    else if (a === '--compare') o.compare = true;
    else if (a === '--top') o.top = +args.shift();
    else if (a === '--functions') o.functions = +args.shift();
    else if (a === '--exe') o.exe = args.shift();
    else if (a === '--names') o.names = args.shift();
    else if (a === '--dll') o.dlls.push(args.shift());
    else dirs.push((dir = a));
  }
  if (o.compare) {
    const sides = dirs.map((d) => d.split(',').filter(Boolean));
    if (sides.length !== 2 || !sides.flat().every((d) => fs.existsSync(path.join(d, 'parts.bin')))) {
      console.error('usage: node session.cjs --compare BEFORE AFTER [--top N] (two session folders, or several on a side with commas)');
      process.exit(2);
    }
    stops.compare(...sides, { load, analyze, label, top: o.top }, (x = '') => console.log(x));
    process.exit(0);
  }
  if (!dir || !fs.existsSync(path.join(dir, 'parts.bin'))) {
    console.error('usage: node session.cjs FOLDER [--harvest] | --compare BEFORE AFTER [--top N] [--functions N] (FOLDER: re-output/profile-sessions/<time>)');
    process.exit(2);
  }
  report(dir, o);
}
