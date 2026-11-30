'use strict';
// Port tooling: lists every game address the Rust code names (absolute
// 0x14xxxxxxx values), split into "used by code" and "only in comments", per
// file. Reads our own sources only. Output: JSON on stdout (or a summary with
// --summary).
//
// usage: node scripts/port/inventory.cjs [--summary] [ROOT]
const fs = require('fs');
const path = require('path');

const args = process.argv.slice(2);
const summary = args.includes('--summary');
const root = args.find((a) => !a.startsWith('--')) || 'crates';

function walk(dir, out) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) {
      if (e.name !== 'target') walk(p, out);
    } else if (e.name.endsWith('.rs')) out.push(p);
  }
  return out;
}

// Splits a Rust line into its code part and its comment part. Good enough for
// this codebase: `//` outside a string starts the comment; block comments are
// tracked across lines.
function splitLine(line, state) {
  let code = '';
  let comment = '';
  let i = 0;
  let inStr = false;
  while (i < line.length) {
    if (state.block) {
      const end = line.indexOf('*/', i);
      if (end < 0) {
        comment += line.slice(i);
        return { code, comment };
      }
      comment += line.slice(i, end + 2);
      i = end + 2;
      state.block = false;
      continue;
    }
    const c = line[i];
    if (inStr) {
      code += c;
      if (c === '\\') {
        code += line[i + 1] || '';
        i += 2;
        continue;
      }
      if (c === '"') inStr = false;
      i++;
      continue;
    }
    if (c === '"') {
      inStr = true;
      code += c;
      i++;
      continue;
    }
    if (c === '/' && line[i + 1] === '/') {
      comment += line.slice(i);
      return { code, comment };
    }
    if (c === '/' && line[i + 1] === '*') {
      state.block = true;
      continue;
    }
    code += c;
    i++;
  }
  return { code, comment };
}

const ADDR = /0x14[0-9a-fA-F]{7}\b|0x1_4[0-9a-fA-F_]{7,9}\b/g;
const norm = (s) => '0x' + s.replace(/^0x/i, '').replace(/_/g, '').toLowerCase();

const byAddr = new Map();
const files = walk(root, []);
for (const file of files) {
  const lines = fs.readFileSync(file, 'utf8').split(/\r?\n/);
  const state = { block: false };
  lines.forEach((line, n) => {
    const { code, comment } = splitLine(line, state);
    // A string literal is code too (log text), but it names the address
    // without using it: count it apart.
    const strings = (code.match(/"(?:[^"\\]|\\.)*"/g) || []).join(' ');
    const bare = code.replace(/"(?:[^"\\]|\\.)*"/g, '""');
    for (const [kind, text] of [
      ['code', bare],
      ['string', strings],
      ['comment', comment],
    ]) {
      for (const m of text.match(ADDR) || []) {
        const a = norm(m);
        if (!byAddr.has(a)) byAddr.set(a, { code: [], string: [], comment: [] });
        byAddr.get(a)[kind].push(`${file.replace(/\\/g, '/')}:${n + 1}`);
      }
    }
  });
}

const rows = [...byAddr.entries()]
  .map(([addr, v]) => ({ addr, code: v.code, string: v.string, comment: v.comment }))
  .sort((a, b) => parseInt(a.addr, 16) - parseInt(b.addr, 16));

if (summary) {
  const used = rows.filter((r) => r.code.length);
  const perFile = {};
  for (const r of used)
    for (const loc of new Set(r.code.map((l) => l.split(':')[0]))) perFile[loc] = (perFile[loc] || 0) + 1;
  console.log(
    JSON.stringify(
      {
        files: files.length,
        unique_addresses: rows.length,
        used_by_code: used.length,
        only_in_strings: rows.filter((r) => !r.code.length && r.string.length).length,
        only_in_comments: rows.filter((r) => !r.code.length && !r.string.length).length,
        used_per_file: perFile,
      },
      null,
      1,
    ),
  );
} else {
  console.log(JSON.stringify(rows, null, 1));
}
