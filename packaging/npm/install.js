#!/usr/bin/env node
// Install step of the `langspan` npm package. It downloads the release
// archive for this platform, checks its SHA-256 against the one this package
// pins (the SHA256SUMS file beside this script, written when the package was
// staged from the release), and puts the binary in vendor/langspan.
//
// The archive is the only download, and nothing is sent. The script runs no
// `langspan` command and writes nothing outside this package's folder.
'use strict';

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const REPO = 'https://github.com/Langspan/LangSpan.dev';
const TARGETS = {
  'darwin arm64': 'aarch64-apple-darwin',
  'darwin x64': 'x86_64-apple-darwin',
  'linux arm64': 'aarch64-unknown-linux-gnu',
  'linux x64': 'x86_64-unknown-linux-gnu',
};
// The bounds scripts/install.sh uses.
const MAX_ARCHIVE_BYTES = 268435456;
const DOWNLOAD_MS = 600000;
const EXTRACT_MS = 60000;
// One archive line of SHA256SUMS. The name can hold no path separator.
const ARCHIVE_LINE = /^([0-9a-f]{64}) [ *](langspan-v(\d+\.\d+\.\d+)-([a-z0-9_]+(?:-[a-z0-9_]+)*)\.tar\.gz)$/;

/**
 * The archives a SHA256SUMS text pins: exactly one per release target, all
 * of one version. Other lines (SBOMs, install.sh) are not archives.
 */
function pinned(sums) {
  const archives = {};
  const versions = new Set();
  for (const line of sums.split('\n')) {
    const match = ARCHIVE_LINE.exec(line);
    if (!match) continue;
    const [, digest, name, version, target] = match;
    if (archives[target]) throw new Error(`SHA256SUMS lists two archives for ${target}; it must list one.`);
    archives[target] = { name, digest };
    versions.add(version);
  }
  for (const target of Object.values(TARGETS)) {
    if (!archives[target]) throw new Error(`SHA256SUMS lists no archive for ${target}; use the SHA256SUMS of a published release.`);
  }
  if (versions.size !== 1) throw new Error(`SHA256SUMS lists archives of ${versions.size} versions; it must list one release.`);
  return { version: [...versions][0], archives };
}

/** The bytes at `url`, at most `maxBytes` of them. */
async function download(url, maxBytes) {
  const chunks = [];
  let size = 0;
  try {
    const response = await fetch(url, { signal: AbortSignal.timeout(DOWNLOAD_MS) });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    for await (const chunk of response.body) {
      size += chunk.length;
      if (size > maxBytes) throw new Error(`it is more than ${maxBytes} bytes`);
      chunks.push(chunk);
    }
  } catch (error) {
    const why = (error.cause && (error.cause.code || error.cause.message)) || error.message;
    throw new Error(
      `could not download ${url} (${why}); nothing was installed.\n` +
        `  Check your network connection and that the release exists: ${REPO}/releases\n` +
        `  Then run the install again, or use the install script: ${REPO}/blob/main/docs/install.md`,
    );
  }
  return Buffer.concat(chunks);
}

/**
 * Installs the binary for `platform` and `arch` into `root`/vendor/langspan
 * from the release under `base`, and returns what it did. The package's
 * pinned digest, not the transport, decides whether the archive is installed.
 */
async function install({ root, base = `${REPO}/releases/download`, platform = process.platform, arch = process.arch, maxBytes = MAX_ARCHIVE_BYTES }) {
  const target = TARGETS[`${platform} ${arch}`];
  if (!target) {
    throw new Error(
      `no LangSpan release for this platform (${platform} ${arch}).\n` +
        '  Releases cover macOS and Linux (glibc 2.35 or later), on arm64 and x64.\n' +
        `  To build from source, see ${REPO}/blob/main/docs/install.md#build-from-source`,
    );
  }
  let sums;
  try {
    sums = fs.readFileSync(path.join(root, 'SHA256SUMS'), 'utf8');
  } catch {
    throw new Error(
      'this package holds no SHA256SUMS, so it was not staged from a release.\n' +
        '  Install the published package instead: npm install langspan',
    );
  }
  const { version, archives } = pinned(sums);
  const { name, digest } = archives[target];
  const url = `${base}/v${version}/${name}`;
  const bytes = await download(url, maxBytes);
  const actual = crypto.createHash('sha256').update(bytes).digest('hex');
  if (actual !== digest) {
    throw new Error(
      `the checksum of ${name} does not match the one this package pins; nothing was installed.\n` +
        `  expected ${digest}\n  got      ${actual}\n` +
        '  The download is incomplete or was altered. Run the install again;\n' +
        `  if it fails the same way, report it at ${REPO}/issues`,
    );
  }
  const vendor = path.join(root, 'vendor');
  fs.mkdirSync(vendor, { recursive: true });
  const unpack = fs.mkdtempSync(path.join(vendor, '.unpack-'));
  try {
    const archive = path.join(unpack, name);
    const stem = name.slice(0, -'.tar.gz'.length);
    fs.writeFileSync(archive, bytes);
    const tar = spawnSync('tar', ['-xzf', archive, '-C', unpack, `${stem}/langspan`], { timeout: EXTRACT_MS, stdio: 'ignore' });
    const binary = path.join(unpack, stem, 'langspan');
    if (tar.error || tar.status !== 0 || !fs.lstatSync(binary, { throwIfNoEntry: false })?.isFile()) {
      throw new Error(
        `could not extract langspan from ${name} with tar; nothing was installed.\n` +
          `  Check that tar is installed and run the install again; if it fails the same way, report it at ${REPO}/issues`,
      );
    }
    fs.chmodSync(binary, 0o755);
    // A rename, so a failed install never leaves a partial binary.
    fs.renameSync(binary, path.join(vendor, 'langspan'));
  } finally {
    fs.rmSync(unpack, { recursive: true, force: true });
  }
  return `Downloaded ${url}\nSHA-256 matches this package's SHA256SUMS: ${actual}\nInstalled ${path.join(vendor, 'langspan')}`;
}

if (require.main === module) {
  install({ root: __dirname }).then(
    (done) => {
      console.log(done);
      if (process.env.npm_config_global === 'true') {
        console.log('To connect your coding agents, run: langspan');
      }
    },
    (error) => {
      console.error(`langspan npm install: ${error.message}`);
      process.exitCode = 1;
    },
  );
}

module.exports = { install, pinned };
