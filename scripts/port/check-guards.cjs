'use strict';
// Port tooling: the source carries short byte guards taken from the game build
// it was charted on (the `*_PROLOGUE` arrays checked before a hook goes in) and
// byte patterns for the boot patches (`pelite::pattern!`). Both are ground
// truth from the old build. This compares them with the new executable:
//   - each guard against the bytes at its mapped address (a RIP-relative
//     displacement inside a guard may differ: where it points is reported);
//   - each pattern against all of the new code: how many places match.
// Prints verdicts and addresses only.
//
// usage: node scripts/port/check-guards.cjs NEW_EXE VERIFY_JSON
const fs = require('fs');
const path = require('path');
const { PE } = require('./pe.cjs');

const [exe, verifyFile] = process.argv.slice(2);
const BASE = 0x140000000;
const hex = (n) => '0x' + n.toString(16);
const pe = new PE(exe);
pe.functions();
const rows = JSON.parse(fs.readFileSync(verifyFile, 'utf8')).rows;
const byName = new Map();
for (const r of rows) for (const n of r.names || []) byName.set(n, r);

const SRC = 'crates/unseamless-coop/src';
const files = fs.readdirSync(SRC).filter((f) => f.endsWith('.rs')).map((f) => path.join(SRC, f));

// ---- guards ---------------------------------------------------------------------
const PAIR = { LEAVE_INLINE_PROLOGUE: 'LEAVE_INLINE_ENTRY_OFFSET' };
const guards = [];
for (const f of files) {
  const text = fs.readFileSync(f, 'utf8');
  for (const m of text.matchAll(/const ([A-Z0-9_]+_PROLOGUE): \[u8; ?(\d+)\] =\s*\[([^\]]+)\];/g)) {
    const bytes = m[3].split(',').map((s) => s.trim()).filter(Boolean).map((s) => parseInt(s, 16));
    guards.push({ name: m[1], site: PAIR[m[1]] || m[1].replace(/_PROLOGUE$/, '_OFFSET'), bytes, file: path.basename(f) });
  }
}
const out = { guards: [], patterns: [] };
for (const g of guards) {
  const row = byName.get(g.site);
  if (!row || !row.new) {
    out.guards.push({ guard: g.name, site: g.site, verdict: 'no mapped address' });
    continue;
  }
  const at = parseInt(row.new, 16) - BASE;
  const now = [...pe.image.subarray(at, at + g.bytes.length)];
  const diff = [];
  for (let i = 0; i < g.bytes.length; i++) if (now[i] !== g.bytes[i]) diff.push(i);
  let verdict = diff.length ? 'DIFFERENT' : 'identical';
  let note;
  // A guard whose only differences sit inside one 4-byte displacement of a
  // `48 8B 05` / `48 8D 0D`-style RIP-relative instruction still matches.
  if (diff.length) {
    for (let i = 0; i + 7 <= g.bytes.length; i++) {
      const rip = (g.bytes[i] & 0xf8) === 0x48 && [0x8b, 0x8d, 0x89, 0x3b, 0x39].includes(g.bytes[i + 1]) && (g.bytes[i + 2] & 0xc7) === 0x05;
      if (!rip) continue;
      if (diff.every((d) => d >= i + 3 && d < i + 7) && now[i] === g.bytes[i] && now[i + 1] === g.bytes[i + 1] && now[i + 2] === g.bytes[i + 2]) {
        const oldAt = parseInt(row.old, 16) - BASE;
        const oldTarget = oldAt + i + 7 + Buffer.from(g.bytes.slice(i + 3, i + 7)).readInt32LE(0);
        const newTarget = at + i + 7 + pe.image.readInt32LE(at + i + 3);
        verdict = 'identical but for one data reference';
        note = `data ${hex(BASE + oldTarget)} -> ${hex(BASE + newTarget)} (shift ${hex(newTarget - oldTarget)})`;
      }
    }
  }
  out.guards.push({ guard: g.name, site: g.site, old: row.old, new: row.new, bytes: g.bytes.length, verdict, differing: diff.length || undefined, note });
}

// ---- boot-patch patterns ----------------------------------------------------------
const appText = fs.readFileSync(path.join(SRC, 'app.rs'), 'utf8');
const text = pe.sections.filter((s) => s.exec);
for (const m of appText.matchAll(/pelite::pattern!\("([^"]+)"\)/g)) {
  const atoms = m[1].trim().split(/\s+/).map((t) => (t === '?' ? -1 : parseInt(t, 16)));
  const hits = [];
  const first = atoms[0];
  for (const s of text) {
    const end = s.rva + s.size - atoms.length;
    for (let at = s.rva; at <= end; at++) {
      if (first >= 0 && pe.image[at] !== first) continue;
      let ok = true;
      for (let i = 1; i < atoms.length; i++)
        if (atoms[i] >= 0 && pe.image[at + i] !== atoms[i]) {
          ok = false;
          break;
        }
      if (ok) {
        hits.push(at);
        if (hits.length > 8) break;
      }
    }
  }
  const line = appText.slice(0, m.index).split('\n').length;
  out.patterns.push({ line, pattern: m[1], matches: hits.length > 8 ? '9+' : hits.length, at: hits.slice(0, 3).map((h) => hex(BASE + h)) });
}
console.log(JSON.stringify(out, null, 1));
