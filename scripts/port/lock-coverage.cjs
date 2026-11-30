'use strict';
// Port tooling: which packages in a Cargo.lock are already in the local cargo
// cache (so an --offline build can use them) and which would need a download.
// Reads files only; never runs cargo.
//
// usage: node scripts/port/lock-coverage.cjs [Cargo.lock]
const fs = require('fs');
const path = require('path');
const os = require('os');

const lockPath = process.argv[2] || 'Cargo.lock';
const cargoHome = process.env.CARGO_HOME || path.join(os.homedir(), '.cargo');
const text = fs.readFileSync(lockPath, 'utf8');

const packages = [];
for (const block of text.split(/\r?\n\[\[package\]\]\r?\n/).slice(1)) {
  const get = (k) => (block.match(new RegExp('^' + k + ' = "([^"]*)"', 'm')) || [])[1];
  packages.push({ name: get('name'), version: get('version'), source: get('source') || null });
}

const cacheRoot = path.join(cargoHome, 'registry', 'cache');
const cacheDirs = fs.existsSync(cacheRoot) ? fs.readdirSync(cacheRoot).map((d) => path.join(cacheRoot, d)) : [];
const inCache = (p) => cacheDirs.some((d) => fs.existsSync(path.join(d, `${p.name}-${p.version}.crate`)));

const gitDb = path.join(cargoHome, 'git', 'db');
const gitDbs = fs.existsSync(gitDb) ? fs.readdirSync(gitDb) : [];

const out = { lock: lockPath, total: packages.length, local: 0, registry_present: 0, registry_missing: [], git: [] };
for (const p of packages) {
  if (!p.source) {
    out.local++;
  } else if (p.source.startsWith('registry+')) {
    if (inCache(p)) out.registry_present++;
    else out.registry_missing.push(`${p.name} ${p.version}`);
  } else if (p.source.startsWith('git+')) {
    const m = p.source.match(/^git\+(.*?)(?:\?[^#]*)?#([0-9a-f]+)$/);
    const repo = m ? m[1].replace(/\/$/, '').split('/').pop() : '?';
    out.git.push({
      package: `${p.name} ${p.version}`,
      repo: m ? m[1] : p.source,
      rev: m ? m[2] : null,
      db_present: gitDbs.some((d) => d.startsWith(repo + '-')),
    });
  }
}
console.log(JSON.stringify(out, null, 1));
