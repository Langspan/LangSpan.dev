'use strict';

const assert = require('node:assert/strict');
const { spawn, spawnSync } = require('node:child_process');
const crypto = require('node:crypto');
const { once } = require('node:events');
const fs = require('node:fs');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const { after, before, test } = require('node:test');

const PACKAGE = path.join(__dirname, '..');
const { MAX_ARCHIVE_BYTES, install, pinned } = require(path.join(PACKAGE, 'install.js'));
const PLATFORMS = [
  ['darwin', 'arm64', 'aarch64-apple-darwin'],
  ['darwin', 'x64', 'x86_64-apple-darwin'],
  ['linux', 'arm64', 'aarch64-unknown-linux-gnu'],
  ['linux', 'x64', 'x86_64-unknown-linux-gnu'],
];
const BINARY = `#!/bin/sh
printf '<%s>\\n' "$@"
[ "$1" = stdin ] && cat
[ "$1" = signal ] && kill -TERM $$
case "$1" in [0-9]*) exit "$1" ;; esac
`;

let base;
let server;
let url;
const requests = [];

const sha256 = (file) => crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');

function publish(folder, binary) {
  const release = path.join(base, folder, 'v9.9.9');
  fs.mkdirSync(release, { recursive: true });
  let sums = `${'0'.repeat(64)}  install.sh\n`;
  for (const [, , target] of PLATFORMS) {
    const stem = `langspan-v9.9.9-${target}`;
    const dir = path.join(base, `${folder}-src`, stem);
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, 'langspan'), binary, { mode: 0o755 });
    fs.writeFileSync(path.join(dir, 'README.md'), 'not installed\n');
    const packed = spawnSync('tar', ['-czf', path.join(release, `${stem}.tar.gz`), '-C', path.dirname(dir), stem]);
    assert.equal(packed.status, 0);
    sums += `${sha256(path.join(release, `${stem}.tar.gz`))}  ${stem}.tar.gz\n${'1'.repeat(64)}  ${stem}.cdx.json\n`;
  }
  return sums;
}

function staged(name, sums = path.join(base, 'SHA256SUMS')) {
  const out = path.join(base, name);
  const run = spawnSync(process.execPath, [path.join(PACKAGE, 'stage.js'), sums, out], { encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  return out;
}

function launch(root, args, options = {}) {
  return new Promise((resolve, reject) => {
    const { input, ...spawnOptions } = options;
    const child = spawn(process.execPath, [path.join(root, 'bin', 'langspan.js'), ...args], {
      stdio: ['pipe', 'pipe', 'pipe'],
      ...spawnOptions,
    });
    let stdout = '';
    let stderr = '';
    child.stdout.setEncoding('utf8');
    child.stderr.setEncoding('utf8');
    child.stdout.on('data', (chunk) => { stdout += chunk; });
    child.stderr.on('data', (chunk) => { stderr += chunk; });
    child.on('error', reject);
    child.on('close', (status, signal) => resolve({ status, signal, stdout, stderr }));
    if (input !== undefined) child.stdin.end(input);
    else child.stdin.end();
  });
}

before(async () => {
  base = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'langspan-npm-'));
  fs.writeFileSync(path.join(base, 'SHA256SUMS'), publish('release', BINARY));
  publish('altered', `${BINARY}echo altered\n`);
  for (const [folder, then] of [['starts', 'exit 1'], ['hangs', 'exec sleep 30']]) {
    const sums = publish(folder, `#!/bin/sh\nvendor=$(dirname "$0")/../..\necho "$* in place: $(ls "$vendor")" >> "$vendor/../first-start"\n${then}\n`);
    fs.writeFileSync(path.join(base, `SHA256SUMS-${folder}`), sums);
  }
  server = http.createServer((request, response) => {
    requests.push(request.url);
    fs.readFile(path.join(base, request.url), (error, bytes) => {
      response.writeHead(error ? 404 : 200).end(error ? 'not found' : bytes);
    });
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  url = `http://127.0.0.1:${server.address().port}`;
});

after(() => {
  server.close();
  server.closeAllConnections();
  fs.rmSync(base, { recursive: true, force: true });
});

test('each platform installs its pinned archive with one download, and the launcher passes arguments, input and exit status through', async () => {
  for (const [platform, arch, target] of PLATFORMS) {
    const root = staged(`ok-${target}`);
    requests.length = 0;
    const done = await install({ root, base: `${url}/release`, platform, arch });
    assert.deepEqual(requests, [`/release/v9.9.9/langspan-v9.9.9-${target}.tar.gz`]);
    assert.match(done, /SHA-256 matches this package's SHA256SUMS: [0-9a-f]{64}\n/);
    assert.deepEqual(fs.readdirSync(path.join(root, 'vendor')), ['langspan']);

    const run = await launch(root, ['7', 'two words', '', '--flag=*', '$HOME']);
    assert.equal(run.stdout, '<7>\n<two words>\n<>\n<--flag=*>\n<$HOME>\n');
    assert.equal(run.status, 7);
    const piped = await launch(root, ['stdin'], { input: 'a hook event' });
    assert.equal(piped.stdout, '<stdin>\na hook event');
    assert.equal(piped.status, 0);
  }
});

test('the binary is started once before it is put in place, and its failure is ignored', async () => {
  const root = staged('first-starts', path.join(base, 'SHA256SUMS-starts'));
  await install({ root, base: `${url}/starts`, platform: 'linux', arch: 'x64' });
  assert.equal(fs.readFileSync(path.join(root, 'first-start'), 'utf8'), '--version in place: \n');
  assert.deepEqual(fs.readdirSync(path.join(root, 'vendor')), ['langspan']);
});

test('a first start that hangs holds the install only for its limit', async () => {
  const root = staged('first-hangs', path.join(base, 'SHA256SUMS-hangs'));
  const since = Date.now();
  await install({ root, base: `${url}/hangs`, platform: 'linux', arch: 'x64', firstStartMs: 500 });
  assert.ok(Date.now() - since < 25000);
  assert.deepEqual(fs.readdirSync(path.join(root, 'vendor')), ['langspan']);
});

test('the launcher ends by the signal that ended the binary', async () => {
  const root = staged('signal');
  await install({ root, base: `${url}/release` });
  assert.equal((await launch(root, ['signal'])).signal, 'SIGTERM');
});

test('signals sent to the launcher terminate its child and determine its exit status', async () => {
  const root = staged('forward-signals');
  fs.mkdirSync(path.join(root, 'vendor'));
  fs.writeFileSync(path.join(root, 'vendor', 'langspan'), '#!/bin/sh\necho $$\nexec sleep 10\n', { mode: 0o755 });
  for (const signal of ['SIGTERM', 'SIGINT', 'SIGHUP']) {
    const shim = spawn(process.execPath, [path.join(root, 'bin', 'langspan.js')]);
    const exited = once(shim, 'exit');
    const { value: ready } = await shim.stdout[Symbol.asyncIterator]().next();
    const pid = Number(ready?.toString().trim());
    assert.ok(Number.isSafeInteger(pid) && pid > 0);
    try {
      assert.ok(shim.kill(signal));
      assert.deepEqual(await exited, [null, signal]);
      assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' }, 'child survived the launcher');
    } catch (error) {
      try {
        process.kill(pid, 'SIGKILL');
      } catch (cleanupError) {
        if (cleanupError.code !== 'ESRCH') throw cleanupError;
      }
      throw error;
    }
  }
});

test('a signal that arrives as the binary starts still ends it', async () => {
  const root = staged('early-signal');
  fs.mkdirSync(path.join(root, 'vendor'));
  fs.writeFileSync(path.join(root, 'vendor', 'langspan'), '#!/bin/sh\necho $$\nexec sleep 10\n', { mode: 0o755 });
  // Holds the launcher just after it starts the binary, where the signal lands.
  const hold = path.join(root, 'hold.js');
  fs.writeFileSync(hold, `const cp = require('node:child_process');
const { spawn } = cp;
cp.spawn = (...args) => {
  const child = spawn(...args);
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 500);
  return child;
};
`);
  const shim = spawn(process.execPath, ['--require', hold, path.join(root, 'bin', 'langspan.js')]);
  const exited = once(shim, 'exit');
  const { value: ready } = await shim.stdout[Symbol.asyncIterator]().next();
  const pid = Number(ready?.toString().trim());
  assert.ok(Number.isSafeInteger(pid) && pid > 0);
  try {
    assert.ok(shim.kill('SIGTERM'));
    assert.deepEqual(await exited, [null, 'SIGTERM']);
    assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' }, 'child survived the launcher');
  } finally {
    try {
      process.kill(pid, 'SIGKILL');
    } catch (cleanupError) {
      if (cleanupError.code !== 'ESRCH') throw cleanupError;
    }
  }
});

test('the launcher runs the real binary with its output and exit status', { skip: !process.env.LANGSPAN_BIN && 'LANGSPAN_BIN is not set' }, async () => {
  const root = staged('real');
  fs.mkdirSync(path.join(root, 'vendor'));
  fs.symlinkSync(process.env.LANGSPAN_BIN, path.join(root, 'vendor', 'langspan'));
  for (const args of [['--version'], ['no-such-command']]) {
    const direct = spawnSync(process.env.LANGSPAN_BIN, args, { encoding: 'utf8' });
    const run = await launch(root, args);
    assert.deepEqual([run.status, run.stdout, run.stderr], [direct.status, direct.stdout, direct.stderr]);
  }
  assert.notEqual((await launch(root, ['no-such-command'])).status, 0);
});

test('an archive that differs from the pinned digest installs nothing', async () => {
  const root = staged('altered-root');
  await assert.rejects(install({ root, base: `${url}/altered` }), /does not match the one this package pins; nothing was installed/);
  assert.equal(fs.existsSync(path.join(root, 'vendor')), false);
  assert.equal((await launch(root, ['status'])).status, 127);
});

test('a failed download, or one over the size bound, installs nothing', async () => {
  const root = staged('failed');
  await assert.rejects(install({ root, base: `${url}/missing` }), /could not download http:.*\/missing\/v9\.9\.9\/.* \(HTTP 404\); nothing was installed/);
  await assert.rejects(install({ root, base: `${url}/release`, maxBytes: 16 }), /it is more than 16 bytes\); nothing was installed/);
  const closed = http.createServer();
  await new Promise((resolve) => closed.listen(0, '127.0.0.1', resolve));
  const { port } = closed.address();
  await new Promise((resolve) => closed.close(resolve));
  await assert.rejects(install({ root, base: `http://127.0.0.1:${port}` }), /could not download .* \(ECONNREFUSED\)/);
  assert.equal(fs.existsSync(path.join(root, 'vendor')), false);
});

test('an unsupported platform downloads nothing', async () => {
  const root = staged('platform');
  requests.length = 0;
  await assert.rejects(install({ root, base: `${url}/release`, platform: 'win32', arch: 'x64' }), /no LangSpan release for this platform \(win32 x64\)/);
  await assert.rejects(install({ root, base: `${url}/release`, platform: 'linux', arch: 'riscv64' }), /build-from-source/);
  assert.deepEqual(requests, []);
});

test('the install script of an unstaged package fails without a download', () => {
  const root = path.join(base, 'unstaged');
  fs.mkdirSync(root);
  fs.copyFileSync(path.join(PACKAGE, 'install.js'), path.join(root, 'install.js'));
  const run = spawnSync(process.execPath, [path.join(root, 'install.js')], { encoding: 'utf8' });
  assert.equal(run.status, 1);
  assert.match(run.stderr, /^langspan npm install: this package holds no SHA256SUMS/);
  assert.deepEqual(fs.readdirSync(root), ['install.js']);
});

test('the launcher without a binary says how to install it', async () => {
  const run = await launch(staged('no-binary'), ['status']);
  assert.equal(run.status, 127);
  assert.match(run.stderr, /could not run .*vendor\/langspan \(ENOENT\)[^]*npm rebuild langspan/);
});

test('the staged package holds the launcher, the install script and the four pinned digests, and nothing else', () => {
  const root = staged('contents');
  assert.deepEqual(fs.readdirSync(root, { recursive: true }).sort(), ['LICENSE', 'NOTICE', 'README.md', 'SHA256SUMS', 'bin', 'bin/langspan.js', 'install.js', 'package.json']);
  const manifest = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
  assert.equal(manifest.version, '9.9.9');
  assert.equal(manifest.private, undefined);
  assert.equal(JSON.parse(fs.readFileSync(path.join(PACKAGE, 'package.json'), 'utf8')).private, true);
  for (const key of ['dependencies', 'optionalDependencies', 'peerDependencies']) assert.equal(manifest[key], undefined);
  assert.deepEqual(manifest.scripts, { postinstall: 'node install.js' });
  const lines = fs.readFileSync(path.join(root, 'SHA256SUMS'), 'utf8').trimEnd().split('\n');
  assert.deepEqual(lines.map((line) => line.slice(66)), PLATFORMS.map(([, , target]) => `langspan-v9.9.9-${target}.tar.gz`));
});

test('staging refuses checksums that are not one whole release', () => {
  const sums = fs.readFileSync(path.join(base, 'SHA256SUMS'), 'utf8');
  const digest = 'a'.repeat(64);
  const cases = [
    [sums.replace(/^.*x86_64-apple-darwin\.tar\.gz\n/m, ''), /lists no archive for x86_64-apple-darwin/],
    [sums.replace('langspan-v9.9.9-x86_64-apple-darwin.tar.gz', 'langspan-v9.9.8-x86_64-apple-darwin.tar.gz'), /archives of 2 versions/],
    [`${sums}${digest}  langspan-v9.9.9-x86_64-apple-darwin.tar.gz\n`, /lists two archives for x86_64-apple-darwin/],
    [sums.replace('langspan-v9.9.9-x86_64-apple-darwin.tar.gz', '../langspan-v9.9.9-x86_64-apple-darwin.tar.gz'), /lists no archive for x86_64-apple-darwin/],
  ];
  for (const [index, [text, says]] of cases.entries()) {
    assert.throws(() => pinned(text), says);
    const file = path.join(base, `bad-${index}`);
    fs.writeFileSync(file, text);
    const run = spawnSync(process.execPath, [path.join(PACKAGE, 'stage.js'), file, `${file}-out`], { encoding: 'utf8' });
    assert.equal(run.status, 1);
    assert.match(run.stderr, /^langspan npm stage: SHA256SUMS lists/);
    assert.equal(fs.existsSync(`${file}-out`), false);
  }
});

function listing(version) {
  let sums = `${'0'.repeat(64)}  install.sh\n`;
  for (const [index, [, , target]] of PLATFORMS.entries()) {
    sums += `${String(index).repeat(64)}  langspan-v${version}-${target}.tar.gz\n${'f'.repeat(64)}  langspan-v${version}-${target}.cdx.json\n`;
  }
  return sums;
}

test('a release or prerelease listing pins its version and each target archive', () => {
  for (const version of ['9.9.9', '0.54.1-next.20261210153000.ab12cd3', '0.54.1-next.20261210153000.gab12cd3', '1.0.0-rc-aarch64.1']) {
    const { version: pinnedVersion, archives } = pinned(listing(version));
    assert.equal(pinnedVersion, version);
    assert.deepEqual(
      archives,
      Object.fromEntries(PLATFORMS.map(([, , target], index) => [target, { name: `langspan-v${version}-${target}.tar.gz`, digest: String(index).repeat(64) }])),
    );
  }
  const file = path.join(base, 'next-SHA256SUMS');
  fs.writeFileSync(file, listing('0.54.1-next.20261210153000.ab12cd3'));
  const manifest = JSON.parse(fs.readFileSync(path.join(staged('next', file), 'package.json'), 'utf8'));
  assert.equal(manifest.version, '0.54.1-next.20261210153000.ab12cd3');
});

test('a malformed version in an archive name is not pinned', () => {
  const good = 'langspan-v0.54.1-next.1-x86_64-apple-darwin.tar.gz';
  const sums = listing('0.54.1-next.1');
  for (const bad of ['langspan-v0.54.1--x86_64-apple-darwin.tar.gz', 'langspan-v0.54.1-next..1-x86_64-apple-darwin.tar.gz', 'langspan-v0.54.1-next.-x86_64-apple-darwin.tar.gz', 'langspan-v0.54.1-ne/xt.1-x86_64-apple-darwin.tar.gz', 'langspan-v0.54.1-next_1-x86_64-apple-darwin.tar.gz', 'langspan-v0.54.1-next.01-x86_64-apple-darwin.tar.gz','langspan-v0.54-next.1-x86_64-apple-darwin.tar.gz', 'langspan-v0.54.1+build.1-x86_64-apple-darwin.tar.gz', 'langspan-v0.54.1-next.1-x86_64-apple-darwin.tar.gz.sig']) {
    assert.throws(() => pinned(sums.replace(good, bad)), /lists no archive for x86_64-apple-darwin/, bad);
  }
});

test('an archive for another target counts toward the one version a listing may have', () => {
  const extra = (name) => `${'a'.repeat(64)}  ${name}\n`;
  for (const [version, other] of [['9.9.9', '6.6.6'], ['9.9.9', '9.9.9-next.1'], ['0.54.1-next.1', '0.54.1-next.2'], ['0.54.1-next.1', '0.54.1']]) {
    assert.throws(() => pinned(listing(version) + extra(`langspan-v${other}-riscv64gc-unknown-linux-gnu.tar.gz`)), /archives of 2 versions/, `${version} with ${other}`);
    assert.equal(pinned(listing(version) + extra(`langspan-v${version}-riscv64gc-unknown-linux-gnu.tar.gz`)).version, version);
  }
});

test('MAX_ARCHIVE_BYTES matches scripts/install.sh', () => {
  const installer = fs.readFileSync(path.join(PACKAGE, '..', '..', 'scripts', 'install.sh'), 'utf8');
  const match = installer.match(/download "\$base\/\$archive" "\$tmp\/\$archive" (\d+)/);
  assert.ok(match, 'scripts/install.sh must pass the archive byte bound to download');
  assert.equal(MAX_ARCHIVE_BYTES, Number(match[1]));
});
