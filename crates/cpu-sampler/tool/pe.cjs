'use strict';
// Port tooling: a small read-only PE reader for the game executable, enough to
// carry our charted addresses from one game version to another without a
// disassembler: sections, the function table (.pdata), MSVC RTTI (class name ->
// vtables), E8 call targets and RIP-relative references.
//
// Clean-room: this reads metadata and addresses from a binary the user owns. It
// never writes game bytes or disassembly anywhere; callers print addresses only.
const fs = require('fs');

class PE {
  constructor(file) {
    this.file = file;
    const raw = fs.readFileSync(file);
    const pe = raw.readUInt32LE(0x3c);
    if (raw.readUInt32LE(pe) !== 0x4550) throw new Error('not a PE file: ' + file);
    const coff = pe + 4;
    const sectionCount = raw.readUInt16LE(coff + 2);
    const optionalSize = raw.readUInt16LE(coff + 16);
    const optional = coff + 20;
    if (raw.readUInt16LE(optional) !== 0x20b) throw new Error('not a PE32+ image');
    this.base = Number(raw.readBigUInt64LE(optional + 24));
    this.imageSize = raw.readUInt32LE(optional + 56);
    const headersSize = raw.readUInt32LE(optional + 60);
    const dirCount = raw.readUInt32LE(optional + 108);
    this.dirs = [];
    for (let i = 0; i < dirCount; i++)
      this.dirs.push({ rva: raw.readUInt32LE(optional + 112 + i * 8), size: raw.readUInt32LE(optional + 116 + i * 8) });
    // The image as loaded: offset == RVA.
    this.image = Buffer.alloc(this.imageSize);
    raw.copy(this.image, 0, 0, Math.min(headersSize, raw.length));
    this.sections = [];
    const table = optional + optionalSize;
    for (let i = 0; i < sectionCount; i++) {
      const s = table + i * 40;
      const name = raw.toString('latin1', s, s + 8).replace(/\0+$/, '');
      const vsize = raw.readUInt32LE(s + 8);
      const rva = raw.readUInt32LE(s + 12);
      const rsize = raw.readUInt32LE(s + 16);
      const rawAt = raw.readUInt32LE(s + 20);
      const flags = raw.readUInt32LE(s + 36);
      raw.copy(this.image, rva, rawAt, rawAt + Math.min(rsize, vsize || rsize));
      this.sections.push({ name, rva, size: vsize || rsize, rawSize: rsize, exec: !!(flags & 0x20000000), write: !!(flags & 0x80000000) });
    }
    this._functions = null;
    this._starts = null;
    this._rtti = null;
    this._relocs = null;
  }

  section(rva) {
    return this.sections.find((s) => rva >= s.rva && rva < s.rva + s.size) || null;
  }
  isCode(rva) {
    const s = this.section(rva);
    return !!s && s.exec;
  }
  u32(rva) {
    return this.image.readUInt32LE(rva);
  }
  i32(rva) {
    return this.image.readInt32LE(rva);
  }
  u64(rva) {
    return Number(this.image.readBigUInt64LE(rva));
  }
  cstr(rva, max = 512) {
    let end = rva;
    while (end < rva + max && end < this.image.length && this.image[end] !== 0) end++;
    return this.image.toString('latin1', rva, end);
  }

  // The function table: [{begin, end, unwind}], sorted by begin.
  functions() {
    if (this._functions) return this._functions;
    const dir = this.dirs[3];
    const out = [];
    for (let at = dir.rva; at + 12 <= dir.rva + dir.size; at += 12) {
      const begin = this.u32(at);
      const end = this.u32(at + 4);
      if (!begin) continue;
      out.push({ begin, end, unwind: this.u32(at + 8) });
    }
    out.sort((a, b) => a.begin - b.begin);
    this._functions = out;
    this._starts = new Set(out.map((f) => f.begin));
    return out;
  }
  isFunctionStart(rva) {
    this.functions();
    return this._starts.has(rva);
  }
  // The table entry that holds rva (binary search), or null.
  functionAt(rva) {
    const f = this.functions();
    let lo = 0;
    let hi = f.length - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (rva < f[mid].begin) hi = mid - 1;
      else if (rva >= f[mid].end) lo = mid + 1;
      else return f[mid];
    }
    return null;
  }
  // Index of the first function whose begin is >= rva.
  functionIndexFrom(rva) {
    const f = this.functions();
    let lo = 0;
    let hi = f.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (f[mid].begin < rva) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }

  // The base relocation table (data directory 5): the sorted RVAs of every
  // 8-byte slot the loader rewrites when the image is not loaded at its
  // preferred base (type 10, DIR64). Blocks of: page RVA u32, block size u32
  // (the size counts its own 8 header bytes), then u16 entries with the type in
  // the top 4 bits and the page offset in the low 12.
  relocs() {
    if (this._relocs) return this._relocs;
    const out = [];
    const dir = this.dirs[5];
    if (dir && dir.rva && dir.size) {
      const end = Math.min(dir.rva + dir.size, this.image.length);
      let at = dir.rva;
      while (at + 8 <= end) {
        const page = this.u32(at);
        const size = this.u32(at + 4);
        if (size < 8) break;
        const count = (size - 8) >> 1;
        for (let i = 0; i < count && at + 10 + i * 2 <= end; i++) {
          const entry = this.image.readUInt16LE(at + 8 + i * 2);
          if (entry >> 12 === 10) out.push(page + (entry & 0xfff));
        }
        at += size;
      }
    }
    out.sort((a, b) => a - b);
    this._relocs = out;
    return out;
  }
  // The relocated slot whose changing bytes hold rva, or -1. The game image
  // loads at a 64 KiB-aligned base below 2^47, so of a slot's 8 bytes only
  // +2..+5 change (the low 16 bits and the two top bytes stay as in the file).
  relocatedAt(rva) {
    const slots = this.relocs();
    let lo = 0;
    let hi = slots.length - 1;
    let found = -1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (slots[mid] + 2 <= rva) {
        found = mid;
        lo = mid + 1;
      } else hi = mid - 1;
    }
    return found >= 0 && rva <= slots[found] + 5 ? slots[found] : -1;
  }

  // MSVC x64 RTTI: every complete object locator and the vtables that point at
  // it. Returns { byName: Map(name -> [{vtable, offset, col}]), byVtable: Map }.
  rtti() {
    if (this._rtti) return this._rtti;
    const cols = new Map();
    for (const s of this.sections) {
      if (s.exec || s.write) continue; // read-only data
      const end = s.rva + s.size - 24;
      for (let at = s.rva; at <= end; at += 4) {
        if (this.image.readUInt32LE(at) !== 1) continue;
        if (this.image.readUInt32LE(at + 20) !== at) continue;
        const td = this.image.readUInt32LE(at + 12);
        if (td + 0x14 >= this.image.length) continue;
        const name = this.cstr(td + 0x10, 400);
        if (!name.startsWith('.?A')) continue;
        cols.set(at, { name, offset: this.image.readUInt32LE(at + 4), td });
      }
    }
    const byName = new Map();
    const byVtable = new Map();
    const lo = BigInt(this.base);
    for (const s of this.sections) {
      if (s.exec) continue;
      const end = s.rva + s.size - 16;
      for (let at = s.rva + ((8 - (s.rva % 8)) % 8); at <= end; at += 8) {
        const hiWord = this.image.readUInt32LE(at + 4);
        if (hiWord !== 1) continue; // 0x1_4xxx_xxxx: the image sits at 0x140000000
        const v = Number(this.image.readBigUInt64LE(at) - lo);
        const col = cols.get(v);
        if (!col) continue;
        const entry = { vtable: at + 8, offset: col.offset, col: v, name: col.name };
        if (!byName.has(col.name)) byName.set(col.name, []);
        byName.get(col.name).push(entry);
        byVtable.set(at + 8, entry);
      }
    }
    this._rtti = { byName, byVtable, cols };
    return this._rtti;
  }
  // The method RVAs of a vtable, until the first entry that is not code (or
  // the next vtable begins).
  slots(vtable, max = 400) {
    const { byVtable } = this.rtti();
    const out = [];
    for (let i = 0; i < max; i++) {
      const at = vtable + i * 8;
      if (i > 0 && byVtable.has(at)) break;
      const v = this.u64(at) - this.base;
      if (!(v > 0 && v < this.imageSize) || !this.isCode(v)) break;
      out.push(v);
    }
    return out;
  }

  // The import table: Map(IAT slot rva -> "dll!name").
  imports() {
    if (this._imports) return this._imports;
    const out = new Map();
    const dir = this.dirs[1];
    for (let d = dir.rva; d + 20 <= dir.rva + dir.size; d += 20) {
      const lookup = this.u32(d);
      const nameRva = this.u32(d + 12);
      const iat = this.u32(d + 16);
      if (!nameRva && !iat) break;
      const dll = this.cstr(nameRva, 128);
      const names = lookup || iat;
      for (let i = 0; ; i++) {
        const entry = this.image.readBigUInt64LE(names + i * 8);
        if (entry === 0n) break;
        const byOrdinal = (entry >> 63n) === 1n;
        const name = byOrdinal ? `#${Number(entry & 0xffffn)}` : this.cstr(Number(entry & 0x7fffffffn) + 2, 200);
        out.set(iat + i * 8, `${dll}!${name}`);
      }
    }
    this._imports = out;
    return out;
  }
  // E8 rel32 calls inside [begin, end) whose target is a function start.
  calls(begin, end) {
    const out = [];
    for (let at = begin; at + 5 <= end; at++) {
      if (this.image[at] !== 0xe8) continue;
      const target = at + 5 + this.image.readInt32LE(at + 1);
      if (target > 0 && target < this.imageSize && this.isFunctionStart(target)) out.push({ site: at, target });
    }
    return out;
  }
  // Sites in [begin, end) where a 4-byte displacement resolves to target
  // (RIP-relative: site + 4 + disp32 == target).
  refs(begin, end, target) {
    const out = [];
    for (let at = begin; at + 4 <= end; at++) {
      if (at + 4 + this.image.readInt32LE(at) === target) out.push(at);
    }
    return out;
  }
  // Every RIP-relative displacement in [begin, end) that lands in a data
  // section (candidates only: any 4 bytes can look like one).
  dataRefs(begin, end) {
    const out = [];
    for (let at = begin; at + 4 <= end; at++) {
      const target = at + 4 + this.image.readInt32LE(at);
      if (target <= 0 || target >= this.imageSize) continue;
      const s = this.section(target);
      if (s && !s.exec) out.push({ site: at, target });
    }
    return out;
  }
}

module.exports = { PE };

if (require.main === module) {
  const [file, cmd, arg] = process.argv.slice(2);
  if (!file || !cmd) {
    console.error('usage: node pe.cjs EXE sections|functions|vtable NAME_SUBSTRING');
    process.exit(2);
  }
  const pe = new PE(file);
  const hex = (n) => '0x' + n.toString(16);
  if (cmd === 'sections') {
    console.log(JSON.stringify({ base: hex(pe.base), image_size: hex(pe.imageSize), sections: pe.sections.map((s) => ({ ...s, rva: hex(s.rva), size: hex(s.size), rawSize: hex(s.rawSize) })) }, null, 1));
  } else if (cmd === 'functions') {
    const f = pe.functions();
    console.log(JSON.stringify({ count: f.length, first: hex(f[0].begin), last: hex(f[f.length - 1].begin) }));
  } else if (cmd === 'vtable') {
    const { byName } = pe.rtti();
    for (const [name, list] of byName) {
      if (!name.includes(arg)) continue;
      for (const v of list) console.log(`${name}  vtable ${hex(pe.base + v.vtable)}  this+${hex(v.offset)}  slots ${pe.slots(v.vtable).length}`);
    }
  }
}
