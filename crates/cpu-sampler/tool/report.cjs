#!/usr/bin/env node
'use strict';
// Turns a sampler file into a ranking of functions.
//
//   node tool/report.cjs FILE.csp [--exe EXE] [--top 25] [--names NAMES.json] [--dll DLL]... [--json OUT.json]
//
// --names: { "functions": [{ "name", "offset" }] } for the exe (the dummy game writes one). --dll: another DLL whose
// functions should be told apart (its table only; without it a DLL's time is one line). No game file is changed.
const fs = require('fs');
const path = require('path');
const { read, FLAG, WAIT_ONLY, NO_MODULE } = require('./read.cjs');
const { Image, identity, plain, syscalls, notes, taskGroups, hex } = require('./names.cjs');

const GAME = 'c:/program files (x86)/steam/steamapps/common/ELDEN RING/Game/eldenring.exe';
const SYSTEM = path.join(process.env.SystemRoot || 'C:/Windows', 'System32');

// The folder whose re-output/ holds our notes: this worktree may itself lie in there.
function repo() {
  for (let at = __dirname; ; at = path.dirname(at)) {
    if (fs.existsSync(path.join(at, 're-output', 'address-map.json')) || path.dirname(at) === at) return at;
  }
}

// options.pick(frame): only the frames it says yes to are counted ({ at: start in performance counter ticks, ms, slow }).
function analyze(file, options = {}) {
  const csp = options.csp || read(file);
  const warnings = [];
  const warn = (s) => warnings.push(s);
  if (csp.damaged) warn('the file ends in the middle of a block (the game was closed or crashed); everything before it is used');

  // --- images and names
  const exeName = csp.modules[0]?.name || csp.header.exe;
  const isGame = /^eldenring\.exe$/i.test(exeName);
  const exeFile = options.exe || (isGame ? GAME : '');
  const images = [];
  // Many analyses of the same session share what was read from the files.
  const open = (f) => {
    const all = options.images || new Map();
    if (!all.has(f)) all.set(f, new Image(f));
    return all.get(f);
  };
  if (exeFile && fs.existsSync(exeFile)) {
    if (identity(exeFile) === csp.header.exe_id) images[0] = open(exeFile);
    else warn(`${path.basename(exeFile)} on disk is not the exe that was measured: its functions are not named`);
  } else warn('no exe given: functions are shown as offsets only');
  for (const m of csp.modules) {
    if (!m || m.n === 0) continue;
    const given = (options.dlls || []).find((d) => path.basename(d).toLowerCase() === m.name.toLowerCase());
    const f = given || path.join(SYSTEM, m.name);
    // System DLLs outside System32 (the driver) and mods need --dll. The build must be the one that ran.
    if (!fs.existsSync(f)) continue;
    const fd = fs.openSync(f, 'r');
    const h = Buffer.alloc(0x400);
    fs.readSync(fd, h, 0, 0x400, 0);
    fs.closeSync(fd);
    const pe = h.readUInt32LE(0x3c);
    if (pe < 0x3f0 && h.readUInt32LE(pe + 8) === m.stamp && (given || fs.statSync(f).size < 40 << 20)) images[m.n] = open(f);
  }
  const names = new Map(); // exe offset -> given name
  const extra = options.names ? JSON.parse(fs.readFileSync(options.names, 'utf8')) : { functions: [] };
  for (const f of extra.functions) names.set(f.offset, f.name);
  const ours = isGame && images[0] ? notes(repo()) : { names: new Map(), waits: new Map(), places: new Map() };
  const calls = new Map();
  for (const m of csp.modules) if (m && images[m.n] && /^(ntdll|win32u)\.dll$/i.test(m.name)) for (const [n, s] of syscalls(images[m.n])) calls.set(n, s);
  const groups = new Map([...(isGame && images[0] ? taskGroups(images[0].pe) : []), ...csp.header.phases]);
  const phaseName = (p) => `${hex(p)}${groups.has(p) ? ' ' + groups.get(p) : ''}`;

  // --- functions
  const functions = new Map();
  const fn = (module, offset) => {
    const image = images[module];
    const root = module === NO_MODULE ? 0 : image ? image.root(offset) : 0;
    const key = module * 2 ** 32 + root;
    let f = functions.get(key);
    if (!f) functions.set(key, (f = describe(module, root, image)));
    return f;
  };
  const describe = (module, root, image) => {
    const m = csp.modules[module];
    const f = { module, root, name: '', wait: '', where: '' };
    if (module === NO_MODULE) return { ...f, name: '(code outside any module)' };
    const dll = m?.name || `module ${module}`;
    if (!image) return { ...f, name: `${dll} (whole)` };
    f.where = module === 0 ? hex(image.pe.base + root) : `${dll}+${hex(root)}`;
    if (module !== 0) {
      const e = image.exports().get(root);
      f.name = e ? `${dll}!${e}` : `${dll}+${hex(root)}`;
      if (e && /^(Nt|Zw)(Wait|Delay|SignalAndWait|RemoveIoCompletion|YieldExecution|UserMsgWait|UserWaitMessage|ReplyWait)/.test(e)) f.wait = 'whole';
      if (e && /^(RtlEnterCriticalSection|RtlAcquireSRWLock(Exclusive|Shared)|RtlSleepConditionVariable|RtlWaitOnAddress)/.test(e)) f.lock = true;
      return f;
    }
    f.wait = ours.waits.get(root) || '';
    f.name = names.get(root) || ours.names.get(root) || '';
    if (!f.name) {
      const v = image.virtuals().get(root);
      if (v) f.name = `${plain(v.name)} virtual ${v.slot}${v.classes > 1 ? ` (in ${v.classes} classes)` : ''}`;
    }
    f.note = ours.places.get(root) || '';
    return f;
  };

  // The chain above each tree node, innermost first, as functions.
  const chains = [[]];
  for (let i = 1; i < csp.nodes.length; i++) {
    const n = csp.nodes[i];
    // A return address may lie just behind its function: look at the call itself.
    chains.push([fn(n.module, n.offset - 1), ...chains[n.parent]]);
  }

  // --- samples
  const classes = { normal: { frames: 0, ms: 0 }, slow: { frames: 0, ms: 0 } };
  const pick = options.pick || (() => true);
  const frames = new Map([...csp.frames].filter(([, f]) => pick(f)));
  for (const f of frames.values()) {
    const c = classes[f.slow ? 'slow' : 'normal'];
    c.frames++;
    c.ms += f.ms;
  }
  const mainSlot = [...csp.slots.values()].find((t) => t.main)?.slot;
  const sites = new Map();
  for (const w of csp.waits) {
    const k = `${w.syscall}/${w.arg}/${w.phase}`;
    if (!sites.has(k)) sites.set(k, w);
  }
  const side = () => ({ self: new Map(), whole: new Map(), phases: new Map(), modules: new Map(), waits: new Map(), callers: new Map(), total: [0, 0], waiting: [0, 0], blind: [0, 0], raw: [0, 0], count: 0, cut: 0, lost: 0, threads: new Map() });
  const sides = { main: side(), workers: side() };
  const add = (map, key, c, ms) => {
    // [ms in normal frames, in slow frames, samples, sum of ms squared: normal, slow]
    let v = map.get(key);
    if (!v) map.set(key, (v = [0, 0, 0, 0, 0]));
    v[c] += ms;
    v[2]++;
    v[3 + c] += ms * ms;
  };
  let outside = 0;
  // Pass 1: how much of the frames' time the samples stand for (the rest was over budget, or lost).
  for (const s of csp.samples) {
    const f = frames.get(s.frame);
    if (!f) outside++;
    else if (s.thread === mainSlot) sides.main.raw[+f.slow] += s.ms;
  }
  const covered = [classes.normal, classes.slow].map((c, i) => (c.ms ? sides.main.raw[i] / c.ms : 0));
  // Moments that could not be looked at (the frame's budget was used up, or a DLL was being loaded) are spread over what
  // was seen in the same phase. [running, not looked at] per side, class and phase:
  const seen = new Map();
  const seenKey = (s, c) => `${+(s.thread === mainSlot)} ${c} ${s.phase}`;
  for (const s of csp.samples) {
    const f = frames.get(s.frame);
    if (!f || s.module === WAIT_ONLY && !(s.flags & FLAG.BLIND)) continue;
    const k = seenKey(s, +f.slow);
    if (!seen.has(k)) seen.set(k, [0, 0]);
    seen.get(k)[s.flags & FLAG.BLIND ? 1 : 0] += s.ms;
  }
  // Pass 2: everything, the main thread scaled to the frames' true length.
  for (const s of csp.samples) {
    const frame = frames.get(s.frame);
    if (!frame) continue;
    const c = +frame.slow;
    const isMain = s.thread === mainSlot;
    const t = isMain ? sides.main : sides.workers;
    let ms = isMain ? s.ms / covered[c] : s.ms;
    if (s.flags & FLAG.BLIND) t.blind[c] += ms;
    else t.count++;
    if (s.flags & FLAG.BLIND || s.module !== WAIT_ONLY) {
      const [ran, blind] = seen.get(seenKey(s, c));
      if (ran > 0 && s.flags & FLAG.BLIND) continue;
      if (ran > 0) ms *= (ran + blind) / ran;
    }
    t.total[c] += ms;
    add(t.threads, s.thread, c, ms);
    let p = t.phases.get(s.phase);
    if (!p) t.phases.set(s.phase, (p = { total: [0, 0], waiting: [0, 0], count: 0, self: new Map() }));
    p.total[c] += ms;
    p.count++;
    if (s.flags & FLAG.BLIND) {
      add(t.modules, '(not looked at)', c, ms);
      continue;
    }
    if (s.flags & FLAG.CUT) t.cut++;
    if (s.flags & FLAG.LOST) t.lost++;
    let chain;
    let wait = '';
    if (s.module === WAIT_ONLY) {
      const site = sites.get(`${s.node}/${s.offset}/${s.phase}`);
      const call = calls.get(s.node) || `system call ${s.node}`;
      chain = site ? chains[site.node] : [];
      // The first function of the game's own exe above the system's wait functions says the most.
      const by = chain.find((f) => f.module === 0);
      wait = `asleep in ${call}${by ? `, from ${label(by)}` : ''}`;
      chain = [{ name: call, where: '', module: 1, wait: 'whole', key: call }, ...chain];
      if (!functions.has(call)) functions.set(call, chain[0]);
      chain[0] = functions.get(call);
    } else {
      chain = [fn(s.module, s.offset), ...chains[s.node]];
      if (chain[0].wait === 'self') wait = `spins in ${label(chain[0])}`;
      const w = chain.find((f) => f.wait === 'whole');
      if (!wait && w) wait = `${w.module === 0 ? 'waits in' : 'in system call'} ${label(w)}`;
      const lock = chain.find((f) => f.lock);
      if (lock) wait = `lock: ${label(lock)}, from ${label(chain.find((f) => f.module === 0 && !/critical section/.test(f.name)) || lock)}`;
    }
    const module = csp.modules[s.module === WAIT_ONLY ? 1 : s.module]?.name || '(code outside any module)';
    add(t.modules, wait ? '(waiting or spinning)' : module, c, ms);
    if (wait) {
      add(t.waits, wait, c, ms);
      t.waiting[c] += ms;
      p.waiting[c] += ms;
    }
    add(t.self, chain[0], c, ms);
    if (!wait) add(p.self, chain[0], c, ms);
    const by = chain.find((f, i) => i > 0 && f !== chain[0]);
    if (by) {
      let m = t.callers.get(chain[0]);
      if (!m) t.callers.set(chain[0], (m = new Map()));
      m.set(by, (m.get(by) || 0) + ms);
    }
    for (const f of new Set(chain)) add(t.whole, f, c, ms);
  }
  // The sampler can only wake on Windows' 0.5 ms timer marks. That is harmless while the frames start anywhere between
  // the marks. If something starts them on the marks too, the samples hit the same places of every frame.
  for (const mark of [0.5, 1]) {
    let [x, y, n] = [0, 0, 0];
    for (const s of csp.samples) {
      const f = frames.get(s.frame);
      if (!f || s.thread !== mainSlot) continue;
      const a = (2 * Math.PI * (((s.at - f.at) * 1000) / csp.header.qpc_hz)) / mark;
      x += Math.cos(a);
      y += Math.sin(a);
      n++;
    }
    const together = Math.hypot(x, y) / Math.max(1, n);
    if (n > 500 && together > 0.25) {
      warn(`the frames start in step with the sampler's timer (${(100 * together).toFixed(0)} % at ${mark} ms): functions shorter than ${mark} ms may be off`);
      break;
    }
  }
  // Processor time per frame as Windows counted it, to check the workers' samples against.
  const counted = new Map();
  const mhz = csp.stats.reduce((a, s) => a + s.tsc_mhz, 0) / Math.max(1, csp.stats.length);
  const scans = Math.max(1, Math.floor((csp.stats.length - 1) / 5));
  const mean = frames.size ? (classes.normal.ms + classes.slow.ms) / frames.size : 0;
  const seconds = csp.censusUs ? csp.censusUs / 1e6 : scans * 5;
  const share = (k) => (k * 1000) / (mhz * 1e6 * seconds);
  for (const t of csp.threads.values()) if (t.slot >= 0) counted.set(t.slot, share(csp.census.get(t.id) || 0) * mean);
  return { share, counted, csp, warnings, images, classes, sides, covered, outside, phaseName, exeName, extra };
}

function label(f) {
  return f.module === 0 && f.where ? `${f.where}${f.name ? ' ' + f.name : ''}` : f.name;
}

function print(r, top) {
  const { csp, classes, sides, covered, images } = r;
  const line = (s = '') => console.log(s);
  const frames = [classes.normal.frames, classes.slow.frames];
  const per = (v) => v.slice(0, 2).map((x, i) => (frames[i] ? (x / frames[i]).toFixed(3) : '-').padStart(9)).join('');
  const all = frames[0] + frames[1];
  const both = (v) => (v[0] + v[1]) / Math.max(1, all);
  const share = (v, total) => `${((100 * (v[0] + v[1])) / Math.max(1e-9, total[0] + total[1])).toFixed(1).padStart(5)}%`;
  const table = (title, map, total, name, n = top) => {
    line(`\n${title}`);
    line('  normal     slow   share  samples');
    const rows = [...map].sort((a, b) => b[1][0] + b[1][1] - a[1][0] - a[1][1]);
    for (const [k, v] of rows.slice(0, n)) line(`${per(v)}  ${share(v, total)} ${String(v[2]).padStart(8)}  ${name(k)}`);
    const rest = rows.slice(n);
    if (rest.length) line(`${per(rest.reduce((a, [, v]) => [a[0] + v[0], a[1] + v[1]], [0, 0]))}  ${' '.repeat(16)}(${rest.length} more)`);
  };
  const detail = (t) => (f) => {
    const by = [...(t.callers.get(f) || [])].sort((a, b) => b[1] - a[1])[0];
    const text = f.module === 0 && !f.name && images[0] && f.where ? images[0].text(f.root) : '';
    return `${label(f)}${text ? ` "${text}"` : ''}${f.note ? `  [${f.note}]` : ''}${by ? `  <- ${label(by[0])}` : ''}`;
  };

  line(`${r.exeName}, ${all} frames measured: ${frames[0]} normal (mean ${(classes.normal.ms / Math.max(1, frames[0])).toFixed(2)} ms), ${frames[1]} slow (mean ${(classes.slow.ms / Math.max(1, frames[1])).toFixed(2)} ms)`);
  for (const w of r.warnings) line(`NOTE: ${w}`);
  const st = csp.stats;
  const sum = (k) => st.reduce((a, s) => a + s[k], 0);
  if (st.length) {
    line(`sampler: ${sum('main')} main and ${sum('other')} worker samples in ${st.length} s; threads held ${(sum('held_us') / Math.max(1, sum('covered'))).toFixed(0)} us a frame` +
      ` (budget ${csp.header.frame_budget_us}), ${(sum('held_us') / Math.max(1, sum('holds'))).toFixed(1)} us each, worst ${Math.max(...st.map((s) => s.worst_us)).toFixed(0)} us;` +
      ` own CPU ${(sum('cpu') / st.length / 10).toFixed(2)} % of a core; ended: ${csp.end ? csp.end.why : 'not (no closing block)'}`);
  }
  line(`the main thread's samples cover ${covered.map((c) => (100 * c).toFixed(0) + ' %').join(' / ')} of the time of normal / slow frames and are scaled to 100 %;` +
    ` not looked at (budget used up, or a DLL loading), spread within its phase: ${[0, 1].map((i) => ((100 * sides.main.blind[i]) / Math.max(1e-9, sides.main.total[i])).toFixed(1) + ' %').join(' / ')}`);
  const chains = sides.main.count;
  line(`call chains of the main thread: ${((100 * sides.main.cut) / Math.max(1, chains)).toFixed(1)} % cut at the outer end, ${((100 * sides.main.lost) / Math.max(1, chains)).toFixed(1)} % lost in code without unwind data`);
  line('\nAll numbers are milliseconds per frame, over normal and over slow frames.');

  const { main, workers } = sides;
  const split = (n, t) => {
    const busy = [0, 1].map((i) => t.total[i] - t.waiting[i]);
    line(`${per(busy)}  busy${per(t.waiting)}  waiting or spinning   ${n}`);
  };
  line('\n== Main thread and workers');
  line('  normal     slow');
  split('main thread', main);
  split('sampled workers together (their sleeping is not counted)', workers);
  for (const [slot, v] of [...workers.threads].sort((a, b) => a[0] - b[0])) line(`${per(v)}  ${csp.slots.get(slot)?.name || 'thread ' + slot}  (${r.counted.get(slot)?.toFixed(3) ?? '?'} counted by Windows)`);

  if (csp.census.size && st.length) {
    line('\n== Processor time of all threads (counted by Windows, whole run)');
    const rows = new Map();
    for (const [id, k] of csp.census) {
      const t = csp.threads.get(id);
      const at = csp.starts.get(id);
      const name = t?.main ? 'main thread' : (t?.name || '').replace(/[:\s]*\d+$/, ' *') || `(unnamed, started in ${csp.modules[at?.module]?.name || 'unknown code'})`;
      const v = rows.get(name) || [0, 0];
      rows.set(name, [v[0] + k, v[1] + 1]);
    }
    for (const [name, [k, n]] of [...rows].sort((a, b) => b[1][0] - a[1][0]).slice(0, 20)) line(`${(r.share(k) * 100).toFixed(1).padStart(7)} % of a core  ${String(n).padStart(3)} x ${name}`);
  }

  for (const [title, t] of [['Main thread', main], ['Workers', workers]]) {
    if (!t.count) continue;
    line(`\n================ ${title} ================`);
    table('== By module', t.modules, t.total, (k) => k, 15);
    table('== Waiting and spinning', t.waits, t.total, (k) => k, 15);
    table('== By phase (what the main thread was doing at that time)', new Map([...t.phases].map(([p, v]) => [p, [...v.total, v.count]])), t.total, (p) => {
      const v = t.phases.get(p);
      return `${r.phaseName(p)}  (waiting ${both(v.waiting).toFixed(3)})`;
    }, 40);
    const working = new Map([...t.self].filter(([f]) => !f.wait));
    table('== Functions by their own time (waiting left out)', working, t.total, detail(t));
    table('== Functions with everything they call', t.whole, t.total, (f) => label(f) || f.name, top * 2);
    line('\n== Top functions of the heaviest phases');
    for (const [p, v] of [...t.phases].sort((a, b) => b[1].total[0] + b[1].total[1] - a[1].total[0] - a[1].total[1]).slice(0, 12)) {
      line(`${per(v.total)}  ${r.phaseName(p)}`);
      for (const [f, x] of [...v.self].sort((a, b) => b[1][0] + b[1][1] - a[1][0] - a[1][1]).slice(0, 5)) line(`${per(x)}      ${label(f)}`);
    }
  }
}

function toJson(r) {
  const rows = (t, m) => [...m].map(([f, v]) => ({ module: r.csp.modules[f.module]?.name, function: f.where, name: f.name, wait: !!f.wait, normal_ms: v[0], slow_ms: v[1], samples: v[2] })).sort((a, b) => b.normal_ms + b.slow_ms - a.normal_ms - a.slow_ms);
  const one = (t) => ({
    busy_ms: [0, 1].map((i) => t.total[i] - t.waiting[i]), waiting_ms: t.waiting, self: rows(t, t.self), inclusive: rows(t, t.whole),
    phases: [...t.phases].map(([p, v]) => ({ phase: p, name: r.phaseName(p), normal_ms: v.total[0], slow_ms: v.total[1], waiting_ms: v.waiting })),
  });
  return { exe: r.exeName, exe_id: r.csp.header.exe_id, note: 'times are totals over all frames of the class', frames: r.classes, main: one(r.sides.main), workers: one(r.sides.workers) };
}

module.exports = { analyze, print, label, repo };

if (require.main === module) {
  const args = process.argv.slice(2);
  const o = { dlls: [], top: 25 };
  let file;
  while (args.length) {
    const a = args.shift();
    if (a === '--exe') o.exe = args.shift();
    else if (a === '--names') o.names = args.shift();
    else if (a === '--dll') o.dlls.push(args.shift());
    else if (a === '--top') o.top = +args.shift();
    else if (a === '--json') o.json = args.shift();
    else file = a;
  }
  if (!file) {
    console.error('usage: node report.cjs FILE.csp [--exe EXE] [--top N] [--names NAMES.json] [--dll DLL]... [--json OUT.json]');
    process.exit(2);
  }
  const r = analyze(file, o);
  print(r, o.top);
  if (o.json) fs.writeFileSync(o.json, JSON.stringify(toJson(r), null, 1));
}
