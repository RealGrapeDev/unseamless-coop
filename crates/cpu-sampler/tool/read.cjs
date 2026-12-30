'use strict';
// Reads a .csp file (layout: src/file.rs). Stops at the first damaged block, so the file of a killed game still reads.
const fs = require('fs');

const FLAG = { SLOW: 1, WAIT: 2, CUT: 4, LOST: 8, BLIND: 16 };
const WAIT_ONLY = 254;
const NO_MODULE = 255;

function fnv32(b) {
  let h = 0x811c9dc5;
  for (let i = 0; i < b.length; i++) h = Math.imul(h ^ b[i], 0x01000193);
  return h >>> 0;
}

function read(file) {
  const b = fs.readFileSync(file);
  const out = {
    header: null, modules: [], threads: new Map(), slots: new Map(), starts: new Map(), census: new Map(), censusUs: 0, stats: [], waits: [], end: null,
    nodes: [null], frames: new Map(), samples: [], damaged: false, bytes: b.length,
  };
  let at = 0;
  while (at + 32 <= b.length) {
    const len = b.readUInt32LE(at + 8);
    const body = b.subarray(at + 32, at + 32 + len);
    if (b.toString('latin1', at, at + 4) !== 'CPUS' || body.length !== len || fnv32(body) !== b.readUInt32LE(at + 28)) {
      out.damaged = true;
      break;
    }
    if (b.readUInt16LE(at + 6) !== 1) throw new Error('a file version this tool does not know');
    const kind = b.readUInt16LE(at + 4);
    const count = b.readUInt32LE(at + 12);
    const time = Number(b.readBigInt64LE(at + 16));
    const frame = b.readUInt32LE(at + 24);
    if (kind === 1) json(out, JSON.parse(body.toString('utf8')));
    else if (kind === 2) samples(out, body, count, time, frame);
    else if (kind === 3) {
      if (frame !== out.nodes.length) throw new Error('call tree nodes are missing');
      for (let i = 0; i < count; i++) out.nodes.push({ parent: body.readUInt32LE(i * 12), offset: body.readUInt32LE(i * 12 + 4), module: body.readUInt32LE(i * 12 + 8) });
    } else if (kind === 4) {
      for (let i = 0; i < count; i++) {
        const n = body.readUInt32LE(i * 12 + 8);
        out.frames.set(n & 0x3fffffff, { at: time + body.readUInt32LE(i * 12) * out.header.qpc_hz / 1e7, ms: body.readUInt32LE(i * 12 + 4) / 1e4, slow: n >>> 31 === 1 });
      }
    }
    at += 32 + len;
  }
  if (at !== b.length) out.damaged = true;
  if (!out.header) throw new Error('not a sampler file: ' + file);
  return out;
}

function json(out, j) {
  if (j.k === 'header') out.header = j;
  else if (j.k === 'module') out.modules[j.n] = j;
  else if (j.k === 'start') out.starts.set(j.id, j);
  else if (j.k === 'thread') {
    out.threads.set(j.id, j);
    if (j.slot >= 0) out.slots.set(j.slot, j);
  } else if (j.k === 'census') {
    // Files from before the pause existed carry no length: there every census stands for 5 s.
    out.censusUs += j.us ?? 0;
    for (const [id, k] of j.c) out.census.set(id, (out.census.get(id) || 0) + k);
  }
  else if (j.k === 'stats') out.stats.push(j);
  else if (j.k === 'wait') out.waits.push(j);
  else if (j.k === 'end') out.end = j;
}

function samples(out, b, count, time, frame) {
  for (let i = 0, p = 0; i < count; i++, p += 20) {
    const n = b.readUInt32LE(p + 4);
    out.samples.push({
      offset: b.readUInt32LE(p), node: n & 0xffffff, flags: n >>> 24, frame: frame + b.readUInt16LE(p + 12),
      phase: b.readUInt16LE(p + 14), ms: b.readUInt16LE(p + 16) * 0.004, at: time + b.readUInt32LE(p + 8) * out.header.qpc_hz / 1e7, thread: b[p + 18], module: b[p + 19],
    });
  }
}

module.exports = { read, FLAG, WAIT_ONLY, NO_MODULE };
