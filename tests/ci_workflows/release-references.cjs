const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const Module = require('node:module');
const test = require('node:test');

const entry = path.resolve(process.argv[2], 'dist/index.js');
const bundle = new Module(entry);
const source = fs.readFileSync(entry, 'utf8');
const exportedMain = /^exports\.main = main;$/m;
assert.match(source, exportedMain);
bundle._compile(source.replace(exportedMain, 'exports.Manifest = release_please_1.Manifest;'), entry);
const { Manifest } = bundle.exports;
const issue = n => `[#${n}](https://github.com/example/project/issues/${n})`;

function repository(message) {
  const commits = [{sha: '123456789', message, files: ['Cargo.toml']}];
  let open;
  const github = {
    repository: {owner: 'example', repo: 'project', defaultBranch: 'main'},
    getFileJson: file => JSON.parse(fs.readFileSync(file, 'utf8')),
    getFileContentsOnBranch: () => ({parsedContent: '[package]\nname = "example"\nversion = "0.1.0"'}),
    releaseIterator: () => [],
    tagIterator: () => [],
    mergeCommitIterator: () => commits,
    pullRequestIterator: (_, state) => state === 'OPEN' && open ? [open] : [],
    createPullRequest: pr => {
      assert.equal(open, undefined);
      open = {...pr, number: 1};
      return open;
    },
    updatePullRequest: (number, pr) => {
      assert.equal(number, open.number);
      open = {...open, body: pr.body.toString()};
      return open;
    },
  };
  return {
    commits,
    async generate() {
      const manifest = await Manifest.fromManifest(github, 'main');
      await manifest.createPullRequests();
      return open;
    },
  };
}

for (const [message, expected] of [
  ['fix: partial\n\nRefs #123', `, Refs ${issue(123)}`],
  ['fix: follow up (#123)', `* follow up (${issue(123)})`],
  ...['Fix', 'Fixes', 'Fixed', 'Close', 'Closes', 'Closed', 'Resolve', 'Resolves', 'Resolved']
    .map(action => [`fix: finish\n\n${action} #123`, `, ${action} ${issue(123)}`]),
  ['fix: partial\n\nRefs #123\nFixes #456', `, Refs ${issue(123)}, Fixes ${issue(456)}`],
  ['fix: partial\n\nRefs #123 and Fixes #456', `, Refs ${issue(123)}, Fixes ${issue(456)}`],
  ['fix: partial\n\nRefs #123, Fixes #456', `, Refs ${issue(123)}, Fixes ${issue(456)}`],
  ['fix: partial\n\nFixes #456, #123', `, Fixes ${issue(456)}, Refs ${issue(123)}`],
  ['fix: finish (#123)\n\nFixes #123', `, Fixes ${issue(123)}`],
]) {
  test(message.replaceAll('\n', ' '), async () => {
    const {body} = await repository(message).generate();
    assert.ok(body.includes(expected), body);
    if (!/\b(?:fix(?:es|ed)?|clos(?:e|es|ed)|resolv(?:e|es|ed)) #123/i.test(message)) {
      assert.doesNotMatch(body, /\b(?:fix(?:es|ed)?|close[sd]?|resolve[sd]?)\s+\[?#123\b/i);
    }
  });
}

for (const body of ['#123', 'See the example below\n#123\nfor details.', '```text\n#123\n```']) {
  test(`bare body reference adds no directive: ${body}`, async () => {
    const pr = await repository(`fix: follow up\n\n${body}`).generate();
    assert.ok(pr.body.includes('* follow up'), pr.body);
    assert.doesNotMatch(pr.body, /#123\b/);
  });
}

test('regenerate the same open release PR after another commit', async () => {
  const repo = repository('fix: partial\n\nRefs #123');
  const first = await repo.generate();
  first.body = first.body.replace(`Refs ${issue(123)}`, `closes ${issue(123)}`);
  assert.ok(first.body.includes(`closes ${issue(123)}`));
  repo.commits.unshift({sha: 'abcdef123', message: 'fix: finish\n\nResolves #456', files: ['Cargo.toml']});
  const regenerated = await repo.generate();
  assert.equal(regenerated.number, first.number);
  assert.ok(regenerated.body.includes(`, Refs ${issue(123)}`), regenerated.body);
  assert.ok(regenerated.body.includes(`, Resolves ${issue(456)}`), regenerated.body);
  assert.doesNotMatch(regenerated.body, /closes \[#123\]/i);
  assert.equal(await repo.generate(), regenerated);
});
