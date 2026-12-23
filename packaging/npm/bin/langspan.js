#!/usr/bin/env node
'use strict';

const { spawn } = require('node:child_process');
const os = require('node:os');
const path = require('node:path');

const binary = path.join(__dirname, '..', 'vendor', 'langspan');
const signals = ['SIGINT', 'SIGTERM', 'SIGHUP'];
let child;
const forward = (signal) => child.kill(signal);
// Listen before the binary starts: a signal in between would end only the launcher.
for (const signal of signals) process.on(signal, forward);
child = spawn(binary, process.argv.slice(2), { stdio: 'inherit' });

child.once('error', (error) => {
  console.error(
    `langspan: could not run ${binary} (${error.code || error.message}).\n` +
      "  If the file is missing, this package's install script did not run or failed:\n" +
      '  run `npm rebuild langspan`, without --ignore-scripts.\n' +
      '  If it exists, this system cannot run it: releases need macOS, or Linux with glibc 2.35 or later.',
  );
  process.exit(127);
});
child.once('exit', (status, signal) => {
  for (const name of signals) process.off(name, forward);
  if (signal) {
    process.kill(process.pid, signal);
    // Reached only when that signal does not end node: exit as a shell would.
    setTimeout(() => process.exit(128 + (os.constants.signals[signal] || 0)), 1000);
  } else {
    process.exitCode = status;
  }
});
