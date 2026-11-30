'use strict';
// Port tooling: rewrites the game addresses named in our Rust sources from the
// old game version to the new one, using the verified address map. One pass
// over the original text (an address is never translated twice), keeping each
// token's style (underscores, letter case, `a/b/c` shorthand lists).
//
// Translated: absolute addresses (0x14xxxxxxx in any spelling), the named RVA
// constants, the endpoint-callback RVA list and `exe_base + 0x...` offsets.
// Left alone and reported: addresses the map could not carry over.
// Not touched: struct field offsets, crash-site RVAs in old notes, the docs.
//
// usage: node scripts/port/translate.cjs VERIFY_JSON [--write] [FILE_OR_DIR ...]
const fs = require('fs');
const path = require('path');

const args = process.argv.slice(2);
const write = args.includes('--write');
const [verifyFile, ...targets] = args.filter((a) => !a.startsWith('--'));
const BASE = 0x140000000;
const STAMP = path.join(__dirname, 'TRANSLATED-2.7.2.0');
if (write && fs.existsSync(STAMP)) {
  console.error(`refusing to run twice: ${STAMP} exists (the sources already carry 2.7.2.0 addresses)`);
  process.exit(1);
}

const rows = JSON.parse(fs.readFileSync(verifyFile, 'utf8')).rows;
const map = new Map();
const refused = new Map();
for (const r of rows) {
  const old = parseInt(r.old, 16);
  const carried = r.new && (['confirmed', 'confirmed-inside'].includes(r.verdict) || (r.verdict === 'consistent' && (r.section !== 'text' || r.confidence === 'sure')));
  if (carried) map.set(old, parseInt(r.new, 16));
  else refused.set(old, r.verdict);
}
// An old address that is also some row's new address would be ambiguous on a
// second run; one pass keeps it safe, but say so.
const news = new Set(map.values());
const collisions = [...map.keys()].filter((o) => news.has(o) && map.get(o) !== o);

function walk(p, out) {
  const st = fs.statSync(p);
  if (st.isFile()) {
    if (p.endsWith('.rs')) out.push(p);
    return out;
  }
  for (const e of fs.readdirSync(p, { withFileTypes: true })) {
    if (e.isDirectory() && ['target', '.git', 're-output'].includes(e.name)) continue;
    walk(path.join(p, e.name), out);
  }
  return out;
}
const files = [];
for (const t of targets.length ? targets : ['crates']) walk(t, files);

// Re-spell `value` (9 hex digits) the way `token` was spelled.
function respell(token, value) {
  const digits = value.toString(16).padStart(9, '0');
  const upper = /[A-F]/.test(token.slice(2));
  let out = '0x';
  let k = 0;
  for (const ch of token.slice(2)) {
    if (ch === '_') out += '_';
    else out += upper ? digits[k++].toUpperCase() : digits[k++];
  }
  return out;
}

const ABS = /0x1_?4(?:_?[0-9a-fA-F]){7}(?![0-9a-fA-F])((?:\/[0-9a-fA-F]{2,5})+(?![0-9a-fA-F_x]))?/g;
const report = { files: 0, translated: 0, unchanged: 0, left: new Map(), collisions: collisions.map((c) => '0x' + c.toString(16)) };

function translateText(text, file) {
  let count = 0;
  const leave = (token) => {
    const key = token.toLowerCase().replace(/_/g, '');
    if (!report.left.has(key)) report.left.set(key, { why: refused.get(parseInt(key, 16)) || 'not in the map', where: [] });
    const e = report.left.get(key);
    if (e.where.length < 3) e.where.push(file);
  };
  const one = (token) => {
    const old = parseInt(token.slice(2).replace(/_/g, ''), 16);
    if (old === BASE) return token; // the image base itself
    if (!map.has(old)) {
      leave(token);
      return null;
    }
    return respell(token, map.get(old));
  };
  // 1. absolute addresses, with shorthand lists.
  text = text.replace(ABS, (all, list) => {
    const head = list ? all.slice(0, all.length - list.length) : all;
    const newHead = one(head);
    if (!list) {
      if (newHead === null) return all;
      if (newHead !== head) count++;
      else report.unchanged++;
      return newHead;
    }
    // Shorthand: each /suffix replaces the head's last digits.
    const headDigits = head.slice(2).replace(/_/g, '');
    const parts = list.slice(1).split('/');
    const olds = parts.map((s) => parseInt(headDigits.slice(0, headDigits.length - s.length) + s, 16));
    if (newHead === null || olds.some((o) => !map.has(o))) {
      leave(all);
      return all;
    }
    const newHeadDigits = newHead.slice(2).replace(/_/g, '');
    let out = newHead;
    olds.forEach((o, i) => {
      const n = map.get(o).toString(16).padStart(9, '0');
      const len = parts[i].length;
      // Keep the shorthand only while the new address still shares the head's
      // leading digits; else spell it out.
      out += n.slice(0, 9 - len) === newHeadDigits.slice(0, 9 - len) ? '/' + n.slice(9 - len) : '/0x' + n;
    });
    count++;
    return out;
  });
  // 2. named RVA constants (`const X_OFFSET: usize = 0x263b6b0;`).
  text = text.replace(/(const [A-Z0-9_]+(?:_RVA|_OFFSET): usize = )(0x[0-9a-fA-F_]{6,9})(;)/g, (all, pre, lit, post) => {
    const old = BASE + parseInt(lit.slice(2).replace(/_/g, ''), 16);
    if (!map.has(old)) {
      leave(lit);
      return all;
    }
    count++;
    return pre + '0x' + (map.get(old) - BASE).toString(16) + post;
  });
  // 3. the endpoint-callback RVA list and `exe_base + 0x...`.
  text = text.replace(/(const PEER_DESCRIPTOR_CALLBACK_RVAS: \[usize; \d+\] = \[)([^\]]+)(\];)/g, (all, pre, list, post) => {
    const items = list.split(',').map((s) => s.trim());
    const out = items.map((lit) => {
      const old = BASE + parseInt(lit.slice(2), 16);
      if (!map.has(old)) {
        leave(lit);
        return lit;
      }
      count++;
      return '0x' + (map.get(old) - BASE).toString(16);
    });
    return pre + out.join(', ') + post;
  });
  text = text.replace(/(exe_base \+ )(0x[0-9a-fA-F]{6,7})\b/g, (all, pre, lit) => {
    const old = BASE + parseInt(lit.slice(2), 16);
    if (!map.has(old)) {
      leave(lit);
      return all;
    }
    count++;
    return pre + '0x' + (map.get(old) - BASE).toString(16);
  });
  return { text, count };
}

for (const f of files) {
  const before = fs.readFileSync(f, 'utf8');
  const { text, count } = translateText(before, f.replace(/\\/g, '/'));
  if (count) {
    report.files++;
    report.translated += count;
    if (write) fs.writeFileSync(f, text);
  }
}
if (write) fs.writeFileSync(STAMP, 'The Rust sources carry 2.7.2.0 addresses (translated once from 2.6.2.0 by translate.cjs).\n');
console.log(
  JSON.stringify(
    {
      mode: write ? 'written' : 'dry run',
      files_changed: report.files,
      addresses_translated: report.translated,
      addresses_that_did_not_move: report.unchanged,
      collisions: report.collisions,
      left_untranslated: [...report.left.entries()].map(([k, v]) => ({ address: k, why: v.why, where: v.where })),
    },
    null,
    1,
  ),
);
