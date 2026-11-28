#!/usr/bin/env node
// Runs the langspan binary this package's install step checked, with the
// same arguments and standard streams, and ends as it ended: the same exit
// status, or the same signal. It does nothing else.
'use strict';

const { spawnSync } = require('node:child_process');
const os = require('node:os');
const path = require('node:path');

const binary = path.join(__dirname, '..', 'vendor', 'langspan');
const result = spawnSync(binary, process.argv.slice(2), { stdio: 'inherit' });
if (result.error) {
  console.error(
    `langspan: could not run ${binary} (${result.error.code || result.error.message}).\n` +
      "  If the file is missing, this package's install script did not run or failed:\n" +
      '  run `npm rebuild langspan`, without --ignore-scripts.\n' +
      '  If it exists, this system cannot run it: releases need macOS, or Linux with glibc 2.35 or later.',
  );
  process.exit(127);
}
if (result.signal) {
  process.kill(process.pid, result.signal);
  // Reached only when that signal does not end node: exit as a shell would.
  setTimeout(() => process.exit(128 + (os.constants.signals[result.signal] || 0)), 1000);
} else {
  process.exit(result.status);
}
