'use strict';
// Turns module + offset into functions, and functions into names as far as the exe itself and our notes allow.
const fs = require('fs');
const path = require('path');
const { PE } = require('./pe.cjs');

const hex = (n) => '0x' + n.toString(16);

// The same hash as modules::identity in the library: the headers without the image base.
function identity(file) {
  const fd = fs.openSync(file, 'r');
  const b = Buffer.alloc(0x400);
  fs.readSync(fd, b, 0, b.length, 0);
  fs.closeSync(fd);
  const pe = b.readUInt32LE(0x3c);
  if (pe + 56 <= b.length) b.fill(0, pe + 48, pe + 56);
  let h = 0xcbf29ce484222325n;
  for (const x of b) h = BigInt.asUintN(64, (h ^ BigInt(x)) * 0x100000001b3n);
  return h.toString(16).padStart(16, '0');
}

// ".?AVCSTaskImp@CS@@" -> "CS::CSTaskImp"; templates stay as they are.
function plain(name) {
  const s = name.replace(/^\.\?A[UVW]4?/, '').replace(/@@$/, '');
  return /^[\w@]+$/.test(s) ? s.split('@').filter(Boolean).reverse().join('::') : s.slice(0, 60);
}

class Image {
  constructor(file) {
    this.pe = new PE(file);
    this.pe.functions();
    this.roots = new Map();
    this.classes = null;
  }
  // The start of the function that holds rva, over chained pieces. Code without a table entry (small functions that
  // call nothing) starts after the padding or the function before it.
  root(rva) {
    let r = this.roots.get(rva);
    if (r === undefined) this.roots.set(rva, (r = this.findRoot(rva)));
    return r;
  }
  findRoot(rva) {
    const pe = this.pe;
    let f = pe.functionAt(rva);
    if (!f) {
      const next = pe.functionIndexFrom(rva);
      const low = next > 0 ? pe.functions()[next - 1].end : rva;
      for (let a = rva; a > low && a > rva - 4096; a--) if (pe.image[a - 1] === 0xcc) return a;
      return Math.max(low, rva - 4096) === low ? low : rva;
    }
    for (let i = 0; i < 32; i++) {
      let unwind = f.unwind;
      if (unwind & 1) {
        unwind = pe.u32((unwind & ~1) + 8);
      }
      if (unwind + 4 > pe.image.length || !(pe.image[unwind] >> 3 & 4) || (pe.image[unwind] & 7) === 0 || (pe.image[unwind] & 7) > 2) break;
      const at = unwind + 4 + ((pe.image[unwind + 2] + 1) & ~1) * 2;
      f = { begin: pe.u32(at), end: pe.u32(at + 4), unwind: pe.u32(at + 8) };
    }
    return f.begin;
  }
  exports() {
    if (this.exported) return this.exported;
    const pe = this.pe;
    const out = new Map();
    const d = pe.dirs[0];
    if (d && d.rva) {
      const [n, functions, names, ordinals] = [24, 28, 32, 36].map((o) => pe.u32(d.rva + o));
      for (let i = 0; i < n; i++) {
        const rva = pe.u32(functions + pe.image.readUInt16LE(ordinals + i * 2) * 4);
        const name = pe.cstr(pe.u32(names + i * 4), 200);
        if (!out.has(rva) || name.startsWith('Nt')) out.set(rva, name);
      }
    }
    return (this.exported = out);
  }
  // Function -> the class whose virtual function it is: among all vtables that hold it, the class with the fewest bases.
  virtuals() {
    if (this.classes) return this.classes;
    const pe = this.pe;
    const out = new Map();
    for (const v of pe.rtti().byVtable.values()) {
      const bases = pe.u32(pe.u32(v.col + 16) + 8);
      pe.slots(v.vtable).forEach((f, slot) => {
        const o = out.get(f);
        if (!o) out.set(f, { name: v.name, slot, bases, classes: 1 });
        else {
          o.classes++;
          if (bases < o.bases) Object.assign(o, { name: v.name, slot, bases });
        }
      });
    }
    return (this.classes = out);
  }
  // The first readable text a function refers to: often says what it is.
  text(root) {
    const pe = this.pe;
    const f = pe.functionAt(root);
    if (!f) return '';
    for (let a = f.begin; a + 7 <= f.end; a++) {
      // lea reg, [rip+n]
      if ((pe.image[a] & 0xfb) !== 0x48 || pe.image[a + 1] !== 0x8d || (pe.image[a + 2] & 0xc7) !== 5) continue;
      const t = a + 7 + pe.i32(a + 3);
      const s = pe.section(t);
      if (!s || s.exec || s.write) continue;
      const narrow = /^[\x20-\x7e]{6,}/.exec(pe.cstr(t, 60));
      if (narrow) return narrow[0];
      const wide = /^([\x20-\x7e]\0){6,}/.exec(pe.image.toString('latin1', t, t + 100));
      if (wide) return wide[0].replace(/\0/g, '');
    }
    return '';
  }
}

// System call numbers from ntdll's and win32u's stubs: mov r10, rcx; mov eax, number.
function syscalls(image) {
  const out = new Map();
  for (const [rva, name] of image.exports())
    if (image.pe.u32(rva) === 0xb8d18b4c && name.startsWith('Nt')) out.set(image.pe.u32(rva + 4), name);
  return out;
}

// Our own names: known.json, the SDK's table, and where our documents mention an address.
function notes(root) {
  const out = { names: new Map(), waits: new Map(), places: new Map() };
  const known = JSON.parse(fs.readFileSync(path.join(__dirname, 'known.json'), 'utf8')).functions;
  for (const [a, k] of Object.entries(known)) {
    out.names.set(parseInt(a, 16) - 0x140000000, k.name);
    if (k.wait) out.waits.set(parseInt(a, 16) - 0x140000000, k.wait);
  }
  const re = path.join(root, 're-output');
  const sdk = path.join(re, 'sdk-rva-ww-2.7.2.0.rs');
  if (fs.existsSync(sdk))
    for (const m of fs.readFileSync(sdk, 'utf8').matchAll(/^\s+(\w+): (0x[0-9a-f]+),/gm))
      if (!/_vmt$/.test(m[1]) && !out.names.has(+m[2])) out.names.set(+m[2], m[1]);
  const place = (rva, where) => out.places.has(rva) || out.places.set(rva, where);
  const map = path.join(re, 'address-map.json');
  if (fs.existsSync(map))
    for (const r of JSON.parse(fs.readFileSync(map, 'utf8')).rows)
      if (r.on_start && r.where?.length) place(parseInt(r.new, 16) - 0x140000000, r.where[0]);
  // The older documents (docs/) name addresses of the game version before; the map above translates those.
  for (const dir of ['perf-research-2026-12-08', 'render-research-2026-12-28']) {
    if (!fs.existsSync(path.join(re, dir))) continue;
    for (const f of fs.readdirSync(path.join(re, dir), { recursive: true })) {
      if (!String(f).endsWith('.md')) continue;
      fs.readFileSync(path.join(re, dir, String(f)), 'utf8').split('\n').forEach((line, i) => {
        for (const m of line.matchAll(/0x14[0-5][0-9a-f]{6}\b/gi)) place(parseInt(m[0], 16) - 0x140000000, `${dir}/${String(f).replace(/\\/g, '/')}:${i + 1}`);
      });
    }
  }
  return out;
}

// The 169 task groups' names, from the table the game itself carries: { id, char16* name, ... } x 169.
function taskGroups(pe) {
  const out = new Map();
  for (let i = 0; i < 169; i++) {
    const at = 0x2c06fd0 + i * 32;
    const name = pe.u64(at + 8) - pe.base;
    if (pe.u32(at) !== i || !(name > 0 && name < pe.imageSize)) continue;
    let s = '';
    for (let a = name; pe.image[a] >= 0x20 && pe.image[a] < 0x7f && s.length < 60; a += pe.image[a + 1] === 0 ? 2 : 1) s += String.fromCharCode(pe.image[a]);
    if (s) out.set(i, s);
  }
  return out;
}

module.exports = { Image, identity, plain, syscalls, notes, taskGroups, hex };
