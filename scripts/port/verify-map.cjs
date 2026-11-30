'use strict';
// Port tooling: second, independent evidence for the address map made by
// map-addresses.cjs, again from the new executable alone.
//
// The functions the map is sure about (a charted function start that landed on
// a new function start inside a long agreeing run) are read as they are in the
// new build: every direct call or jump they make, and every data address they
// touch. A charted address is "seen" when one of those sure functions calls it
// (code) or touches it (data) at the mapped place. One charted function using
// another charted address at exactly the predicted spot is not a coincidence.
//
// For rows the map is unsure about (and for writable data, which it does not
// map), every shift in the plausible range is tried and the shifts that sure
// functions vouch for are listed.
//
// usage: node scripts/port/verify-map.cjs NEW_EXE MAP_JSON [--out FILE]
const fs = require('fs');
const { PE } = require('./pe.cjs');

const args = process.argv.slice(2);
const outAt = args.indexOf('--out');
const outFile = outAt >= 0 ? args[outAt + 1] : null;
const [exe, mapFile] = args.filter((a, i) => !a.startsWith('--') && i !== outAt + 1);
const BASE = 0x140000000;
const hex = (n) => (n < 0 ? '-0x' + (-n).toString(16) : '0x' + n.toString(16));

const pe = new PE(exe);
pe.functions();
const map = JSON.parse(fs.readFileSync(mapFile, 'utf8'));
const rows = map.rows.map((r) => ({ ...r, rva: parseInt(r.old, 16) - BASE, newRva: r.new ? parseInt(r.new, 16) - BASE : null, shiftN: r.shift == null ? null : parseInt(r.shift.replace('-0x', '-'), 16) * (r.shift.startsWith('-') ? 1 : 1) }));
for (const r of rows) if (r.shift != null) r.shiftN = r.shift.startsWith('-') ? -parseInt(r.shift.slice(3), 16) : parseInt(r.shift, 16);

// ---- what the sure functions call and touch ----------------------------------
const sure = rows.filter((r) => r.section === 'text' && r.confidence === 'sure' && r.on_start);
const calls = new Map(); // target rva -> Set(old caller)
const touches = new Map(); // data rva -> Set(old caller)
const note = (m, k, v) => {
  if (!m.has(k)) m.set(k, new Set());
  m.get(k).add(v);
};
const text = pe.sections.find((s) => s.name === '.text');
for (const r of sure) {
  const fn = pe.functionAt(r.newRva);
  if (!fn || fn.begin !== r.newRva) continue;
  for (let at = fn.begin; at + 5 <= fn.end; at++) {
    const op = pe.image[at];
    if (op === 0xe8 || op === 0xe9) {
      const target = at + 5 + pe.image.readInt32LE(at + 1);
      if (target >= text.rva && target < text.rva + text.size && target % 16 === 0) note(calls, target, r.old);
    }
  }
  for (const ref of pe.dataRefs(fn.begin, fn.end)) note(touches, ref.target, r.old);
}

// ---- vtable slots: a charted function that is a method of a named class -------
const { byVtable } = pe.rtti();
const slotOf = new Map(); // function rva -> ["Class[slot]", ...]
for (const [vt, info] of byVtable) {
  if (!/DLN[RW]3D|CS@@|DLNET|Steam/.test(info.name)) continue;
  pe.slots(vt).forEach((fn, i) => {
    if (!slotOf.has(fn)) slotOf.set(fn, []);
    if (slotOf.get(fn).length < 3) slotOf.get(fn).push(`${info.name.replace(/^\.\?A[VU]/, '').replace(/@@$/, '')}[${i}]`);
  });
}

// ---- judge every row ------------------------------------------------------------
const RANGE = { text: [0, 0x4400], rdata: [0x4000, 0x7000], data: [0x6000, 0x8000] };
for (const r of rows) {
  const seen = r.section === 'text' ? calls : touches;
  r.seen_by = r.newRva != null && seen.has(r.newRva) ? [...seen.get(r.newRva)].slice(0, 4) : [];
  r.method_of = r.newRva != null && slotOf.has(r.newRva) ? slotOf.get(r.newRva) : undefined;
  // Other shifts sure functions vouch for.
  const [lo, hi] = RANGE[r.section];
  const step = r.section === 'text' ? 0x10 : r.section === 'rdata' ? 8 : 4;
  const vouched = [];
  for (let d = lo; d <= hi; d += step) {
    const at = r.rva + d;
    if (seen.has(at)) vouched.push({ shift: d, by: seen.get(at).size });
  }
  r.vouched = vouched;
}

// ---- verdicts ---------------------------------------------------------------------
// confirmed: the mapped place is seen (called/touched) by a sure function, or is
//            itself a sure function start.
// consistent: mapped, nothing contradicts it, but nothing independent saw it.
// conflict: sure functions vouch only for a DIFFERENT shift.
// proposed: unmapped (data) with exactly one vouched shift.
// A site inside a function: the function it sits in must itself be a charted
// function start that moved by the same shift (then the site moved with it).
const startShift = new Map();
for (const r of rows) if (r.section === 'text' && r.newRva != null && (r.on_start || (r.called_by && r.called_by.length))) startShift.set(r.newRva, r.shiftN);
for (const r of rows) {
  if (r.section !== 'text' || r.newRva == null) continue;
  const fn = pe.functionAt(r.newRva);
  r.inside = fn && fn.begin !== r.newRva && startShift.get(fn.begin) === r.shiftN ? hex(BASE + fn.begin) : undefined;
  // The call this address returns from, if the five bytes before it are one.
  if (pe.image[r.newRva - 5] === 0xe8) {
    const target = r.newRva + pe.image.readInt32LE(r.newRva - 4);
    if (target > 0 && target < pe.imageSize && pe.isCode(target)) r.after_call = hex(BASE + target);
  }
}
for (const r of rows) {
  // Data rows: map-addresses.cjs already weighed their evidence (fixed points,
  // new vtables, what sure functions touch).
  if (r.section !== 'text') {
    r.verdict = r.newRva == null ? 'unmapped' : r.confidence === 'sure' ? 'confirmed' : 'consistent';
    continue;
  }
  const own = r.shiftN;
  const others = r.vouched.filter((v) => v.shift !== own);
  if (r.newRva != null && r.seen_by.length) r.verdict = 'confirmed';
  else if (r.newRva != null && r.confidence === 'sure' && (r.on_start || (r.called_by && r.called_by.length))) r.verdict = 'confirmed';
  else if (r.newRva != null && r.method_of) r.verdict = 'confirmed';
  else if (r.newRva != null && r.confidence === 'sure' && r.inside) r.verdict = 'confirmed-inside';
  else if (r.newRva != null && r.confidence === 'sure' && r.on_vtable) r.verdict = 'confirmed';
  else if (r.newRva == null && r.vouched.length === 1) {
    r.verdict = 'proposed';
    r.proposed = hex(BASE + r.rva + r.vouched[0].shift);
  } else if (r.newRva == null) r.verdict = r.vouched.length ? 'ambiguous' : 'unmapped';
  else if (others.length && !r.seen_by.length && r.confidence !== 'sure') r.verdict = 'conflict';
  else r.verdict = 'consistent';
}

const out = rows.map((r) => ({
  old: r.old,
  new: r.new,
  shift: r.shift,
  section: r.section,
  confidence: r.confidence,
  verdict: r.verdict,
  proposed: r.proposed,
  on_start: r.on_start,
  bracketed: r.bracketed,
  run: r.run,
  seen_by: r.seen_by.length ? r.seen_by : undefined,
  called_by: r.called_by,
  inside: r.inside,
  after_call: r.after_call,
  method_of: r.method_of,
  class: r.class,
  why: r.why,
  vouched: r.vouched.length && r.verdict !== 'confirmed' ? r.vouched.slice(0, 8).map((v) => `${hex(v.shift)}x${v.by}`) : undefined,
  names: r.names,
  kinds: r.kinds,
  where: r.where,
}));
const summary = {};
for (const r of out) {
  const k = `${r.section}:${r.verdict}`;
  summary[k] = (summary[k] || 0) + 1;
}
if (outFile) fs.writeFileSync(outFile, JSON.stringify({ sure_functions: sure.length, call_targets: calls.size, data_targets: touches.size, rows: out }, null, 1));
console.log(JSON.stringify({ sure_functions: sure.length, call_targets: calls.size, data_targets: touches.size, summary }, null, 1));
