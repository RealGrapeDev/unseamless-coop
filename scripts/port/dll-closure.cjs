'use strict';
// Port tooling: would a DLL load inside the game process? Windows resolves a
// DLL's imports, and the imports of every DLL that pulls in, by file NAME, and
// looks in the game folder before System32. A third-party proxy there
// (`version.dll`, `dxgi.dll`, ...) therefore answers for the real system DLL in
// every load in that process, and if it exports fewer functions than the real
// one, a load that needs a missing one fails with Windows error 127.
//
// This walks the import tables statically, as the loader would for a process
// whose executable sits in GAME_DIR, and lists every import no provider exports.
// Reads files only; prints names.
//
// usage: node scripts/port/dll-closure.cjs DLL GAME_DIR [SYSTEM_DIR]
const fs = require('fs');
const path = require('path');

const [dll, gameDir, systemDir = 'C:\\Windows\\System32'] = process.argv.slice(2);
if (!dll || !gameDir) {
  console.error('usage: node scripts/port/dll-closure.cjs DLL GAME_DIR [SYSTEM_DIR]');
  process.exit(2);
}

function load(file) {
  const raw = fs.readFileSync(file);
  const pe = raw.readUInt32LE(0x3c);
  const coff = pe + 4;
  const optional = coff + 20;
  const sections = [];
  const table = optional + raw.readUInt16LE(coff + 16);
  for (let i = 0; i < raw.readUInt16LE(coff + 2); i++) {
    const s = table + i * 40;
    sections.push({ rva: raw.readUInt32LE(s + 12), size: Math.max(raw.readUInt32LE(s + 8), raw.readUInt32LE(s + 16)), raw: raw.readUInt32LE(s + 20) });
  }
  const off = (rva) => {
    const s = sections.find((x) => rva >= x.rva && rva < x.rva + x.size);
    return s ? s.raw + (rva - s.rva) : null;
  };
  const cstr = (rva) => {
    const at = off(rva);
    if (at === null) return '';
    let end = at;
    while (raw[end]) end++;
    return raw.toString('latin1', at, end);
  };
  const dir = (i) => ({ rva: raw.readUInt32LE(optional + 112 + i * 8), size: raw.readUInt32LE(optional + 116 + i * 8) });
  return { raw, off, cstr, dir };
}

// Regular (load-time) imports only: delay-loaded ones are not resolved at load.
function imports(file) {
  const { raw, off, cstr, dir } = load(file);
  const out = new Map();
  const d = dir(1);
  if (!d.rva || off(d.rva) === null) return out;
  for (let at = off(d.rva); ; at += 20) {
    const nameRva = raw.readUInt32LE(at + 12);
    if (!nameRva) break;
    const lookup = raw.readUInt32LE(at) || raw.readUInt32LE(at + 16);
    const names = [];
    for (let t = off(lookup); t !== null; t += 8) {
      const e = raw.readBigUInt64LE(t);
      if (e === 0n) break;
      names.push(e >> 63n ? '#' + Number(e & 0xffffn) : cstr(Number(e & 0x7fffffffn) + 2));
    }
    const key = cstr(nameRva).toLowerCase();
    out.set(key, (out.get(key) || []).concat(names));
  }
  return out;
}

// Export names and ordinals, with forwarders ("OTHERDLL.Function") kept apart.
function exportsOf(file) {
  const { raw, off, cstr, dir } = load(file);
  const d = dir(0);
  const out = { names: new Set(), ordinals: new Set() };
  if (!d.rva || off(d.rva) === null) return out;
  const e = off(d.rva);
  const base = raw.readUInt32LE(e + 16);
  const count = raw.readUInt32LE(e + 20);
  const funcs = off(raw.readUInt32LE(e + 28));
  for (let i = 0; i < count; i++) if (raw.readUInt32LE(funcs + i * 4)) out.ordinals.add('#' + (base + i));
  const names = off(raw.readUInt32LE(e + 32));
  for (let i = 0; i < raw.readUInt32LE(e + 24); i++) out.names.add(cstr(raw.readUInt32LE(names + i * 4)));
  return out;
}

// The file a DLL name resolves to in a process whose exe is in gameDir: the game
// folder first, then System32. API sets (api-ms-*, ext-ms-*) are virtual.
const gameFiles = new Map(fs.readdirSync(gameDir).map((f) => [f.toLowerCase(), path.join(gameDir, f)]));
function resolve(name) {
  if (/^(api|ext)-ms-/.test(name)) return null;
  if (gameFiles.has(name)) return { file: gameFiles.get(name), where: 'game folder' };
  const sys = path.join(systemDir, name);
  return fs.existsSync(sys) ? { file: sys, where: 'System32' } : { file: null, where: 'NOT FOUND' };
}

const seen = new Map();
const problems = [];
const queue = [{ name: path.basename(dll).toLowerCase(), file: dll, where: 'ours', via: '(start)' }];
while (queue.length) {
  const cur = queue.shift();
  if (seen.has(cur.name)) continue;
  seen.set(cur.name, cur);
  let imp;
  try {
    imp = imports(cur.file);
  } catch (e) {
    problems.push(`${cur.name}: unreadable (${e.message})`);
    continue;
  }
  for (const [dep, names] of imp) {
    const r = resolve(dep);
    if (!r) continue;
    if (!r.file) {
      problems.push(`${cur.name} needs ${dep}: not found in the game folder or System32`);
      continue;
    }
    let exp;
    try {
      exp = exportsOf(r.file);
    } catch (e) {
      problems.push(`${dep} (${r.where}): unreadable (${e.message})`);
      continue;
    }
    const missing = names.filter((n) => (n.startsWith('#') ? !exp.ordinals.has(n) : !exp.names.has(n)));
    if (missing.length) problems.push(`${cur.name} needs ${missing.length} function(s) that ${dep} from the ${r.where} does not export: ${missing.slice(0, 12).join(', ')}${missing.length > 12 ? ', ...' : ''}`);
    queue.push({ name: dep, file: r.file, where: r.where, via: cur.name });
  }
}

const fromGame = [...seen.values()].filter((m) => m.where === 'game folder');
console.log(
  JSON.stringify(
    {
      dll: path.basename(dll),
      modules_walked: seen.size,
      answered_by_the_game_folder: fromGame.map((m) => `${m.name} (first needed by ${m.via})`),
      problems,
    },
    null,
    1,
  ),
);
process.exit(problems.length ? 1 : 0);
