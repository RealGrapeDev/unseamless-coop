'use strict';
// Port tooling: which items of the game library (the `eldenring` and
// `fromsoftware_shared` crates) our code names, and whether each is still
// defined at another revision of the library. Reads our sources and a local
// bare clone of the library (cargo's git db); never runs cargo.
//
// usage: node scripts/port/sdk-usage.cjs GIT_DB OLD_REV NEW_REV
const fs = require('fs');
const path = require('path');
const { execFileSync } = require('child_process');

const [db, oldRev, newRev] = process.argv.slice(2);

function walk(dir, out) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) {
      if (e.name !== 'target') walk(p, out);
    } else if (e.name.endsWith('.rs')) out.push(p);
  }
  return out;
}

// Every identifier that follows `eldenring::` / `fromsoftware_shared::` in a
// path, or sits in a `use` group of such a path.
const items = new Map();
const note = (name, file) => {
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(name) || ['self', 'super', 'crate'].includes(name)) return;
  if (!items.has(name)) items.set(name, new Set());
  items.get(name).add(path.basename(file));
};
for (const f of walk('crates', [])) {
  const text = fs.readFileSync(f, 'utf8').replace(/\/\/[^\n]*/g, '');
  for (const m of text.matchAll(/\b(?:eldenring|fromsoftware_shared)((?:::[A-Za-z_][A-Za-z0-9_]*)+)(?:::\{([^}]*)\})?/g)) {
    for (const part of m[1].split('::').filter(Boolean)) note(part, f);
    if (m[2]) for (const g of m[2].split(',')) note(g.trim().split(/\s+as\s+/)[0].split('::').pop(), f);
  }
}

function defined(rev, name) {
  const pattern = `pub(\\([a-z]+\\))? +(struct|enum|trait|fn|const|static|type|union|mod|unsafe fn|const fn) +${name}\\b|pub use [^;]*\\b${name}\\b|^ +${name}( =|,|\\()|macro_rules! +${name}\\b`;
  try {
    const out = execFileSync('git', ['--git-dir', db, 'grep', '-c', '-E', pattern, rev, '--', 'crates'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
    return out.trim().split('\n').length;
  } catch {
    return 0;
  }
}

const rows = [];
for (const [name, files] of [...items].sort()) {
  const before = defined(oldRev, name);
  const after = defined(newRev, name);
  rows.push({ name, files: [...files], before, after });
}
const gone = rows.filter((r) => r.before && !r.after);
const never = rows.filter((r) => !r.before && !r.after);
console.log(
  JSON.stringify(
    {
      items_named: rows.length,
      still_defined: rows.filter((r) => r.after).length,
      gone_at_new_revision: gone.map((r) => `${r.name} (${r.files.join(', ')})`),
      not_found_at_either: never.map((r) => `${r.name} (${r.files.join(', ')})`),
    },
    null,
    1,
  ),
);
