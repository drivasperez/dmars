#!/usr/bin/env node
// Generate the playground's corpus index: scan a directory of .red
// files, pull `;name` / `;author` from each header, and write a JSON
// array sorted by display name. Called by site/build.sh.
//
// Usage: node gen-corpus-index.mjs <corpus-dir> <output.json>

import fs from 'node:fs';
import path from 'node:path';

const [dir, out] = process.argv.slice(2);
if (!dir || !out) {
  console.error('usage: gen-corpus-index.mjs <corpus-dir> <output.json>');
  process.exit(1);
}

const entries = [];
for (const file of fs.readdirSync(dir).filter((f) => f.endsWith('.red')).sort()) {
  const text = fs.readFileSync(path.join(dir, file), 'utf8');
  let name = null;
  let author = null;
  for (const line of text.split('\n').slice(0, 40)) {
    const m = line.match(/^\s*;\s*(name|author)\s+(.+?)\s*$/i);
    if (m) {
      if (m[1].toLowerCase() === 'name' && name === null) name = m[2];
      if (m[1].toLowerCase() === 'author' && author === null) author = m[2];
    }
    if (name !== null && author !== null) break;
  }
  entries.push({
    file,
    name: name ?? file.replace(/\.red$/, ''),
    author: author ?? '',
  });
}

entries.sort((a, b) => a.name.localeCompare(b.name, 'en', { sensitivity: 'base' }));
fs.writeFileSync(out, JSON.stringify(entries));
console.log(`corpus index: ${entries.length} warriors -> ${out}`);
