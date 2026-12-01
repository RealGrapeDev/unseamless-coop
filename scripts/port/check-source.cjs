'use strict';
// Port tooling: checks the Rust sources AS THEY ARE against a game executable.
// Run it after a port, and again after any game update, before trusting a build:
//   1. every `*_PROLOGUE` byte guard must match the bytes at its address constant;
//   2. every boot-patch pattern (`pelite::pattern!`) must match exactly once;
//   3. every named address constant must point at the right kind of thing
//      (code / a named RTTI vtable / data), and the Steam import slots the code
//      reads by offset must carry the expected import names;
//   4. (with a verify map) no address of the old game version is left in code.
// Prints verdicts and addresses only. Exit code 1 when a hard check fails.
//
// usage: node scripts/port/check-source.cjs EXE [VERIFY_JSON]
const fs = require('fs');
const path = require('path');
const { PE } = require('./pe.cjs');

const [exe, verifyFile] = process.argv.slice(2);
if (!exe) {
  console.error('usage: node scripts/port/check-source.cjs EXE [VERIFY_JSON]');
  process.exit(2);
}
const BASE = 0x140000000;
const hex = (n) => '0x' + n.toString(16);
const norm = (s) => parseInt(s.replace(/^0x/i, '').replace(/_/g, ''), 16);
const pe = new PE(exe);
pe.functions();
const { byVtable } = pe.rtti();
const imports = pe.imports();

function walk(dir, out) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) {
      if (e.name !== 'target') walk(p, out);
    } else if (e.name.endsWith('.rs')) out.push(p);
  }
  return out;
}
const files = walk('crates', []);
const sources = files.map((f) => ({ file: f.replace(/\\/g, '/'), text: fs.readFileSync(f, 'utf8') }));

const failures = [];
const out = { exe: path.basename(exe), constants: 0, guards: [], patterns: [], kinds: {}, imports: [], leftovers: [] };

// ---- named constants --------------------------------------------------------
const consts = new Map();
for (const { file, text } of sources) {
  for (const m of text.matchAll(/const ([A-Z0-9_]+): usize = (0x[0-9a-fA-F_]{6,12})( - (?:0x1_4000_0000|PREFERRED_BASE))?;/g)) {
    if (!m[3] && !/(_RVA|_OFFSET)$/.test(m[1])) continue;
    const v = norm(m[2]);
    consts.set(m[1], { rva: m[3] ? v - BASE : v, file });
  }
  for (const m of text.matchAll(/const ([A-Z0-9_]+_RVAS): \[usize; \d+\] = \[([^\]]+)\];/g))
    m[2].split(',').forEach((lit, i) => consts.set(`${m[1]}[${i}]`, { rva: norm(lit.trim()), file }));
}
out.constants = consts.size;
for (const [name, c] of consts) {
  const s = pe.section(c.rva);
  let kind;
  if (!s) kind = 'OUTSIDE THE IMAGE';
  else if (s.exec) kind = pe.isFunctionStart(c.rva) ? 'code: function start' : pe.functionAt(c.rva) ? 'code: inside a function' : 'code: no table entry (leaf or thunk)';
  else if (byVtable.has(c.rva)) kind = `vtable of ${byVtable.get(c.rva).name}`;
  else kind = `data (${s.name})`;
  c.kind = kind;
  out.kinds[kind.startsWith('vtable') ? 'vtable (named class)' : kind] = (out.kinds[kind.startsWith('vtable') ? 'vtable (named class)' : kind] || 0) + 1;
  if (kind === 'OUTSIDE THE IMAGE') failures.push(`${name}: ${hex(BASE + c.rva)} is outside the image`);
  if (/VTABLE/.test(name) && !kind.startsWith('vtable')) failures.push(`${name}: ${hex(BASE + c.rva)} is not an RTTI vtable`);
}
out.vtables = [...consts].filter(([, c]) => c.kind.startsWith('vtable')).map(([n, c]) => `${n} = ${hex(BASE + c.rva)}: ${c.kind}`);

// ---- byte guards --------------------------------------------------------------
const PAIR = { LEAVE_INLINE_PROLOGUE: 'LEAVE_INLINE_ENTRY_OFFSET' };
for (const { text } of sources) {
  for (const m of text.matchAll(/const ([A-Z0-9_]+_PROLOGUE): \[u8; ?(\d+)\] =\s*\[([^\]]+)\];/g)) {
    const bytes = m[3].split(',').map((s) => s.trim()).filter(Boolean).map((s) => parseInt(s, 16));
    const site = PAIR[m[1]] || m[1].replace(/_PROLOGUE$/, '_OFFSET');
    const c = consts.get(site);
    if (!c) {
      failures.push(`${m[1]}: no address constant ${site}`);
      continue;
    }
    const now = [...pe.image.subarray(c.rva, c.rva + bytes.length)];
    const same = bytes.every((b, i) => b === now[i]);
    out.guards.push(`${m[1]} at ${hex(BASE + c.rva)}: ${same ? 'matches' : 'DOES NOT MATCH'}`);
    if (!same) failures.push(`${m[1]} does not match the bytes at ${site} (${hex(BASE + c.rva)})`);
  }
}

// ---- boot-patch patterns --------------------------------------------------------
const execSections = pe.sections.filter((s) => s.exec);
for (const { file, text } of sources) {
  for (const m of text.matchAll(/pelite::pattern!\("([^"]+)"\)/g)) {
    const atoms = m[1].trim().split(/\s+/).map((t) => (t === '?' ? -1 : parseInt(t, 16)));
    let hits = 0;
    let first = null;
    for (const s of execSections) {
      const end = s.rva + s.size - atoms.length;
      for (let at = s.rva; at <= end && hits < 3; at++) {
        if (atoms[0] >= 0 && pe.image[at] !== atoms[0]) continue;
        let ok = true;
        for (let i = 1; i < atoms.length; i++)
          if (atoms[i] >= 0 && pe.image[at + i] !== atoms[i]) {
            ok = false;
            break;
          }
        if (ok) {
          hits++;
          if (first === null) first = at;
        }
      }
    }
    const line = text.slice(0, m.index).split('\n').length;
    out.patterns.push(`${file}:${line}: ${hits === 1 ? 'one match at ' + hex(BASE + first) : hits === 0 ? 'NO MATCH' : 'AMBIGUOUS (2+ matches)'}`);
    if (hits !== 1) failures.push(`${file}:${line}: pattern matches ${hits === 0 ? 'nowhere' : 'more than once'}`);
  }
}

// ---- import slots read by offset ---------------------------------------------------
const WANT = { ctxinit_ptr: 'SteamInternal_ContextInit', iata4: 'SteamInternal_ContextInit' };
for (const { file, text } of sources) {
  for (const m of text.matchAll(/let (\w+) = \(\(exe_base \+ (0x[0-9a-fA-F]{6,7})\) as \*const usize\)/g)) {
    const rva = norm(m[2]);
    const name = imports.get(rva) || 'NOT AN IMPORT SLOT';
    out.imports.push(`${file}: ${m[1]} reads ${hex(BASE + rva)} = ${name}`);
    if (!imports.has(rva)) failures.push(`${m[1]}: ${hex(BASE + rva)} is not an import slot`);
    if (WANT[m[1]] && !name.endsWith('!' + WANT[m[1]])) failures.push(`${m[1]}: expected ${WANT[m[1]]}, found ${name}`);
  }
}

// ---- absolute game addresses used as pointers ---------------------------------------------
// The game is ASLR-relocated, so `0x14xxxxxxx as *const T` points at nothing: every address must be an
// offset added to the live image base. (Fork, 2026-12-01: two such reads crashed the host in the
// join experiment; they also escaped the constant scan above, having no name.)
out.absolute = [];
for (const { file, text } of sources) {
  // Strip line comments, then string literals within one line (a stray quote must not eat code).
  const code = text.replace(/\/\/.*$/gm, '').replace(/"(?:[^"\\\n]|\\.)*"/g, '""');
  for (const m of code.matchAll(/\b0x1_?4(?:_?[0-9a-fA-F]){7}(?:usize|u64)?\s+as\s+\*(?:const|mut)\b/g)) {
    const line = code.slice(0, m.index).split('\n').length;
    out.absolute.push(`${file}:${line}: ${m[0]}`);
    failures.push(`${file}:${line}: absolute game address used as a pointer (add it to the image base instead)`);
  }
}

// ---- leftovers from the old version ---------------------------------------------------
if (verifyFile) {
  const rows = JSON.parse(fs.readFileSync(verifyFile, 'utf8')).rows;
  const news = new Set(rows.filter((r) => r.new).map((r) => parseInt(r.new, 16)));
  const olds = new Map(rows.map((r) => [parseInt(r.old, 16), r]));
  const seen = new Map();
  for (const { file, text } of sources) {
    for (const m of text.matchAll(/0x1_?4(?:_?[0-9a-fA-F]){7}(?![0-9a-fA-F])/g)) {
      const a = norm(m[0]);
      if (a === BASE || news.has(a)) continue;
      const key = hex(a);
      if (!seen.has(key)) seen.set(key, { why: olds.has(a) ? `old-version address (${olds.get(a).verdict})` : 'not in the map', where: file });
    }
  }
  out.leftovers = [...seen].map(([a, v]) => `${a}: ${v.why} in ${v.where}`);
}

out.failures = failures;
console.log(JSON.stringify(out, null, 1));
process.exit(failures.length ? 1 : 0);
