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

// ---- vtable slots ------------------------------------------------------------------
// A hook on a condition's test found through its RTTI vtable: the slot must still hold the hooked function (boss_start
// checks the same slot at install). docs/plans/2026-12-07c/03-boss-starts-for-either-player.md, PORT item 128.
const VTABLE_SLOTS = [
  { vtable: 'REGION_SIDE_VTABLE_OFFSET', slot: 1, target: 'REGION_SIDE_TEST_OFFSET' },
  // One parry verdict (docs/plans/2026-12-08/05-one-parry-verdict.md, PORT item 147): the parry test is slot 9 of the
  // plain, enemy and player damage modules (parry_sole hooks it once); the apply calls the enemy module's slot 7, the
  // hit function (combat_watch's hook sits on its bytes, so the slot is what parry_sole checks at run time).
  { vtable: 'CHR_DAMAGE_VTABLE_OFFSET', slot: 9, target: 'SLOT9_OFFSET' },
  { vtable: 'ENEMY_DAMAGE_VTABLE_OFFSET', slot: 9, target: 'SLOT9_OFFSET' },
  { vtable: 'PLAYER_DAMAGE_VTABLE_OFFSET', slot: 9, target: 'SLOT9_OFFSET' },
  { vtable: 'ENEMY_DAMAGE_VTABLE_OFFSET', slot: 7, target: 'APPLY_HIT_FN_OFFSET' },
  // docs/plans/2026-12-28/01 (PORT item 186): the network heap's two size questions send_budget asks (free bytes, largest
  // free block) are slots 5 and 6 of its allocator's class.
  { vtable: 'NETWORK_HEAP_VTABLE_OFFSET', slot: 5, target: 'HEAP_FREE_OFFSET' },
  { vtable: 'NETWORK_HEAP_VTABLE_OFFSET', slot: 6, target: 'HEAP_LARGEST_OFFSET' },
  // docs/plans/2026-12-28/05 (PORT item 190): the dead, HP and HP rate conditions' tests (the two HP tests begin with the
  // same bytes: the slot tells them apart).
  { vtable: 'DEAD_TEST_VTABLE_OFFSET', slot: 1, target: 'DEAD_TEST_OFFSET' },
  { vtable: 'HP_TEST_VTABLE_OFFSET', slot: 1, target: 'HP_TEST_OFFSET' },
  { vtable: 'HP_RATE_TEST_VTABLE_OFFSET', slot: 1, target: 'HP_RATE_TEST_OFFSET' },
  // docs/plans/2026-12-28/15 (PORT item 198): the index a condition keeps of its instruction comes from the script event's
  // slot 10 (hand_waits.rs).
  { vtable: 'EMK_EVENT_VTABLE_OFFSET', slot: 10, target: 'EVENT_INDEX_OFFSET' },
];
out.vtableSlots = [];
for (const v of VTABLE_SLOTS) {
  const vt = consts.get(v.vtable);
  const target = consts.get(v.target);
  if (!vt || !target) {
    out.vtableSlots.push(`${v.vtable} slot ${v.slot}: missing constant`);
    failures.push(`vtable slot ${v.vtable}[${v.slot}]: missing constant (${v.vtable}, ${v.target})`);
    continue;
  }
  const slots = pe.slots(vt.rva, v.slot + 1);
  const ok = slots[v.slot] === target.rva;
  out.vtableSlots.push(`${v.vtable} slot ${v.slot} at ${hex(BASE + vt.rva)}: ${ok ? 'matches' : 'DOES NOT MATCH'} (${hex(BASE + target.rva)})`);
  if (!ok) failures.push(`${v.vtable} slot ${v.slot} is not ${v.target} (${hex(BASE + target.rva)})`);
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
  { hook: 'party_view: the region test now', file: 'party_view.rs', site: 'REGION_NOW_OFFSET' },
  // Register arguments only (rcx, rdx, r8), reached through the conditions' vtables: no direct caller is expected; listed so
  // one that ever appears with a stack argument fails here (plan 2026-12-28/05).
  { hook: 'party_view: the dead test', file: 'party_view.rs', site: 'DEAD_TEST_OFFSET' },
  { hook: 'party_view: the HP test', file: 'party_view.rs', site: 'HP_TEST_OFFSET' },
  { hook: 'party_view: the HP rate test', file: 'party_view.rs', site: 'HP_RATE_TEST_OFFSET' },
  { hook: 'sign_watch: the NPC sign add', file: 'sign_watch.rs', site: 'SIGN_ADD_OFFSET' },
  // Register arguments only (rcx, edx, xmm2): listed so a caller that ever passes a stack argument fails here (spec
  // 2026-12-07c/07, PORT item 132).
  { hook: 'talk_sync: talk command 129 (dismiss)', file: 'talk_sync.rs', site: 'MELINA_DISMISS_OFFSET' },
  { hook: 'sign_watch: the sign context', file: 'sign_watch.rs', site: 'SIGN_CONTEXT_OFFSET' },
  // Register arguments only (rcx, rdx, r8): reached through the damage modules' vtables, so no direct caller is expected;
  // listed so one that ever appears with a stack argument fails here (plan 2026-12-08/05).
  { hook: 'parry_sole: enemy slot 9 (parry test)', file: 'parry_sole.rs', site: 'SLOT9_OFFSET' },
  // Register arguments only (rcx, edx; spec 2026-12-28/14, PORT item 200).
  { hook: "guest_body: a player's team", file: 'guest_body.rs', site: 'ROLE_TEAM_OFFSET' },
  // Register arguments only (rcx, rdx, r8; r9 forwarded inert; spec 2026-12-08/08, PORT item 150): the Melina placement's
  // returning hook.
  { hook: 'melina_mirror: grace talk character placement', file: 'melina_mirror.rs', site: 'MELINA_PLACE_OFFSET' },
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
  // A guest's Roundtable trip (spec 2026-12-07c/07, PORT item 132): the WarpPlayer entry's call of the warp core, whose
  // return address the warp-core hooks see.
  { name: 'TRIP_CORE_RET_RVA', target: 'WARP_CORE_OFFSET', fn: 'TRIP_WARP_OFFSET' },
  // docs/plans/2026-12-07/03-fast-enemy-sync.md: the 0x04 sender's call of the timer check (enemy_sync answers "due"
  // only for it), and the enemy copy's record apply called from its manipulator's update (partner_motion's floor).
  { name: 'SENDER_RETURN_OFFSET', target: 'TIMER_OFFSET', fn: 'SENDER_FN_OFFSET' },
  { name: 'ENEMY_APPLY_RETURN_OFFSET', target: 'ENEMY_APPLY_OFFSET', fn: 'ENEMY_UPDATE_OFFSET' },
  // docs/plans/2026-12-08/05-one-parry-verdict.md: the ChrNetwork task's every-frame call of the 0x0F receive (the apply
  // point's hook is at the receive's entry).
  { name: 'RECEIVE_TASK_RETURN_OFFSET', target: 'RECEIVE_OFFSET', fn: 'RECEIVE_TASK_OFFSET' },
  // docs/plans/2026-12-08/12-only-the-grace-menu-passes-time.md (PORT item 154): solo_feel tells a guest's time set by
  // the thunk's call of the set, the thunk's three callers (the time controller's ApplyTime step, the event script's
  // immediate set, FieldArea's world-ready check), and the talk executor's call of the controller's request (the grace
  // menu's pass time).
  { name: 'PASS_TIME_THUNK_RETURN_OFFSET', target: 'SET_TIME_OFFSET', fn: 'PASS_TIME_THUNK_OFFSET' },
  { name: 'PASS_TIME_APPLY_RETURN_OFFSET', target: 'PASS_TIME_THUNK_OFFSET', fn: 'PASS_TIME_APPLY_STEP_OFFSET' },
  { name: 'PASS_TIME_SCRIPT_RETURN_OFFSET', target: 'PASS_TIME_THUNK_OFFSET', fn: 'PASS_TIME_SCRIPT_FN_OFFSET' },
  { name: 'PASS_TIME_READY_RETURN_OFFSET', target: 'PASS_TIME_THUNK_OFFSET', fn: 'PASS_TIME_READY_FN_OFFSET' },
  { name: 'PASS_TIME_MENU_RETURN_OFFSET', target: 'PASS_TIME_REQUEST_OFFSET', fn: 'PASS_TIME_TALK_FN_OFFSET' },
  // Review of PORT item 157: crit_coop names a hit's path by the damage apply's return address; the 0x0F receive's call
  // of the apply is the one network path.
  { name: 'CRIT_NETWORK_RETURN_OFFSET', target: 'CRIT_APPLY_OFFSET', fn: 'RECEIVE_OFFSET' },
  // Spec 2026-12-09/03 (PORT item 160): the 0x4E reader's one call of its element check (the probe names other callers).
  { name: 'SHARE_BLOCK_CHECK_RETURN_OFFSET', target: 'SHARE_BLOCK_CHECK_OFFSET', fn: 'SHARE_READER_OFFSET' },
  // Spec 2026-12-09/05 (PORT item 162): crit_coop's invincibility hook acts only for the hit test's normal-hit call of
  // the may-hit (its return address at rsp + 0x78 in the hook).
  { name: 'CRIT_MAYHIT_NORMAL_RETURN_OFFSET', target: 'CRIT_MAYHIT_OFFSET', fn: 'CRIT_HIT_TEST_OFFSET' },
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
// combat_watch tells the hit function's caller by the return address (docs/plans/2026-12-07/01-combat-probes.md, PORT
// item 137): each charted return address must follow the 3-byte virtual call of slot 7 (through the vtable at +0x38), inside a
// function, with none of its bytes on a relocated address.
const VCALL_SITES = [...consts.keys()].filter((n) => n.startsWith('HIT_SITE_RVAS['));
if (VCALL_SITES.length === 0) failures.push('call site HIT_SITE_RVAS: missing constant');
for (const name of VCALL_SITES) {
  const ret = consts.get(name);
  const at = ret.rva - 3;
  const isCall = pe.image[at] === 0xff && pe.image[at + 1] === 0x50 && pe.image[at + 2] === 0x38;
  const inside = !!pe.functionAt(at);
  const slot = relocatedIn([0, 1, 2].map((i) => at + i));
  const ok = isCall && inside && slot === -1;
  out.callSites.push(`${name} at ${hex(BASE + ret.rva)}: ${ok ? 'matches' : 'DOES NOT MATCH'} (a virtual call of slot 7)`);
  if (!isCall) failures.push(`${name}: the bytes before ${hex(BASE + ret.rva)} are not a virtual call of slot 7`);
  if (!inside) failures.push(`${name}: ${hex(BASE + ret.rva)} is not inside a function`);
  if (slot !== -1) failures.push(`${name}: the call before ${hex(BASE + ret.rva)} covers a relocated address at ${hex(BASE + slot)}`);
}

// ---- KickMember return sites (docs/plans/2026-12-08/02, PORT item 144) ------------------------------------------
// session_probe's KickMember probe names the kicking branch by its return address: each must follow the network
// manager's call of its slot 4 (`call qword [r10+0x20]`, 4 bytes) inside a function.
const KICK_SITES = [...consts.keys()].filter((n) => n.startsWith('KICK_RETURN_RVAS['));
if (KICK_SITES.length !== 5) failures.push(`call site KICK_RETURN_RVAS: ${KICK_SITES.length} constants, expected 5`);
for (const name of KICK_SITES) {
  const ret = consts.get(name);
  const at = ret.rva - 4;
  const isCall = pe.image[at] === 0x41 && pe.image[at + 1] === 0xff && pe.image[at + 2] === 0x52 && pe.image[at + 3] === 0x20;
  const inside = !!pe.functionAt(at);
  const slot = relocatedIn([0, 1, 2, 3].map((i) => at + i));
  const ok = isCall && inside && slot === -1;
  out.callSites.push(`${name} at ${hex(BASE + ret.rva)}: ${ok ? 'matches' : 'DOES NOT MATCH'} (a virtual call of slot 4)`);
  if (!isCall) failures.push(`${name}: the bytes before ${hex(BASE + ret.rva)} are not a virtual call of slot 4`);
  if (!inside) failures.push(`${name}: ${hex(BASE + ret.rva)} is not inside a function`);
  if (slot !== -1) failures.push(`${name}: the call before ${hex(BASE + ret.rva)} covers a relocated address at ${hex(BASE + slot)}`);
}

// parry_sole tells the parry block's call of the parry test from the force-parry block's by the return address
// (docs/plans/2026-12-08/05-one-parry-verdict.md, PORT item 147): each must follow the 3-byte virtual call of slot 9
// (through the vtable at +0x48), inside the same function as the slot-7 sites, with none of its bytes relocated.
{
  const names = [...consts.keys()].filter((n) => n.startsWith('PARRY_TEST_SITE_RVAS['));
  if (names.length !== 2) failures.push('call site PARRY_TEST_SITE_RVAS: expected 2 constants');
  const hitFn = consts.get('HIT_SITE_RVAS[0]') && pe.functionAt(consts.get('HIT_SITE_RVAS[0]').rva - 3);
  for (const name of names) {
    const ret = consts.get(name);
    const at = ret.rva - 3;
    const isCall = pe.image[at] === 0xff && pe.image[at + 1] === 0x50 && pe.image[at + 2] === 0x48;
    const f = pe.functionAt(at);
    const inside = !!f && !!hitFn && f.begin === hitFn.begin;
    const slot = relocatedIn([0, 1, 2].map((i) => at + i));
    const ok = isCall && inside && slot === -1;
    out.callSites.push(`${name} at ${hex(BASE + ret.rva)}: ${ok ? 'matches' : 'DOES NOT MATCH'} (a virtual call of slot 9 in the hit test)`);
    if (!isCall) failures.push(`${name}: the bytes before ${hex(BASE + ret.rva)} are not a virtual call of slot 9`);
    if (!inside) failures.push(`${name}: ${hex(BASE + ret.rva)} is not inside the hit test (the function of HIT_SITE_RVAS[0])`);
    if (slot !== -1) failures.push(`${name}: the call before ${hex(BASE + ret.rva)} covers a relocated address at ${hex(BASE + slot)}`);
  }
}

// ---- session-request landmarks (docs/plans/2026-12-07c/01, PORT item 126) ------------------------------
// The standup manager's session-request callback (`manager+0x40`) is called by the request handler and the admit path;
// the game's P2P dispatcher (register, walk, getter of its global) holds the manager's slot. Each landmark must be in the
// sources as a byte guard (checked above like every guard), and the getter's rel32 must name the dispatcher global.
const SESSION_REQUEST_GUARDS = [
  'CONN_CREATOR_PROLOGUE',
  'SESSION_REQUEST_PROLOGUE',
  'SESSION_REQUEST_CALL_PROLOGUE',
  'HOST_ADMIT_PROLOGUE',
  'ADMIT_RESOLVE_CALL_PROLOGUE',
  'P2P_REGISTER_PROLOGUE',
  'P2P_DISPATCH_PROLOGUE',
  'P2P_DISPATCHER_GET_PROLOGUE',
];
out.sessionRequest = [];
for (const g of SESSION_REQUEST_GUARDS) {
  const line = out.guards.find((l) => l.startsWith(g + ' at '));
  if (!line) failures.push(`session request: ${g} is missing from the sources`);
  else out.sessionRequest.push(line);
}
{
  const getter = consts.get('P2P_DISPATCHER_GET_OFFSET');
  const global = consts.get('P2P_DISPATCHER_GLOBAL_OFFSET');
  if (!getter || !global) {
    failures.push('session request: P2P_DISPATCHER_GET_OFFSET or P2P_DISPATCHER_GLOBAL_OFFSET is missing');
  } else {
    const at = getter.rva;
    const isLoad = pe.image[at] === 0x48 && pe.image[at + 1] === 0x8b && pe.image[at + 2] === 0x05;
    const target = at + 7 + pe.image.readInt32LE(at + 3);
    const ok = isLoad && target === global.rva;
    out.sessionRequest.push(`P2P_DISPATCHER_GET_OFFSET reads ${hex(BASE + target)}: ${ok ? 'the dispatcher global' : 'NOT the dispatcher global'}`);
    if (!ok) failures.push(`session request: the getter at ${hex(BASE + at)} does not read P2P_DISPATCHER_GLOBAL_OFFSET (${hex(BASE + global.rva)})`);
  }
}

// ---- static reads (docs/plans/2026-12-08/09-the-games-own-banners.md, PORT item 151) ------------------------------
// game_banner checks three statics before it calls the game's banner request and place-name popup (CSMenuMan, CSFeMan,
// the param repository) and reads the request slot through CSFeMan. A static is only 'data' to the kind check above, so
// each must be the one the called code reads: a `mov rcx, [rip+x]` (48 8B 0D) at the charted read site naming it, and a
// charted E8 call naming its callee. game_banner checks the same bytes at install and turns its calls off otherwise.
const STATIC_READS = [
  { read: 'BANNER_FE_MAN_READ_OFFSET', global: 'BANNER_FE_MAN_OFFSET' },
  { read: 'BANNER_LOOKUP_PARAMS_READ_OFFSET', global: 'BANNER_PARAMS_OFFSET' },
  { read: 'BANNER_LUA_MENU_MAN_READ_OFFSET', global: 'BANNER_MENU_MAN_OFFSET' },
  { read: 'BANNER_POPUP_FE_MAN_READ_OFFSET', global: 'BANNER_FE_MAN_OFFSET' },
  { read: 'BANNER_POPUP_PARAMS_READ_OFFSET', global: 'BANNER_PARAMS_OFFSET' },
  // docs/plans/2026-12-28/01 (PORT item 186): the network set-up's read of the heap it hands to the network library
  // (a `mov rax, [rip+x]`).
  { read: 'NETWORK_HEAP_READ_OFFSET', global: 'NETWORK_HEAP_OFFSET', modrm: 0x05 },
];
const STATIC_CALLS = [
  { call: 'BANNER_LOOKUP_CALL_OFFSET', target: 'BANNER_ROW_LOOKUP_OFFSET', inside: 'BANNER_REQUEST_OFFSET' },
  { call: 'BANNER_POPUP_LOOKUP_CALL_OFFSET', target: 'BANNER_POPUP_LOOKUP_OFFSET', inside: 'BANNER_NAME_POPUP_OFFSET' },
];
// Each read site sits in the function the matching call reaches (or the called function itself).
const STATIC_READ_FN = {
  BANNER_FE_MAN_READ_OFFSET: 'BANNER_REQUEST_OFFSET',
  BANNER_LOOKUP_PARAMS_READ_OFFSET: 'BANNER_ROW_LOOKUP_OFFSET',
  BANNER_POPUP_FE_MAN_READ_OFFSET: 'BANNER_NAME_POPUP_OFFSET',
  BANNER_POPUP_PARAMS_READ_OFFSET: 'BANNER_POPUP_LOOKUP_OFFSET',
};
out.staticReads = [];
for (const r of STATIC_READS) {
  const read = consts.get(r.read);
  const global = consts.get(r.global);
  if (!read || !global) {
    failures.push(`static read ${r.read}: missing constant (${r.read} or ${r.global})`);
    continue;
  }
  const at = read.rva;
  const isLoad = pe.image[at] === 0x48 && pe.image[at + 1] === 0x8b && pe.image[at + 2] === (r.modrm || 0x0d);
  const target = at + 7 + pe.image.readInt32LE(at + 3);
  const owner = STATIC_READ_FN[r.read] ? consts.get(STATIC_READ_FN[r.read]) : null;
  const fnAt = pe.functionAt(at);
  const inside = !!fnAt && (!owner || fnAt.begin === owner.rva);
  const slot = relocatedIn([0, 1, 2, 3, 4, 5, 6].map((i) => at + i));
  const ok = isLoad && target === global.rva && inside && slot === -1;
  out.staticReads.push(`${r.read} at ${hex(BASE + at)} reads ${hex(BASE + target)}: ${ok ? r.global : 'NOT ' + r.global}`);
  if (!ok) failures.push(`static read ${r.read} at ${hex(BASE + at)} is not a load of ${r.global} (${hex(BASE + global.rva)}) inside a function`);
}
for (const c of STATIC_CALLS) {
  const call = consts.get(c.call);
  const target = consts.get(c.target);
  const fn = consts.get(c.inside);
  if (!call || !target || !fn) {
    failures.push(`static call ${c.call}: missing constant`);
    continue;
  }
  const at = call.rva;
  const isCall = pe.image[at] === 0xe8 && at + 5 + pe.image.readInt32LE(at + 1) === target.rva;
  const f = pe.functionAt(at);
  const inside = !!f && f.begin === fn.rva;
  const slot = relocatedIn([0, 1, 2, 3, 4].map((i) => at + i));
  const ok = isCall && inside && slot === -1 && pe.isFunctionStart(target.rva);
  out.staticReads.push(`${c.call} at ${hex(BASE + at)}: ${ok ? 'a call of ' + c.target : 'NOT a call of ' + c.target} inside ${c.inside}`);
  if (!ok) failures.push(`static call ${c.call} at ${hex(BASE + at)} is not a call of ${c.target} (${hex(BASE + target.rva)}) inside ${c.inside}`);
}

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
