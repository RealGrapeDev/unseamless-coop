'use strict';
// Port tooling: what a DLL imports, and whether another DLL exports all of it.
// Used to see whether a proxy DLL in the game folder (a third-party `dxgi.dll`,
// say) can satisfy our mod's imports. Reads files only; prints names.
//
// usage: node scripts/port/dll-deps.cjs OUR_DLL [PROVIDER_DLL IMPORT_NAME]
//   OUR_DLL alone:                 lists its imports per DLL.
//   with PROVIDER_DLL IMPORT_NAME: which of OUR_DLL's imports from IMPORT_NAME
//                                  (e.g. dxgi.dll) PROVIDER_DLL does not export.
const fs = require('fs');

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
    let end = at;
    while (raw[end]) end++;
    return raw.toString('latin1', at, end);
  };
  const dir = (i) => ({ rva: raw.readUInt32LE(optional + 112 + i * 8), size: raw.readUInt32LE(optional + 116 + i * 8) });
  return { raw, off, cstr, dir };
}

function imports(file) {
  const { raw, off, cstr, dir } = load(file);
  const out = new Map();
  const read = (at, delay) => {
    for (; ; at += delay ? 32 : 20) {
      const nameRva = raw.readUInt32LE(at + (delay ? 4 : 12));
      const lookup = raw.readUInt32LE(at + (delay ? 16 : 0)) || raw.readUInt32LE(at + (delay ? 12 : 16));
      if (!nameRva) break;
      const dll = cstr(nameRva).toLowerCase() + (delay ? ' (delay-loaded)' : '');
      const names = [];
      for (let t = off(lookup); ; t += 8) {
        const entry = raw.readBigUInt64LE(t);
        if (entry === 0n) break;
        names.push(entry >> 63n ? `#${Number(entry & 0xffffn)}` : cstr(Number(entry & 0x7fffffffn) + 2));
      }
      out.set(dll, names);
    }
  };
  if (dir(1).rva) read(off(dir(1).rva), false);
  if (dir(13).rva) read(off(dir(13).rva), true);
  return out;
}

function exportsOf(file) {
  const { raw, off, cstr, dir } = load(file);
  const d = dir(0);
  if (!d.rva) return [];
  const e = off(d.rva);
  const count = raw.readUInt32LE(e + 24);
  const names = off(raw.readUInt32LE(e + 32));
  const out = [];
  for (let i = 0; i < count; i++) out.push(cstr(raw.readUInt32LE(names + i * 4)));
  return out;
}

const [ours, provider, importName] = process.argv.slice(2);
const imp = imports(ours);
if (!provider) {
  for (const [dll, names] of imp) console.log(`${dll}: ${names.length} imports${names.length <= 12 ? ' (' + names.join(', ') + ')' : ''}`);
} else {
  const wanted = [...imp].filter(([dll]) => dll.replace(' (delay-loaded)', '') === importName.toLowerCase()).flatMap(([, n]) => n);
  const have = new Set(exportsOf(provider));
  const missing = wanted.filter((n) => !have.has(n));
  console.log(JSON.stringify({ imports_from: importName, wanted, provider_exports: have.size, missing }, null, 1));
}
