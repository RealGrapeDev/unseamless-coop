'use strict';
// Port tooling: checks the Rust sources AS THEY ARE against a game executable.
// Run it after a port, and again after any game update, before trusting a build:
//   1. every `*_PROLOGUE` byte guard must match the bytes at its address constant,
//      and none of its bytes may lie on an address the loader relocates;
//   2. every boot-patch pattern (`pelite::pattern!`) must match exactly once, with
//      no fixed byte on a relocated address (the scan here reads the file, the mod
//      scans the loaded image: such a byte matches here and never in a game);
//   3. every named address constant must point at the right kind of thing
//      (code / a named RTTI vtable / data), and the Steam import slots the code
//      reads by offset must carry the expected import names;
//   4. (with a verify map) no address of the old game version is left in code.
//   5. every direct caller of a listed forwarding `Retn` hook target passes no more arguments than
//      the hook forwards (hook.rs RETN_ARITY): `arity ok`, or `arity: {hook} forwards {n}, caller {rva} passes {m}`.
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
// The 8-byte slots the loader rewrites when the game is not at its preferred base (it never is: ASLR).
out.relocations = pe.relocs().length;
// The relocated slot under any of the listed image offsets, or -1.
const relocatedIn = (rvas) => {
  for (const rva of rvas) {
    const slot = pe.relocatedAt(rva);
    if (slot !== -1) return slot;
  }
  return -1;
};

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
    const slot = relocatedIn(bytes.map((_, i) => c.rva + i));
    if (slot !== -1)
      failures.push(`${m[1]} covers a relocated address at ${hex(BASE + slot)}: those bytes change when the game loads at another base`);
  }
}

// ---- boot-patch patterns --------------------------------------------------------
const execSections = pe.sections.filter((s) => s.exec);
const parsePattern = (text) => text.trim().split(/\s+/).map((t) => (t === '?' ? -1 : parseInt(t, 16)));
// Matches of a pattern in the executable sections of the file: { hits (counted up to 3), first }.
function scanPattern(atoms) {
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
  return { hits, first };
}
// The relocated slot under a fixed (non-wildcard) byte of a pattern matched at `at`, or -1.
const relocatedUnder = (atoms, at) => relocatedIn(atoms.map((a, i) => (a >= 0 ? at + i : -1)).filter((rva) => rva >= 0));
for (const { file, text } of sources) {
  for (const m of text.matchAll(/pelite::pattern!\("([^"]+)"\)/g)) {
    const atoms = parsePattern(m[1]);
    const { hits, first } = scanPattern(atoms);
    const line = text.slice(0, m.index).split('\n').length;
    out.patterns.push(`${file}:${line}: ${hits === 1 ? 'one match at ' + hex(BASE + first) : hits === 0 ? 'NO MATCH' : 'AMBIGUOUS (2+ matches)'}`);
    if (hits !== 1) failures.push(`${file}:${line}: pattern matches ${hits === 0 ? 'nowhere' : 'more than once'}`);
    else {
      const slot = relocatedUnder(atoms, first);
      if (slot !== -1) failures.push(`${file}:${line}: pattern has a fixed byte on a relocated address at ${hex(BASE + slot)}; make it a wildcard`);
    }
  }
}

// ---- arity of the forwarding `Retn` hooks --------------------------------------------
// A `Retn` hook calls the original itself: it must pass every argument the game passes (builds 13-21's region hook
// passed 5 of 7 and every boss fog prompt died). For each target below: every direct E8 caller in the executable, the
// outgoing stack slots it stores ([rsp+0x20] = argument 5, +0x28 = 6, ...) after the call before it (at most 0x60
// bytes back); a caller passes 4 + the highest slot stored. Fails when a caller passes more than the hook forwards
// (its row in hook.rs RETN_ARITY). The store scan reads bytes, not instructions (a store-looking run inside another
// instruction can only make a caller fail, never pass); it was compared with a disassembly of every caller of the four
// targets (PORT item 107). docs/plans/2026-12-06/01-boss-fog-prompts.md.
const ARITY_TARGETS = [
  { hook: 'door_watch: the action-button region', file: 'door_watch.rs', site: 'REGION_OFFSET' },
  { hook: 'flag_sync: event flag setter', file: 'flag_sync.rs', site: 'SET_FLAG_OFFSET' },
  { hook: 'coop_messages: co-op message queue (row)', file: 'coop_messages.rs', site: 'QUEUE_OFFSET' },
  { hook: 'net_trace: the per-member read', file: 'net_trace.rs', site: 'READ_OFFSET' },
  { hook: 'sign_watch: the NPC sign add', file: 'sign_watch.rs', site: 'SIGN_ADD_OFFSET' },
];
// The store to an outgoing stack slot [rsp+d] (d = 0x20..0x58) that starts at `at`: { slots (a 16-byte store covers
// two), len }, or null. Encodings: mov r/m,r (88/89), mov r/m,imm (C6/C7 /0), movss/movsd (F3/F2 0F 11), movups/movaps
// (0F 11/0F 29, 66-prefixed too), movq (66 0F D6), each with an optional REX, modrm mod=01 rm=100 and SIB 0x24 (base
// rsp, no index), disp8.
function stackStore(img, at) {
  let i = at;
  let prefix = null;
  if (img[i] === 0x66 || img[i] === 0xf2 || img[i] === 0xf3) prefix = img[i++];
  if ((img[i] & 0xf0) === 0x40) i++;
  let wide = false;
  let ok = false;
  let imm = 0;
  if (img[i] === 0x0f) {
    const op = img[i + 1];
    if ((prefix === 0xf3 || prefix === 0xf2) && op === 0x11) ok = true;
    else if ((prefix === null || prefix === 0x66) && (op === 0x11 || op === 0x29)) ok = wide = true;
    else if (prefix === 0x66 && op === 0xd6) ok = true;
    i += 2;
  } else if (prefix !== 0xf2 && prefix !== 0xf3) {
    const op = img[i];
    if (op === 0x88 || op === 0x89) ok = true;
    else if (op === 0xc6) ok = !!(imm = 1);
    else if (op === 0xc7) ok = !!(imm = prefix === 0x66 ? 2 : 4);
    i += 1;
  }
  if (!ok) return null;
  const modrm = img[i];
  if ((modrm & 0xc7) !== 0x44 || (imm && (modrm & 0x38) !== 0) || img[i + 1] !== 0x24) return null;
  const d = img[i + 2];
  if (d < 0x20 || d > 0x58 || d % 8 !== 0) return null;
  return { slots: wide ? [d, d + 8] : [d], len: i + 3 + imm - at };
}
// The arguments one direct caller passes (4 + the highest outgoing stack slot stored before the call). The window: at
// most 0x60 bytes back, inside the caller's function, after its last stack allocation (48 83 EC / 48 81 EC: what is
// stored before it is the caller's own home space) and after the last E8 call into code before this one.
function callerArgs(callAt) {
  const fn = pe.functionAt(callAt);
  let from = Math.max(fn ? fn.begin : callAt - 0x60, callAt - 0x60);
  for (let at = from; at + 5 <= callAt; at++) {
    const img = pe.image;
    if (img[at] === 0xe8 && pe.isCode(at + 5 + img.readInt32LE(at + 1))) from = Math.max(from, at + 5);
    if (img[at] === 0x48 && (img[at + 1] === 0x83 || img[at + 1] === 0x81) && img[at + 2] === 0xec) from = Math.max(from, at + 3);
  }
  const slots = new Set();
  for (let at = from; at < callAt; at++) {
    const store = stackStore(pe.image, at);
    if (!store) continue;
    for (const d of store.slots) slots.add(d);
    at += store.len - 1;
  }
  const top = slots.size ? Math.max(...slots) : -1;
  return { args: top < 0 ? 4 : 4 + (top - 0x20) / 8 + 1, slots: [...slots].sort((a, b) => a - b) };
}
const hookText = (sources.find((s) => s.file.endsWith('/unseamless-coop/src/hook.rs')) || { text: '' }).text;
const arityBlock = (hookText.match(/const RETN_ARITY: &\[\(&str, usize, usize\)\] = &\[([\s\S]*?)\n\];/) || [null, ''])[1];
const arity = new Map([...arityBlock.matchAll(/\("([^"]+)", (\d+), (\d+)\)/g)].map((m) => [m[1], { forwarded: +m[2], passed: +m[3] }]));
out.arity = [];
const arityTargets = [];
for (const t of ARITY_TARGETS) {
  const row = arity.get(t.hook);
  const src = sources.find((s) => s.file.endsWith('/' + t.file));
  const m = src && src.text.match(new RegExp(`const ${t.site}: usize = (0x[0-9a-fA-F_]+) - 0x1_4000_0000;`));
  if (!row || !m) {
    const why = !row ? 'no row in hook.rs RETN_ARITY' : `no constant ${t.site} in ${t.file}`;
    out.arity.push(`arity: ${t.hook}: ${why}`);
    failures.push(`arity: ${t.hook}: ${why}`);
    continue;
  }
  arityTargets.push({ ...t, ...row, target: norm(m[1]) - BASE, callers: [] });
}
// One pass over the code for every target's direct callers.
const byTarget = new Map(arityTargets.map((t) => [t.target, t]));
for (const s of execSections)
  for (let at = s.rva; at + 5 <= s.rva + s.size; at++) {
    if (pe.image[at] !== 0xe8) continue;
    const t = byTarget.get(at + 5 + pe.image.readInt32LE(at + 1));
    if (t) t.callers.push(at);
  }
for (const t of arityTargets) {
  let most = 0;
  for (const at of t.callers) {
    const { args } = callerArgs(at);
    most = Math.max(most, args);
    if (args > t.forwarded) {
      out.arity.push(`arity: ${t.hook} forwards ${t.forwarded}, caller ${hex(BASE + at)} passes ${args}`);
      failures.push(`arity: ${t.hook} forwards ${t.forwarded}, caller ${hex(BASE + at)} passes ${args}`);
    }
  }
  out.arity.push(`${t.hook} at ${hex(BASE + t.target)}: forwards ${t.forwarded}; ${t.callers.length} direct callers, the most passed ${t.callers.length ? most : 'n/a'}`);
}
if (!out.arity.some((l) => l.startsWith('arity:'))) out.arity.push('arity ok');

// ---- charted call sites --------------------------------------------------------------
// A hook that tells its caller by the return address (solo_rules' go-home gate: a death restart's call from the host's
// death kick or the phantom death go-home; the boss-clear handler's call stays a living player's) needs each charted
// return address to follow an E8 call of the hooked function, inside the charted function (its entry from the exception
// table), with none of the five bytes on a relocated address. docs/plans/2026-12-07b/03-death-restart-never-skipped.md,
// PORT item 122.
const CALL_SITES = [
  { name: 'DEATH_SITE_RVAS[0]', target: 'GO_HOME_WRAPPER_RVA', fn: 'DEATH_SITE_FN_RVAS[0]' },
  { name: 'DEATH_SITE_RVAS[1]', target: 'GO_HOME_WRAPPER_RVA', fn: 'DEATH_SITE_FN_RVAS[1]' },
  { name: 'BOSS_CLEAR_RET_RVA', target: 'GO_HOME_WRAPPER_RVA', fn: null },
];
out.callSites = [];
for (const s of CALL_SITES) {
  const ret = consts.get(s.name);
  const target = consts.get(s.target);
  const fnc = s.fn ? consts.get(s.fn) : null;
  if (!ret || !target || (s.fn && !fnc)) {
    out.callSites.push(`${s.name}: missing constant`);
    failures.push(`call site ${s.name}: missing constant (${s.target}${s.fn ? ', ' + s.fn : ''})`);
    continue;
  }
  const at = ret.rva - 5;
  const isCall = pe.image[at] === 0xe8 && at + 5 + pe.image.readInt32LE(at + 1) === target.rva;
  const f = pe.functionAt(at);
  const inside = !fnc || (!!f && f.begin === fnc.rva && pe.isFunctionStart(fnc.rva));
  const slot = relocatedIn([0, 1, 2, 3, 4].map((i) => at + i));
  const ok = isCall && inside && slot === -1;
  out.callSites.push(
    `${s.name} at ${hex(BASE + ret.rva)}: ${ok ? 'matches' : 'DOES NOT MATCH'} (a call of ${hex(BASE + target.rva)}${fnc ? ' inside ' + hex(BASE + fnc.rva) : ''})`,
  );
  if (!isCall) failures.push(`${s.name}: the bytes before ${hex(BASE + ret.rva)} are not a call of ${hex(BASE + target.rva)}`);
  if (!inside) failures.push(`${s.name}: ${hex(BASE + ret.rva)} is not inside the function at ${hex(BASE + fnc.rva)}`);
  if (slot !== -1) failures.push(`${s.name}: the call before ${hex(BASE + ret.rva)} covers a relocated address at ${hex(BASE + slot)}`);
}
// The wrapper the death sites call is the one solo_rules hooks.
const wrapper = consts.get('GO_HOME_WRAPPER_RVA');
const hooked = consts.get('GO_HOME_OFFSET');
if (wrapper && hooked && wrapper.rva !== hooked.rva) failures.push('GO_HOME_WRAPPER_RVA differs from solo_rules GO_HOME_OFFSET');

// ---- retired landmarks (informational, never a failure) ------------------------------
// A landmark that was removed from the sources because it never matched in a running game: this
// shows the cause without a game run.
const RETIRED = [{ name: 'areas: +0x2F getter', pattern: '01 00 00 00 80 79 2F 00 0F 95 C0 C3 C1 C5' }];
out.retired = RETIRED.map(({ name, pattern }) => {
  const atoms = parsePattern(pattern);
  const { hits, first } = scanPattern(atoms);
  const where = hits === 1 ? 'one match at ' + hex(BASE + first) : hits === 0 ? 'no match' : '2+ matches';
  const relocated = hits > 0 && relocatedUnder(atoms, first) !== -1;
  return `retired '${name}': ${where}, fixed bytes on a relocated address: ${relocated ? 'yes' : 'no'}`;
});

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
