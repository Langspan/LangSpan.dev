#!/usr/bin/env node
// Stages the npm package for one release in a new folder.
// Usage: node stage.js SHA256SUMS OUT
// SHA256SUMS is the release's checksum file; the package takes its version
// and its four archive digests from it. Check the archives first:
//   gh attestation verify FILE -R Langspan/LangSpan.dev
// Publish the staged folder with: npm publish OUT
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { pinned } = require('./install.js');

const [sums, out] = process.argv.slice(2);
try {
  if (process.argv.length !== 4) throw new Error('expected two arguments: node stage.js SHA256SUMS OUT');
  const { version, archives } = pinned(fs.readFileSync(sums, 'utf8'));
  const manifest = JSON.parse(fs.readFileSync(path.join(__dirname, 'package.json'), 'utf8'));
  manifest.version = version;
  // The checkout's copy is private so that it can't be published unstaged.
  delete manifest.private;
  fs.mkdirSync(out);
  fs.mkdirSync(path.join(out, 'bin'));
  for (const file of ['install.js', 'README.md', 'bin/langspan.js']) {
    fs.copyFileSync(path.join(__dirname, file), path.join(out, file));
  }
  for (const file of ['LICENSE', 'NOTICE']) {
    fs.copyFileSync(path.join(__dirname, '..', '..', file), path.join(out, file));
  }
  fs.writeFileSync(path.join(out, 'package.json'), `${JSON.stringify(manifest, null, 2)}\n`);
  fs.writeFileSync(path.join(out, 'SHA256SUMS'), Object.values(archives).map(({ name, digest }) => `${digest}  ${name}\n`).join(''));
  console.log(`Staged langspan ${version} in ${out}. Publish it with: npm publish ${out}`);
} catch (error) {
  console.error(`langspan npm stage: ${error.message}`);
  process.exit(1);
}
