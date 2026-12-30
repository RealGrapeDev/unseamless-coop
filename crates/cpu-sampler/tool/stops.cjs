'use strict';
// The stops of a session that played itself (profile-session.ps1 -Auto): tables for each stop and phase, and two such
// sessions side by side. Used by session.cjs.
//
// The route is the same every time and the first stop comes again at the end of each part. What differs between those two
// visits is noise: the same place, settings and pad input. A difference between two sessions counts only when it is
// clearly larger than that.
const fs = require('fs');
const path = require('path');

const PHASES = { 2: 'turn', 3: 'run' };
// Fewer undisturbed frames without the sampler give no number.
const FEWEST = 100;
// So many times its uncertainty before a difference is called one.
const SURE = 3;

const middle = (v, p = 0.5) => {
  if (!v.length) return NaN;
  const s = Float64Array.from(v).sort();
  return s[Math.min(s.length - 1, Math.floor(s.length * p))];
};
const mean = (v) => v.reduce((a, x) => a + x, 0) / Math.max(1, v.length);
const spread = (v) => (v.length < 2 ? NaN : Math.sqrt(v.reduce((a, x) => a + (x - mean(v)) ** 2, 0) / (v.length - 1)));
const num = (x, w = 8, d = 2) => (Number.isFinite(x) ? x.toFixed(d) : '-').padStart(w);
const signed = (x, d) => (Number.isFinite(x) ? `${x > 0 ? '+' : ''}${x.toFixed(d)}` : '-');

// stops.csv: one line for each arrival that ended. An arrival without a line was cut off with the game.
function readStops(dir) {
  const file = path.join(dir, 'stops.csv');
  if (!fs.existsSync(file)) return [];
  const [head, ...lines] = fs.readFileSync(file, 'utf8').trim().split(/\r?\n/).map((l) => l.split(','));
  return lines.filter((l) => l.length === head.length).map((l) => {
    const r = Object.fromEntries(head.map((h, i) => [h, l[i]]));
    return { ...r, run: +r.run, part: +r.part, again: r.again === '1' };
  });
}

// The measured pieces: one for each arrival and phase.
function pieces(s) {
  const stops = readStops(s.dir);
  const by = new Map();
  for (const f of s.frames) {
    if (!f.stop || !PHASES[f.stop & 15]) continue;
    const list = by.get(f.stop) || by.set(f.stop, []).get(f.stop);
    list.push(f);
  }
  return [...by].map(([mark, all]) => {
    const run = mark >> 4;
    const stop = stops.find((x) => x.run === run) || { run, key: '?', name: '(not finished)', part: all[0].raised ? 2 : 1, again: false, result: 'cut off', notes: '' };
    const clean = all.filter((f) => f.clean);
    const off = clean.filter((f) => !f.sampling && f.settled && f.part === stop.part);
    const settings = [...new Set(off.map((f) => `${f.cap} fps, ${f.setting}`))];
    const v = (k, p) => middle(off.map((f) => f[k]), p);
    // Ms the card worked on a frame, from the answers inside this piece.
    let [busy, frames, answers, since] = [0, 0, 0, -1];
    for (const f of all) {
      if (since >= 0) since++;
      if (f.card < 0) continue;
      if (since > 0) [busy, frames, answers] = [busy + f.card, frames + since, answers + 1];
      since = 0;
    }
    return {
      run, stop, phase: PHASES[mark & 15], where: `${stop.key}${stop.again ? ' again' : ''}`, n: off.length, settings,
      fps: 1000 / v('period'), work: v('work'), busy: v('busy'), busy95: v('busy', 0.95), busy99: v('busy', 0.99),
      weather: middle(off.map((f) => f.weather)), card: answers >= 3 ? busy / frames : NaN, good: off.length >= FEWEST && settings.length === 1 && stop.result === 'ok', slow: slow(off),
    };
  }).sort((a, b) => a.run - b.run || (a.phase < b.phase ? 1 : -1));
}

function slow(frames) {
  const usual = middle(frames.map((f) => f.work));
  return frames.length ? frames.filter((f) => f.work > Math.max(usual * 1.3, usual + 2)).length / frames.length : NaN;
}

// One standard deviation of a single value, as a share of it, from the visits to the same stop in the same part and phase.
function noise(sessions, key) {
  const d = [];
  for (const all of sessions) {
    for (const a of all.filter((p) => p.good && !p.stop.again)) {
      const b = all.find((p) => p.good && p.stop.again && p.stop.grace === a.stop.grace && p.stop.part === a.stop.part && p.phase === a.phase);
      if (b) d.push(Math.log(b[key] / a[key]));
    }
  }
  return { share: d.length ? Math.sqrt(mean(d.map((x) => x * x)) / 2) : NaN, pairs: d.length };
}

function report(s, line) {
  const all = pieces(s);
  line('\n== The stops (the session played itself): the main thread at each, ms a frame, undisturbed frames without the sampler');
  if (!all.length) return line('   none was reached');
  line('  part  stop            phase   fps    BUSY    95%     99%    card   slow frames   frames   ');
  for (const p of all) {
    const note = [p.stop.result === 'ok' ? '' : p.stop.result.toUpperCase(), p.settings.length > 1 ? 'SETTINGS CHANGED' : '', p.n < FEWEST ? 'too few frames' : '', p.stop.notes].filter(Boolean).join('; ');
    line(`${String(p.stop.part).padStart(5)}   ${p.where.padEnd(15)} ${p.phase.padEnd(5)}${num(p.fps, 6, 0)}${num(p.busy)}${num(p.busy95)}${num(p.busy99)}${num(p.card)}   ${num(100 * p.slow, 7, 1)} %  ${String(p.n).padStart(8)}   ${p.phase === 'turn' ? p.stop.name : ''}${note ? `  [${note}]` : ''}`);
  }
  const n = noise([all], 'busy');
  line(n.pairs ? `   the first stop came again ${n.pairs} time(s) (parts and phases): a value here is good to about ${(100 * n.share).toFixed(1)} % (one standard deviation)` : '   the first stop never came again: how good these values are is not known');
}

// ---- two sessions ---------------------------------------------------------------------------------------------------

const unit = (p) => `${p.stop.part}|${p.stop.grace}|${p.stop.again}|${p.phase}`;

// Pairs of equal places, of one or more sessions on each side: [name, values before, values after].
function pairs(before, after) {
  const group = (sessions) => {
    const m = new Map();
    for (const p of sessions.flat().filter((p) => p.good)) (m.get(unit(p)) || m.set(unit(p), []).get(unit(p))).push(p);
    return m;
  };
  const [a, b] = [group(before), group(after)];
  return [...a].filter(([k]) => b.has(k)).map(([k, x]) => ({ p: x[0], a: x, b: b.get(k) }));
}

// The verdict on a mean difference: its own spread over the stops, or the noise of repeated stops, whichever is larger.
function verdict(d, floor) {
  const n = d.length;
  const m = mean(d);
  const error = Math.max(n > 1 ? spread(d) / Math.sqrt(n) : 0, Number.isFinite(floor) ? floor / Math.sqrt(n) : 0);
  const known = n >= 4 && Number.isFinite(floor);
  return { m, error, n, sure: known && error > 0 && Math.abs(m) > SURE * error };
}

function compare(before, after, tools, line) {
  const { load, analyze, label, top } = tools;
  const open = (dirs) => dirs.map((d) => load(d));
  const [A, B] = [open(before), open(after)];
  const [pa, pb] = [A.map(pieces), B.map(pieces)];
  line(`COMPARISON (private): before = ${A.map((s) => path.basename(s.dir)).join(' + ')}, after = ${B.map((s) => path.basename(s.dir)).join(' + ')}`);
  for (const [name, list] of [['before', A], ['after ', B]]) line(`   ${name}: build ${[...new Set(list.map((s) => s.parts.head.dll))].join(', ')}; co-op features ${[...new Set(list.map((s) => (s.parts.head.with_coop === 'true' ? 'on' : 'off')))].join(', ')}`);
  const all = pairs(pa, pb);
  if (!all.length) return line('   NOTHING TO COMPARE: no stop was measured to its end in both');
  // Another picture or another cap is another question.
  const same = all.filter((x) => new Set([...x.a, ...x.b].flatMap((p) => p.settings)).size === 1);
  if (same.length < all.length) line(`   LEFT OUT: ${all.length - same.length} of ${all.length} places had other graphics settings or another cap: ${[...new Set(all.flatMap((x) => [...x.a, ...x.b].flatMap((p) => p.settings)))].join(' / ')}`);
  if (!same.length) return line('   NOTHING TO COMPARE at the same settings');
  if (A.length < 2 || B.length < 2) line('   NOTE: one session on a side does not show how much two starts of the SAME build differ (temperature, other programs). Compare two sessions of the same build first, or give two on each side');
  const missing = [...new Set([...pa, ...pb].flat().filter((p) => !same.some((x) => unit(x.p) === unit(p))).map((p) => `${p.where} (part ${p.stop.part}, ${p.phase}${p.stop.result === 'ok' ? '' : `, ${p.stop.result}`})`))];
  if (missing.length) line(`   only in one of them, or not to its end: ${missing.join(', ')}`);

  const out = { places: same.length, all: {}, functions: [] };
  for (const [key, title] of [['busy', 'median of BUSY (without the limiter and the three waits)'], ['busy95', '95 % of BUSY'], ['work', "median without the limiter's wait only"]]) {
    const n = noise([...pa, ...pb], key);
    line(`\n== ${title}, ms a frame`);
    line(n.pairs ? `   noise: ${(100 * n.share).toFixed(1)} % (one standard deviation of a value, from ${n.pairs} repeated visits). "yes": more than ${SURE} times what the noise allows` : '   NOISE UNKNOWN (no repeated visit): no difference is called one');
    line('  part  stop            phase    before   after   difference   real?');
    // Turn and run of one arrival are no two independent answers: they count once.
    const visits = new Map();
    for (const { p, a, b } of same) {
      const [x, y] = [mean(a.map((q) => q[key])), mean(b.map((q) => q[key]))];
      const r = Math.log(y / x);
      const visit = `${p.stop.part}|${p.stop.grace}|${p.stop.again}`;
      (visits.get(visit) || visits.set(visit, []).get(visit)).push(r);
      const allowed = SURE * n.share * Math.sqrt(1 / a.length + 1 / b.length);
      const real = !Number.isFinite(allowed) ? '?' : Math.abs(r) <= allowed ? '-' : r < 0 ? 'yes, less' : 'yes, MORE';
      line(`${String(p.stop.part).padStart(5)}   ${p.where.padEnd(15)} ${p.phase.padEnd(5)} ${num(x)}${num(y)}   ${signed(100 * (y / x - 1), 1).padStart(7)} %   ${real}${a[0].weather === b[0].weather ? '' : `  [other weather: ${a[0].weather}, ${b[0].weather}]`}`);
    }
    const v = verdict([...visits.values()].map(mean), n.share * Math.sqrt(1 / A.length + 1 / B.length));
    out.all[key] = { change: Math.exp(v.m) - 1, sure: v.sure };
    line(`   ALL ${v.n} ARRIVALS: ${signed(100 * (Math.exp(v.m) - 1), 1)} % (+-${(100 * v.error).toFixed(1)} %): ${v.sure ? (v.m < 0 ? 'A GAIN' : 'A LOSS') : 'no difference that is larger than the noise'}`);
  }

  // Functions: own time for each arrival, then the difference at each stop. The same stops, so what the places cost cancels.
  const runs = (sessions, sets) => {
    const m = new Map();
    sessions.forEach((s, i) => {
      const cache = new Map();
      for (const p of sets[i].filter((q) => q.phase === 'run' && same.some((x) => unit(x.p) === unit(q)))) {
        const values = new Map();
        let frames = 0;
        for (const { name, csp } of s.csps) {
          const pick = (f) => {
            const mine = s.find(f.at);
            return !!mine && mine.clean && mine.stop >> 4 === p.run && !!PHASES[mine.stop & 15];
          };
          const r = analyze(path.join(s.dir, name), { csp, pick, images: cache });
          frames += r.classes.normal.frames + r.classes.slow.frames;
          for (const side of ['main', 'workers']) {
            for (const [f, v] of r.sides[side].self) {
              if (f.wait) continue;
              const k = `${side === 'main' ? 'main   ' : 'workers'} ${f.where || f.name}`;
              const e = values.get(k) || values.set(k, { sum: 0, text: label(f) }).get(k);
              e.sum += v[0] + v[1];
            }
          }
        }
        if (frames < FEWEST) continue;
        const k = `${p.stop.part}|${p.stop.grace}|${p.stop.again}`;
        (m.get(k) || m.set(k, []).get(k)).push({ p, frames, values });
      }
    });
    return m;
  };
  const [ra, rb] = [runs(A, pa), runs(B, pb)];
  const places = [...ra.keys()].filter((k) => rb.has(k));
  line(`\n== Functions by their own time, ms a frame, mean over ${places.length} arrivals (turn and run together)`);
  if (places.length < 4) return line('   too few arrivals with samples in both'), out;
  const names = new Map();
  for (const x of [...ra.values(), ...rb.values()].flat()) for (const [k, v] of x.values) names.set(k, v.text);
  const at = (list, k) => mean(list.map((x) => (x.values.get(k)?.sum || 0) / x.frames));
  // The noise of a function: what it differs by when the same stop comes again, in all sessions.
  const again = (k) => {
    const d = [];
    for (const m of [ra, rb]) {
      for (const [place, list] of m) {
        const [part, grace, twice] = place.split('|');
        const other = twice === 'false' && m.get(`${part}|${grace}|true`);
        if (other) d.push(at(other, k) - at(list, k));
      }
    }
    return d.length ? Math.sqrt(mean(d.map((x) => x * x)) / 2) : NaN;
  };
  const rows = [...names].map(([k, text]) => {
    const x = places.map((q) => at(ra.get(q), k));
    const y = places.map((q) => at(rb.get(q), k));
    return { k, text, a: mean(x), b: mean(y), ...verdict(x.map((v, i) => y[i] - v), again(k) * Math.sqrt(1 / A.length + 1 / B.length)) };
  }).filter((r) => Math.max(r.a, r.b) >= 0.005);
  line('    before   after   difference          real?       function');
  rows.sort((p, q) => q.sure - p.sure || Math.abs(q.m) - Math.abs(p.m));
  for (const r of rows.slice(0, top)) line(`${num(r.a, 10, 3)}${num(r.b, 8, 3)}   ${signed(r.m, 3).padStart(7)} +-${r.error.toFixed(3)}   ${(r.sure ? (r.m < 0 ? 'yes, less' : 'yes, MORE') : '-').padEnd(9)}   ${r.k.slice(0, 7)} ${r.text}`);
  line(`   ${rows.filter((r) => r.sure).length} of ${rows.length} functions differ by more than ${SURE} times their uncertainty. With so many of them one or two can do so by chance: believe the one you changed, and its callers.`);
  out.functions = rows;
  return out;
}

module.exports = { report, compare, pieces };
