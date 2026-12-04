#!/usr/bin/env node
// Browser checks for `langspan dashboard`: the real binary, a real daemon,
// real hooks and a real headless browser that speaks the DevTools protocol,
// driven with Node's own WebSocket. No npm dependencies.
//
//   node scripts/dashboard-browser-check.mjs --binary target/debug/langspan \
//     --browser /path/to/browser [--out DIR] [--axe path/to/axe.min.js] [--docs DIR]
//   node scripts/dashboard-browser-check.mjs ... --state-dir DIR --screens-only
//
// Without --state-dir it builds its own coordinator in a temporary
// directory, with hostile task, path and message text, and checks the live
// page (polling, token, 401, 403, a restarted dashboard, 503, stale view,
// selection, focus and scroll
// across refreshes) and the --demo page at 390, 820, 1024, 1280 and 1680 px
// in the light and dark themes: no page errors, no request beyond the page's
// own origin, no page-level horizontal overflow, and accessibility rules
// (names, labels, headings, unique IDs, text contrast). With --axe it also
// runs axe-core's rules. With --state-dir it only reads that coordinator,
// through `langspan dashboard`, and saves screenshots; it never writes there.
// Screenshots never show the URL, so they never show the token.
// Requires Node 22 or later (global WebSocket).

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const args = Object.fromEntries(process.argv.slice(2).reduce((pairs, arg, i, all) => {
  if (arg.startsWith('--')) pairs.push([arg.slice(2), all[i + 1] && !all[i + 1].startsWith('--') ? all[i + 1] : true]);
  return pairs;
}, []));
const binary = path.resolve(args.binary || 'target/debug/langspan');
const browserPath = args.browser || process.env.LANGSPAN_BROWSER;
const out = path.resolve(args.out || 'target/dashboard-browser');
const WIDTHS = [390, 820, 1024, 1280, 1680];
const THEMES = ['light', 'dark'];
if (!browserPath) fail('pass --browser PATH or set LANGSPAN_BROWSER to a browser executable with the DevTools protocol');
if (typeof WebSocket !== 'function') fail('Node 22 or later is required for its WebSocket');
fs.mkdirSync(out, { recursive: true });

const failures = [];
const children = [];
let base = null;
function fail(message) { console.error('dashboard-browser-check: ' + message); process.exit(2); }
function check(ok, what) {
  console.log((ok ? 'ok   ' : 'FAIL ') + what);
  if (!ok) failures.push(what);
}
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function until(what, probe, ms = 10000) {
  const deadline = Date.now() + ms;
  for (;;) {
    const value = await probe();
    if (value) return value;
    if (Date.now() > deadline) throw new Error('timed out waiting for ' + what);
    await sleep(100);
  }
}
function cleanup() {
  for (const child of children) { try { child.kill('SIGKILL'); } catch { /* gone */ } }
  if (base) fs.rmSync(base, { recursive: true, force: true });
}
process.on('exit', cleanup);
process.on('SIGINT', () => process.exit(130));

// ---- A real coordinator with hostile data -------------------------------
const HOSTILE = '<img src=x onerror="window.__pwned=1"><script>window.__pwned=2</script> & </title>';
const HOSTILE_FILE = '<b onclick=alert(1)>&"q".txt';
function git(root, ...rest) {
  const run = spawnSync('git', ['-C', root, '-c', 'user.name=LangSpan test', '-c', 'user.email=test@example.invalid', ...rest]);
  if (run.status !== 0) fail('git ' + rest.join(' ') + ': ' + run.stderr);
}
function hook(stateDir, root, vendor, event, workspace = 'work') {
  const run = spawnSync(binary, ['hook', vendor, '--state-dir', stateDir, '--workspace', workspace, '--root', root],
    { input: JSON.stringify(event) });
  if (run.status !== 0) fail('hook failed: ' + run.stderr);
}
async function coordinator() {
  base = fs.mkdtempSync(path.join(os.tmpdir(), 'ls-browser-'));
  fs.chmodSync(base, 0o700);
  const stateDir = path.join(base, 'state');
  const root = path.join(base, 'work');
  fs.mkdirSync(root);
  const LANE_FILES = [0, 1, 2, 3, 4, 5].map((i) => 'lane' + i + '.txt');
  for (const file of ['a.txt', 'b.txt', HOSTILE_FILE, ...LANE_FILES]) fs.writeFileSync(path.join(root, file), 'hello\n');
  git(root, 'init', '--quiet', '--initial-branch=main');
  git(root, 'add', '.');
  git(root, 'commit', '--quiet', '-m', 'fixture');
  const daemon = spawn(binary, ['daemon', '--state-dir', stateDir], { stdio: 'ignore' });
  children.push(daemon);
  await until('the daemon', () => spawnSync(binary, ['status', '--state-dir', stateDir]).status === 0);
  const claude = '00000000-0000-4000-8000-00000000000a';
  hook(stateDir, root, 'claude-code', { session_id: claude, transcript_path: '/dev/null', cwd: root, hook_event_name: 'UserPromptSubmit', prompt: HOSTILE });
  const patch = (session, call, file) => ({
    session_id: session, turn_id: 'turn', transcript_path: null, cwd: root, hook_event_name: 'PreToolUse', model: 'example',
    permission_mode: 'default', tool_name: 'apply_patch', tool_use_id: call,
    tool_input: { command: '*** Begin Patch\n*** Update File: ' + file + '\n@@\n-hello\n+hi\n*** End Patch' },
  });
  hook(stateDir, root, 'codex', patch('11111111-0000-4000-8000-00000000000b', 'c1', HOSTILE_FILE));
  hook(stateDir, root, 'codex', patch('22222222-0000-4000-8000-00000000000c', 'c2', HOSTILE_FILE));
  // Six more sessions finish an edit each, before a.txt's newer work, so the
  // Live canvas has more lanes than it shows at once and the wheel scrolls them.
  LANE_FILES.forEach((file, i) => {
    const session = '4444444' + i + '-0000-4000-8000-00000000000e';
    hook(stateDir, root, 'codex', patch(session, 'l' + i, file));
    fs.writeFileSync(path.join(root, file), 'hi\n');
    hook(stateDir, root, 'codex', { ...patch(session, 'l' + i, file), hook_event_name: 'PostToolUse',
      tool_response: 'Success. Updated the following files:\nM ' + file + '\n' });
  });
  hook(stateDir, root, 'codex', patch('11111111-0000-4000-8000-00000000000b', 'c3', 'a.txt'));
  // A finished edit is a timed step, so a.txt has a Live card; a lease alone has none.
  fs.writeFileSync(path.join(root, 'a.txt'), 'hi\n');
  hook(stateDir, root, 'codex', { ...patch('11111111-0000-4000-8000-00000000000b', 'c3', 'a.txt'), hook_event_name: 'PostToolUse',
    tool_response: 'Success. Updated the following files:\nM a.txt\n' });
  // And held again, so the Files matrix lists it as a signal.
  hook(stateDir, root, 'codex', patch('11111111-0000-4000-8000-00000000000b', 'c4', 'a.txt'));
  // An unrelated repository with the same relative path: its note must not
  // appear in the inspector for this repository's a.txt.
  const other = path.join(base, 'other');
  fs.mkdirSync(other);
  fs.writeFileSync(path.join(other, 'a.txt'), 'hello\n');
  git(other, 'init', '--quiet', '--initial-branch=main');
  git(other, 'add', '.');
  git(other, 'commit', '--quiet', '-m', 'fixture');
  hook(stateDir, other, 'claude-code', { session_id: '33333333-0000-4000-8000-00000000000d', transcript_path: '/dev/null', cwd: other,
    hook_event_name: 'UserPromptSubmit', prompt: 'other work' }, 'other');
  // Request IDs are index-based: a request ID admits only ASCII letters,
  // digits, dots, underscores and hyphens, and the hostile file name has others.
  for (const [i, command] of [['message', 'work', HOSTILE, HOSTILE_FILE], ['remember', 'work', HOSTILE, HOSTILE_FILE],
    ['remember', 'work', 'NOTE-HERE', 'a.txt'], ['remember', 'other', 'NOTE-OTHER-REPO', 'a.txt']].entries()) {
    const run = spawnSync(binary, ['--state-dir', stateDir, ...command, '--request-id', 'browser-fixture-' + i]);
    if (run.status !== 0) {
      fail(command.slice(0, 2).join(' ') + ' failed (status ' + run.status + ', signal ' + run.signal + (run.error ? ', ' + run.error.message : '')
        + '): ' + run.stderr + run.stdout);
    }
  }
  // The Value view reads this repository's history and this empty Claude
  // Code folder, never the machine's own transcripts.
  fs.mkdirSync(path.join(base, 'claude', 'projects'), { recursive: true });
  return { stateDir, daemon, value: ['--root', root, '--onto', 'main'] };
}
async function dashboard(stateDir, demo, listen = '127.0.0.1:0', more = []) {
  const child = spawn(binary, ['dashboard', '--listen', listen, '--state-dir', stateDir, ...more, ...(demo ? ['--demo'] : [])],
    { stdio: ['ignore', 'pipe', 'ignore'], env: base ? { ...process.env, CLAUDE_CONFIG_DIR: path.join(base, 'claude') } : process.env });
  children.push(child);
  let line = '';
  const url = await until('the dashboard URL', async () => {
    const chunk = child.stdout.read();
    if (chunk) line += chunk;
    return line.includes('\n') ? line.trim() : null;
  });
  return { url, origin: new URL(url).origin, child };
}

// ---- A headless browser over the DevTools protocol ---------------------------
async function browser() {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'ls-browser-profile-'));
  const proc = spawn(browserPath, ['--headless=new', '--remote-debugging-port=0', '--user-data-dir=' + profile,
    '--no-first-run', '--no-default-browser-check', '--disable-extensions', '--disable-background-networking',
    '--disable-sync', '--disable-component-update', '--hide-scrollbars', 'about:blank'], { stdio: 'ignore' });
  children.push(proc);
  const portFile = path.join(profile, 'DevToolsActivePort');
  const [port, wsPath] = (await until('the browser', () => fs.existsSync(portFile) && fs.readFileSync(portFile, 'utf8').split('\n')[1]
    ? fs.readFileSync(portFile, 'utf8').split('\n') : null, 20000));
  const ws = new WebSocket('ws://127.0.0.1:' + port + wsPath);
  await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; });
  let next = 1;
  const pending = new Map();
  const listeners = [];
  ws.onmessage = (event) => {
    const message = JSON.parse(event.data);
    if (message.id && pending.has(message.id)) {
      const { resolve, reject } = pending.get(message.id);
      pending.delete(message.id);
      if (message.error) reject(new Error(JSON.stringify(message.error))); else resolve(message.result);
    } else if (message.method) {
      for (const listener of listeners) listener(message);
    }
  };
  const send = (method, params = {}, sessionId) => new Promise((resolve, reject) => {
    const id = next++;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
  });
  return { send, listeners, close: () => { ws.close(); proc.kill('SIGKILL'); fs.rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); } };
}
async function page(b, origin) {
  const { targetId } = await b.send('Target.createTarget', { url: 'about:blank' });
  const { sessionId } = await b.send('Target.attachToTarget', { targetId, flatten: true });
  const p = { sessionId, requests: [], errors: [], console: [] };
  p.send = (method, params) => b.send(method, params, sessionId);
  b.listeners.push((m) => {
    if (m.sessionId !== sessionId) return;
    if (m.method === 'Network.requestWillBeSent') p.requests.push(m.params.request.url);
    if (m.method === 'Runtime.exceptionThrown') p.errors.push(m.params.exceptionDetails.exception?.description || m.params.exceptionDetails.text);
    if (m.method === 'Log.entryAdded' && m.params.entry.level === 'error') p.console.push(m.params.entry.text);
    if (m.method === 'Runtime.consoleAPICalled' && m.params.type === 'error') p.console.push(JSON.stringify(m.params.args.map((a) => a.value)));
  });
  for (const domain of ['Page', 'Runtime', 'Network', 'Log']) await p.send(domain + '.enable');
  p.eval = async (expression) => {
    const result = await p.send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description || result.exceptionDetails.text);
    return result.result.value;
  };
  p.size = async (width, theme) => {
    await p.send('Emulation.setDeviceMetricsOverride', { width, height: 900, deviceScaleFactor: 1, mobile: width < 768 });
    await p.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: theme }, { name: 'prefers-reduced-motion', value: 'reduce' }] });
  };
  p.go = async (url) => {
    await p.send('Page.navigate', { url });
    await until('the page', () => p.eval("document.readyState === 'complete'"));
  };
  p.shot = async (file, maxHeight = 6000) => {
    const { cssContentSize } = await p.send('Page.getLayoutMetrics');
    const shot = await p.send('Page.captureScreenshot', { format: 'png', captureBeyondViewport: true,
      clip: { x: 0, y: 0, width: Math.ceil(cssContentSize.width), height: Math.min(Math.ceil(cssContentSize.height), maxHeight), scale: 1 } });
    fs.writeFileSync(path.join(out, file), Buffer.from(shot.data, 'base64'));
  };
  p.foreign = () => p.requests.filter((url) => !url.startsWith(origin + '/') && !url.startsWith('data:') && url !== 'about:blank');
  return p;
}

// ---- Accessibility and layout rules run in the page ---------------------------
const AUDIT = String.raw`(() => {
  const problems = [];
  const visible = (el) => { const r = el.getBoundingClientRect(); const s = getComputedStyle(el); return r.width > 0 && r.height > 0 && s.visibility !== 'hidden' && s.display !== 'none'; };
  const name = (el) => (el.getAttribute('aria-label') || el.textContent || '').trim()
    || (el.id && document.querySelector('label[for="' + el.id + '"]')?.textContent.trim()) || el.getAttribute('title') || el.getAttribute('placeholder');
  for (const el of document.querySelectorAll('button, input, select, a, [tabindex]')) {
    if (!name(el) && !(el.getAttribute('aria-labelledby'))) problems.push('no accessible name: ' + el.outerHTML.slice(0, 80));
  }
  for (const el of document.querySelectorAll('input, select')) {
    if (!(el.id && document.querySelector('label[for="' + el.id + '"]')) && !el.getAttribute('aria-label')) problems.push('no label: #' + el.id);
  }
  const ids = [...document.querySelectorAll('[id]')].map((el) => el.id);
  for (const id of new Set(ids)) if (ids.filter((x) => x === id).length > 1) problems.push('duplicate id: ' + id);
  if (document.querySelectorAll('h1').length !== 1) problems.push('expected one h1');
  let level = 0;
  for (const h of document.querySelectorAll('h1, h2, h3, h4')) { const n = Number(h.tagName[1]); if (n > level + 1) problems.push('heading skips to ' + h.tagName + ': ' + h.textContent.slice(0, 40)); level = n; }
  if (!document.documentElement.lang) problems.push('no lang');
  if (!document.querySelector('main')) problems.push('no main landmark');
  const parse = (c) => { const m = c.match(/rgba?\(([^)]+)\)/); if (!m) return null; const p = m[1].split(',').map(Number); return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 }; };
  const lum = ({ r, g, b }) => { const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b); };
  const background = (el) => { for (let n = el; n; n = n.parentElement) { const c = parse(getComputedStyle(n).backgroundColor); if (c && c.a > 0.5) return c; } return parse(getComputedStyle(document.body).backgroundColor); };
  let checked = 0;
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const seen = new Set();
  // A closed disclosure draws only its summary. Chrome still lays out the
  // rest when asked but skips its style updates, so its colours there can
  // be the previous theme's.
  const shut = (el) => { const d = el.closest('details:not([open])'); return d !== null && el.closest('summary')?.parentElement !== d; };
  while (walker.nextNode()) {
    const el = walker.currentNode.parentElement;
    if (!el || seen.has(el) || !walker.currentNode.textContent.trim() || !visible(el) || shut(el) || el.closest('.is-stale, [hidden], template, .sr-only')) continue;
    seen.add(el);
    const s = getComputedStyle(el);
    const fg = parse(s.color), bg = background(el);
    if (!fg || !bg) continue;
    const ratio = (Math.max(lum(fg), lum(bg)) + 0.05) / (Math.min(lum(fg), lum(bg)) + 0.05);
    const large = parseFloat(s.fontSize) >= 24 || (parseFloat(s.fontSize) >= 18.66 && Number(s.fontWeight) >= 700);
    checked++;
    if (ratio < (large ? 3 : 4.5)) problems.push('contrast ' + ratio.toFixed(2) + ' for "' + walker.currentNode.textContent.trim().slice(0, 30) + '" (' + s.color + ' on rgb(' + bg.r + ',' + bg.g + ',' + bg.b + '))');
  }
  const overflow = document.documentElement.scrollWidth - window.innerWidth;
  if (overflow > 1) problems.push('page scrolls horizontally by ' + overflow + ' px');
  const small = [...document.querySelectorAll('button')].filter((b) => visible(b) && !b.closest('.scope')).filter((b) => { const r = b.getBoundingClientRect(); return r.height < 24 || r.width < 24; });
  for (const b of small) problems.push('target under 24 px: ' + (b.textContent || b.getAttribute('aria-label')).trim().slice(0, 30));
  return { problems: [...new Set(problems)], checked };
})()`;

async function audit(p, label, axe) {
  const result = await p.eval(AUDIT);
  check(result.problems.length === 0 && result.checked > 20, label + ': accessibility and layout rules (' + result.checked + ' text nodes)' + (result.problems.length ? '\n     ' + result.problems.slice(0, 12).join('\n     ') : ''));
  if (axe) {
    await p.eval(fs.readFileSync(axe, 'utf8'));
    const violations = await p.eval("axe.run(document, { resultTypes: ['violations'] }).then((r) => r.violations.map((v) => v.id + ': ' + v.nodes.length))");
    check(violations.length === 0, label + ': axe-core' + (violations.length ? ' ' + violations.join(', ') : ''));
  }
}

// ---- The Live view's frame (issue #730) ----------------------------------------
// What the frame around the canvas shows, and whether each zoom icon sits
// at its button's center.
const LIVE_CHROME_SEEN = "(() => { const q = (s) => document.querySelector(s), mid = (r) => [(r.left + r.right) / 2, (r.top + r.bottom) / 2];"
  + " const off = (k) => { const b = q('[data-cam=' + k + ']'), [bx, by] = mid(b.getBoundingClientRect()), [sx, sy] = mid(b.querySelector('svg').getBoundingClientRect());"
  + " return Math.max(Math.abs(bx - sx), Math.abs(by - sy)); };"
  + " return { subtitle: !!q('#context, .context'), list: !!q('#live-repo, #live-branch'), pause: !!q('[data-hero-play]'), footer: !!q('footer'),"
  + " health: !!q('#health-more'), chip: q('#live-agents').textContent, status: q('.live-status').textContent, zoom: [off('in'), off('out')] }; })()";
const LIVE_CHROME = "(() => { const s = " + LIVE_CHROME_SEEN + ";"
  + " return !s.subtitle && !s.list && s.pause && !s.footer && !s.health && /^\\d+ agents? active$/.test(s.chip)"
  + " && /^\\d+ writes? held in the last 10 min$/.test(s.status) && s.zoom.every((d) => d < 1); })()";

// ---- The Value view (issue #658) ---------------------------------------------
// The answer `/api/value` is pinned to, GitHub connected, with hostile text
// in every string the page shows from an answer.
function hostileValue() {
  const answer = JSON.parse(fs.readFileSync(new URL('../fixtures/value-v1.json', import.meta.url), 'utf8'));
  for (const section of ['coordination', 'delivery', 'tokens', 'github']) answer[section].source = HOSTILE;
  Object.assign(answer.github, { command: HOSTILE });
  Object.assign(answer.github.ranking, { source: HOSTILE });
  answer.delivery.releases[0].tag = HOSTILE;
  answer.confounders = [HOSTILE];
  // A day's failure rate under the target too, so one bar is neutral and one red.
  answer.github.dora.days[0].cfr = 3;
  return answer;
}
// What the Value view shows, or null while it is hidden or any region is still a skeleton.
const VALUE_DRAWN = "(() => { const v = document.getElementById('value-view'), all = (s) => [...v.querySelectorAll(s)], texts = (s) => all(s).map((n) => n.textContent);"
  + " if (v.hidden || all('.vv-skeleton').length) return null;"
  + " return { scope: document.getElementById('value-scope').textContent, val: texts('[data-region=val] .kpi-label').join(), dora: texts('[data-region=dora] .kpi-label').join(),"
  + " work: texts('[data-region=work] .vv-work .kpi-label').join(), off: all('[data-region=dora] .vv-off [data-connect]').length, bands: all('[data-region=dora] .vv-band').length,"
  + " arrows: all('[data-region=val] .vv-delta').length, rels: all('.vv-rel').length, waiting: all('.vv-rel.vv-waiting').length, mixes: all('.vv-mix-bar[role=img]').length,"
  + " ticks: all('.vv-tick').length, ranked: all('.vv-claims tbody tr').length, links: all('#value-view a').length,"
  + " needs: texts('[data-region=backlog] .vv-state strong').join(), ghosts: all('.vv-ghost').length, banner: !document.getElementById('value-connect').hidden,"
  + " plots: all('svg.vv-plot[role=img]').length, trends: all('svg.vv-plot .trend').length, sparks: all('svg.vv-spark').length, tables: all('.vv-table').length,"
  + " fit: all('svg.vv-plot').every((s) => Math.abs(s.viewBox.baseVal.width - Math.max(200, s.parentElement.clientWidth)) < 1)"
  + " && all('svg.vv-plot text').every((t) => getComputedStyle(t).fontSize === '11px'),"
  + " misfit: all('svg.vv-plot').filter((s) => Math.abs(s.viewBox.baseVal.width - Math.max(200, s.parentElement.clientWidth)) >= 1)"
  + ".map((s) => s.getAttribute('aria-label') + ' ' + s.viewBox.baseVal.width + '/' + s.parentElement.clientWidth),"
  + " order: texts('.panel-head h2').join(), icons: all('.kpi-label .icon, .panel-title .icon, .vv-source .icon').length,"
  + " heights: Object.fromEntries(all('.vv-chart').filter((c) => c.querySelector('svg.vv-plot')).map((c) => [c.querySelector('h3').textContent, Math.round(c.querySelector('svg.vv-plot').getBoundingClientRect().height)])),"
  + " rows: ['dora'].map((r) => new Set(all('[data-region=' + r + '] > .vv-small > .vv-chart').map((c) => c.offsetTop)).size),"
  + " cfr: (() => { const c = all('.vv-chart').find((n) => n.querySelector('h3').textContent === 'Change failure rate'), bars = c ? [...c.querySelectorAll('svg.vv-plot rect:not(.hit)')] : [];"
  + " return c && { neutral: bars.filter((b) => b.classList.contains('s1')).length, over: bars.filter((b) => b.classList.contains('sbad')).length, key: c.querySelector('.vv-key')?.textContent || '' }; })(),"
  + " errors: all('.vv-error').length, retries: all('[data-value-retry]').length, empty: texts('.vv-state:not(.vv-error) strong').length, text: v.textContent }; })()";
// The owner's order (issue #743): value delivered first.
const VALUE_ORDER = 'Value delivered,Delivery performance,Work mix,Backlog,Coordination';
// Delivery performance's charts are one row of small ones, two rows on a tablet and one column on a phone.
const SMALL_ROWS = (width) => (width < 768 ? 4 : width < 1024 ? 2 : 1);
const VALUE_VAL = 'Features released, 24 h,Fixes released, 24 h,Waiting for a release,Oldest waiting change';
const VALUE_DORA = 'Deployment frequency,Lead time for changes,Change failure rate,Time to restore';
const VALUE_WORK = 'Overlaps settled by agents,Interface notices delivered,Agents working at once,Landed per agent';
async function valueView(p, live, axe) {
  const sized = async (label) => {
    for (const theme of THEMES) {
      for (const width of WIDTHS) {
        await p.size(width, theme);
        // A resize redraws each chart a frame after its box settles.
        const state = await until('the Value charts to fit', async () => { const s = await p.eval(VALUE_DRAWN); return s && s.fit && s; }, 3000)
          .catch(() => p.eval(VALUE_DRAWN));
        check(state && state.fit, label + ' ' + theme + ' ' + width + ': each chart is drawn at its box\'s width, its labels 11 px'
          + (state && state.misfit.length ? ' (' + state.misfit.join(', ') + ')' : ''));
        check(state && state.rows.every((n) => n === SMALL_ROWS(width)), label + ' ' + theme + ' ' + width + ': Delivery performance in '
          + SMALL_ROWS(width) + ' row(s) of small charts (' + JSON.stringify(state && state.rows) + ')');
        await p.shot(label.replace(/\W+/g, '-') + '-' + theme + '-' + width + '.png', 9000);
        await audit(p, label + ' ' + theme + ' ' + width, axe);
      }
    }
    await p.size(1280, 'light');
    await sleep(250);
  };
  // The real answer: this coordinator's log and repository, no transcripts,
  // and GitHub not connected, so its tiles keep their place.
  await p.size(1280, 'light');
  await p.go('about:blank');
  await p.go(live.url + '#value');
  const real = await until('the Value view to draw /api/value', () => p.eval(VALUE_DRAWN), 30000).catch(() => null);
  check(real && real.dora === VALUE_DORA && real.work === VALUE_WORK && real.off === 2 && real.ghosts === 2 && real.needs === 'Needs GitHub'
    && real.banner && real.errors === 0 && /^Last 7 days, measured /.test(real.scope),
    'value: /api/value drawn value first, GitHub keys and charts kept as ghosts with Connect GitHub (' + JSON.stringify({ ...real, text: undefined }) + ')');
  // The owner's order (issue #743): value delivered leads, no controlled
  // test, and no icon in a label, title or source.
  check(real && real.order === VALUE_ORDER && !real.text.includes('Controlled test') && real.icons === 0,
    'value: ' + VALUE_ORDER + ', and no icons in labels, titles or sources (' + JSON.stringify(real && { order: real.order, icons: real.icons }) + ')');
  const sheet = await p.eval("(async () => { const $ = (id) => document.getElementById(id), sheet = $('value-sheet'), texts = (s) => [...sheet.querySelectorAll(s)].map((n) => n.textContent);"
    + " const served = (await (await fetch('/api/value', { headers: { 'X-LangSpan-Token': new URLSearchParams(location.search).get('t') } })).json()).github;"
    + " $('value-connect').querySelector('[data-connect]').click();"
    + " const out = { open: sheet.open, state: served.state, served: served.command, steps: texts('.vv-steps strong').join(), commands: texts('.vv-cmd code') };"
    + " sheet.querySelector('[data-sheet-close]').click(); return Object.assign(out, { closed: !sheet.open }); })()");
  check(sheet.open && sheet.closed && ['off', 'no_cli'].includes(sheet.state) && sheet.steps.replace(/Done/g, '') === 'Install the GitHub CLI,Sign in to GitHub,Turn on GitHub data'
    && sheet.commands.length === 3 && sheet.commands[2] === sheet.served && sheet.served.endsWith('config langspan.dashboardGithub true'),
    'value: Connect GitHub opens three steps, the last with the server\'s command (' + JSON.stringify(sheet) + ')');
  await sized('value without GitHub');
  // The pinned answer through the page's own model and renderer, with the
  // next poll held off: every tile full, with its measured arrow.
  const full = await p.eval("(() => { Object.assign(valueView, { asked: Date.now() + 3600e3, failure: '', model: LangSpanValue.model(" + JSON.stringify(hostileValue()) + ") });"
    + " renderValue(); return Object.assign(" + VALUE_DRAWN + ", { pwned: window.__pwned === undefined, scripts: document.scripts.length, imgs: document.images.length }); })()");
  // Value delivered: the waiting row above v0.1.0. Delivery performance:
  // four keys with a band each, and a line where two days have a value
  // (releases and failure rate). Work mix: two bars, each with the
  // target's two marks, then work in progress against the limit per area
  // (issue #741). Backlog: the two open ranked issues, each a link.
  check(full.val === VALUE_VAL && full.dora === VALUE_DORA && full.arrows === 2 && full.rels === 2 && full.waiting === 1 && full.bands === 4
    && full.sparks === 2 && full.text.includes('Too few days for a trend') && full.mixes === 2 && full.ticks === 4 && full.ranked === 2
    && full.text.includes('0 sessions working now, against a limit of 1 per area. No area is over it.')
    && full.links === 0 && full.off === 0 && full.ghosts === 0 && !full.banner && full.plots >= 8 && full.trends >= 1 && full.tables === 6 && full.errors === 0,
    'value: the pinned answer draws all five sections from its figures (' + JSON.stringify({ ...full, text: undefined }) + ')');
  check(full.pwned && full.scripts === 1 && full.imgs === 0 && full.text.includes('onerror'), 'value: hostile text in an answer is shown as text, never markup');
  // Delivery performance's four charts are the short ones.
  const h = full.heights;
  check(['Releases', 'Lead time', 'Change failure rate', 'Time to restore'].every((title) => h[title] === 140) && full.icons === 0,
    'value: Delivery performance draws four short charts (' + JSON.stringify(h) + ')');
  check(full.cfr && full.cfr.neutral === 1 && full.cfr.over === 1 && full.cfr.key.includes('Above target'),
    'value: change failure rate bars are neutral, red only above the target, with an Above target key (' + JSON.stringify(full.cfr) + ')');
  // A redraw keeps an open disclosure open, with focus on it; charts inside
  // a closed one fit their box once it opens.
  const kept = await p.eval("(async () => { const find = (name) => document.querySelector('#value-view details[data-keep=' + name + ']'), before = find('dora');"
    + " before.open = true; before.querySelector('summary').focus(); renderValue(); const after = find('dora'), work = find('work');"
    + " work.open = true; await new Promise((r) => setTimeout(r, 200)); const plots = [...work.querySelectorAll('svg.vv-plot')];"
    + " return { redrawn: after !== before, open: after.open, focus: document.activeElement === after.querySelector('summary'), rows: after.querySelectorAll('tbody tr').length,"
    + " opened: plots.length, fit: plots.every((s) => Math.abs(s.viewBox.baseVal.width - Math.max(200, s.parentElement.clientWidth)) < 1) }; })()");
  check(kept.redrawn && kept.open && kept.focus && kept.rows === 7 && kept.opened === 4 && kept.fit,
    'value: a redraw keeps a disclosure open and focused, with one table row per day (' + JSON.stringify(kept) + ')');
  await sized('value');
  // No answer: every region says so with a way to read again, which asks the server.
  const failed = await p.eval("(() => { Object.assign(valueView, { model: null, failure: 'The dashboard server gave no value data (it answered HTTP 503).' }); renderValue(); return " + VALUE_DRAWN + "; })()");
  check(failed.errors === 5 && failed.retries === 5 && failed.text.includes('HTTP 503'), 'value: without an answer every region shows the error state and Read it again');
  await p.eval("document.querySelector('#value-view [data-value-retry]').click()");
  const again = await until('the Value view to read again', async () => { const state = await p.eval(VALUE_DRAWN); return state && state.errors === 0 && state; }, 30000).catch(() => null);
  check(again && again.dora === VALUE_DORA && again.off === 2, 'value: Read it again draws the server\'s answer');
  const asked = p.requests.filter((url) => url.includes('/api/value'));
  check(asked.length >= 2 && asked.every((url) => url === live.origin + '/api/value'), 'value: requests /api/value without the token in its URL (' + asked.length + ' requests)');
}

// ---- The run ----------------------------------------------------------------
async function main() {
  if (!fs.existsSync(binary)) fail('no binary at ' + binary + '; build it first');
  const b = await browser();
  try {
    if (args['state-dir']) {
      // Read-only: only `langspan dashboard` against an existing coordinator,
      // with its Value view read from --root and --onto when given.
      const more = ['root', 'onto'].flatMap((name) => (typeof args[name] === 'string' ? ['--' + name, args[name]] : []));
      const live = await dashboard(path.resolve(String(args['state-dir'])), false, undefined, more);
      const p = await page(b, live.origin);
      if (typeof args['live-shot'] === 'string') {
        // One 1280 px light screenshot of the Live view (or of --view moments), saved as --live-shot NAME.png.
        await p.size(1280, 'light');
        await p.go(typeof args.view === 'string' ? live.url.replace(/#.*$/, '') + '#' + args.view : live.url);
        await until('a view', () => p.eval("document.getElementById('status-text').textContent === 'Live'"), 15000);
        await sleep(500);
        await p.shot(args['live-shot'] + '.png', 640);
        check(p.errors.length === 0 && p.foreign().length === 0, 'live shot: no page errors and no request beyond the page origin');
        return;
      }
      for (const theme of THEMES) {
        for (const width of WIDTHS) {
          await p.size(width, theme);
          await p.go(live.url);
          await until('a view', () => p.eval("document.getElementById('status-text').textContent === 'Live'"), 15000);
          await sleep(300);
          await p.shot('real-' + theme + '-' + width + '.png');
          // A full 390 px page is too tall to read when scaled down; keep its top too.
          if (width === 390) await p.shot('real-' + theme + '-390-top.png', 1400);
          if (!args['screens-only']) await audit(p, 'real ' + theme + ' ' + width, args.axe);
          // The Value view of the same run, once every region has drawn.
          await p.go(live.url.replace(/#.*$/, '') + '#value');
          // A cold first read of a large log can pass the page's 60 s wait;
          // then the page offers Read it again, which a person would press.
          const drawn = await until('the Value view to draw', async () => {
            const state = await p.eval(VALUE_DRAWN);
            if (state && state.errors && state.text.includes('no answer within 60 s')) {
              await p.eval("document.querySelector('#value-view [data-value-retry]').click()");
              return null;
            }
            return state;
          }, 180000).catch(() => p.eval(VALUE_DRAWN));
          check(drawn && drawn.order === VALUE_ORDER && drawn.errors === 0, 'real value ' + theme + ' ' + width + ': five sections, none failed ('
            + JSON.stringify(drawn && { ...drawn, text: undefined }) + ')');
          await p.shot('real-value-' + theme + '-' + width + '.png', 9000);
          if (!args['screens-only']) await audit(p, 'real value ' + theme + ' ' + width, args.axe);
        }
      }
      check(p.errors.length === 0, 'real: no page errors ' + p.errors.join(' | '));
      check(p.foreign().length === 0, 'real: no request beyond the page origin ' + p.foreign().join(' '));
      return;
    }
    const { stateDir, daemon, value } = await coordinator();
    const live = await dashboard(stateDir, false, undefined, value);
    const demo = await dashboard(stateDir, true);

    // The demo: every width and theme.
    const d = await page(b, demo.origin);
    for (const theme of THEMES) {
      for (const width of WIDTHS) {
        await d.size(width, theme);
        await d.go(demo.url);
        await until('the demo', () => d.eval("!!document.querySelector('.grid')"));
        const state = await d.eval("({ theme: document.documentElement.dataset.theme, label: document.getElementById('status-text').textContent, banner: document.getElementById('banner').textContent })");
        check(state.theme === theme && state.label === 'Simulated data' && state.banner.includes('Simulated'), 'demo ' + theme + ' ' + width + ': labeled simulated, theme follows the system');
        // The matrix either fits its panel or scrolls inside it (the audit
        // checks that the page itself never scrolls sideways). At 390 px the
        // demo's matrix is wider than the panel, so it must scroll there.
        const inner = await d.eval("(() => { const s = document.getElementById('scope'); const t = s.querySelector('.grid');"
          + " const wide = t.getBoundingClientRect().width > s.clientWidth + 1; const scrolls = getComputedStyle(s).overflowX === 'auto' && s.scrollWidth > s.clientWidth;"
          + " return { wide, ok: !wide || scrolls }; })()");
        check(inner.ok && (width > 390 || inner.wide), 'demo ' + theme + ' ' + width + ': the matrix ' + (inner.wide ? 'scrolls inside its panel' : 'fits its panel'));
        await d.shot('demo-' + theme + '-' + width + '.png');
        await audit(d, 'demo ' + theme + ' ' + width, args.axe);
      }
    }
    check(d.requests.every((url) => !url.includes('/api/state')), 'demo: never requests coordinator state');
    check(d.errors.length === 0, 'demo: no page errors ' + d.errors.join(' | '));
    check(d.foreign().length === 0, 'demo: no request beyond the page origin ' + d.foreign().join(' '));
    // Scenes change state without moving the selection.
    await d.size(1280, 'light');
    await d.go(demo.url);
    await until('the demo', () => d.eval("!!document.querySelector('.grid')"));
    const kept = await d.eval("(async () => { document.querySelector('.session').click(); const before = document.getElementById('inspector-subject').textContent; document.getElementById('demo-prev').click(); await new Promise((r) => setTimeout(r, 50)); return [before, document.getElementById('inspector-subject').textContent]; })()");
    check(kept[0] && kept[0] === kept[1], 'demo: a selected session stays selected across scenes (' + kept.join(' / ') + ')');
    // The Files panels are the demo's; the live page shows Live instead.
    // Selection, focus and scroll survive a redraw of new data (the scene
    // drawn again). Focus first, as a pointer or keyboard does: the click
    // redraws the view, and the redraw must put focus back on the redrawn
    // cell. At 390 px the matrix is wider than its panel, so there is a
    // scroll position to keep.
    await d.size(390, 'light');
    await sleep(300);
    const before = await d.eval("(() => { const cell = document.querySelector('.cell-button'); cell.focus(); cell.click(); const s = document.getElementById('scope'); s.scrollLeft = s.scrollWidth; return { subject: document.getElementById('inspector-subject').textContent, focus: document.activeElement.dataset.focus, left: document.getElementById('scope').scrollLeft }; })()");
    await d.eval("document.getElementById('demo-scene').dispatchEvent(new Event('input'))");
    const after = await d.eval("({ subject: document.getElementById('inspector-subject').textContent, focus: document.activeElement.dataset.focus, left: document.getElementById('scope').scrollLeft })");
    check(before.subject && before.subject === after.subject, 'demo: the selection survives a redraw');
    check(before.focus && before.focus === after.focus, 'demo: keyboard focus survives a redraw');
    check(before.left > 0 && before.left === after.left, 'demo: the matrix scroll position survives a redraw (' + before.left + ' then ' + after.left + ' px)');
    await d.size(1280, 'light');
    const collapsed = await d.eval("(() => { document.querySelector('.group-button').click(); return document.querySelector('.group-button').getAttribute('aria-expanded'); })()");
    check(collapsed === 'false', 'demo: a workspace group collapses');
    await d.eval("document.querySelector('.group-button').click()");
    const filtered = await d.eval("(() => { const s = document.getElementById('path-view'); s.value = 'all'; s.dispatchEvent(new Event('change')); return document.querySelectorAll('.path-head').length; })()");
    check(filtered >= 2, 'demo: all observed paths widen the matrix (' + filtered + ' paths)');

    // The live page.
    const p = await page(b, live.origin);
    await p.size(1280, 'light');
    await p.go(live.url);
    await until('a live view', () => p.eval("document.getElementById('status-text').textContent === 'Live' && !!document.querySelector('.grid')"), 15000);
    const hostile = await p.eval("({ pwned: window.__pwned === undefined, scripts: document.scripts.length, imgs: document.images.length, text: document.body.textContent })");
    check(hostile.pwned && hostile.scripts === 1 && hostile.imgs === 0, 'live: hostile task, path and message text is never markup');
    check(hostile.text.includes('onerror'), 'live: the hostile text is shown as text');
    // A path's inspector lists only its own repository's messages and notes.
    const scoped = await p.eval("(() => { const head = [...document.querySelectorAll('.path-head')].find((h) => JSON.parse(h.dataset.key)[1] === 'a.txt');"
      + " if (!head) return null; head.click(); const text = document.getElementById('inspector').textContent;"
      + " return { here: text.includes('NOTE-HERE'), other: text.includes('NOTE-OTHER-REPO') }; })()");
    check(scoped && scoped.here && !scoped.other, 'live: a path lists notes from its own repository only (' + JSON.stringify(scoped) + ')');
    // The evidence footer carries this month's refusal count, as `langspan count` reports it.
    const month = await p.eval("document.getElementById('feed-foot').textContent");
    check(month.includes('refusal') && month.includes('once per session, kind and files a day') && month.includes('A refusal is not proof of avoided rework.'),
      'live: the evidence footer shows this month\'s refusal count (' + month + ')');
    // Peer identities are not unique across repositories: an overlap's members
    // join only rows in the overlap's own repository group.
    const grouped = await p.eval("(() => { const peer = (ws, group) => ({ id: 'peer:m1:claude-code:abcd1234', workspace_id: ws, group, machine: 'm1', host: 'claude-code', session: 'abcd1234' });"
      + " const m = buildModel({ agents: [peer('w1', 'repo:one'), peer('w2', 'repo:two'), { id: 'local:s1', local: true, session_id: 's1', host: 'codex', session: 's1', workspace_id: 'w1', group: 'repo:one' }],"
      + " overlaps: [{ path: 'x.rs', group: 'repo:one', workspace_id: 'w1', agents: ['m1: claude-code abcd1234', 'codex s1'], members: ['peer:m1:claude-code:abcd1234', 'local:s1'] }] });"
      + " const col = m.columns.find((c) => c.path === 'x.rs' && c.group === 'repo:one');"
      + " return { members: [...col.members].map((k) => m.rowsByKey.get(k).group), unmatched: col.unmatched }; })()");
    check(grouped && grouped.members.length === 2 && grouped.members.every((g) => g === 'repo:one') && grouped.unmatched.length === 0,
      'live: an overlap joins only rows in its own repository (' + JSON.stringify(grouped) + ')');
    // The coordinator bounds its editing list separately from each row's, so
    // a row can list a held path the editing list omits: it is still a hold.
    const truncated = await p.eval("(() => { const agents = [], editing = [];"
      + " for (let s = 0; s < 4; s++) { const paths = []; for (let f = 0; f < 6; f++) paths.push('s' + s + '/f' + f + '.rs');"
      + " agents.push({ id: 'local:s' + s, local: true, session_id: 's' + s, host: 'codex', session: 's' + s, workspace_id: 'w1', group: 'repo:one', editing: paths }); }"
      + " for (const a of agents) for (const path of a.editing) if (editing.length < 20) editing.push({ path, session_id: a.session_id, workspace_id: 'w1', expires_in_ms: 60000 });"
      + " const m = buildModel({ agents, editing, workspaces: [{ workspace_id: 'w1', group: 'repo:one' }] });"
      + " const hidden = m.columns.filter((c) => !c.signal).map((c) => c.path);"
      + " const col = m.columns.find((c) => c.path === 's3/f5.rs');"
      + " return { columns: m.columns.length, hidden, score: col.score, text: signalText(col), inspect: inspectPath(col, {}).map((n) => n.textContent).join(' ') }; })()");
    check(truncated && truncated.columns === 24 && truncated.hidden.length === 0 && truncated.score === 4 && truncated.text === 'held'
      && truncated.inspect.includes('Held on this machine') && truncated.inspect.includes('not in this view'),
      'live: a row-level hold the editing list omits is still a held signal (' + JSON.stringify(truncated) + ')');
    // A path no session lists has no column, yet its messages and notes are
    // still in the records: a card's popover shows them, from the path's own
    // repository only.
    const orphan = await p.eval("(() => { const saved = model; try {"
      + " const at = (ws, text) => ({ workspace_id: ws, author: 'x', text, paths: ['gone.rs'] });"
      + " model = buildModel({ agents: [], workspaces: [{ workspace_id: 'w1', group: 'repo:one' }, { workspace_id: 'w2', group: 'repo:two' }],"
      + " notes: [at('w1', 'NOTE-ORPHAN'), at('w2', 'NOTE-ORPHAN-ELSEWHERE')], messages: [{ workspace_id: 'w1', from: 's9', to: { kind: 'everyone' }, text: 'MSG-ORPHAN', paths: ['gone.rs'] }] });"
      + " const card = fileMore({ code: 'gone.rs' }, { workspace: 'w1' }).map((n) => n.textContent).join(' ');"
      + " return { columns: model.columns.filter((c) => c.path === 'gone.rs').length, card }; } finally { model = saved; } })()");
    check(orphan && orphan.columns === 0 && orphan.card.includes('NOTE-ORPHAN') && orphan.card.includes('MSG-ORPHAN') && orphan.card.includes('No session lists this file now.')
      && !orphan.card.includes('NOTE-ORPHAN-ELSEWHERE'),
      'live: a path with no column still shows its own repository\'s messages and notes (' + JSON.stringify(orphan) + ')');
    // Two views, Live and Value, kept in the URL; what is not coordinated
    // shows with Live only, and only while this machine has a problem.
    await until('Live', () => p.eval("location.hash === '#live' && !document.getElementById('live-view').hidden"), 15000);
    const views = await p.eval("(async () => { const $ = (id) => document.getElementById(id), wait = () => new Promise((r) => setTimeout(r, 100));"
      + " const seen = (h) => ({ hash: location.hash, live: !$('live-view').hidden, value: !$('value-view').hidden, problems: !$('uncoordinated').hidden, files: !$('files-view').hidden });"
      + " const out = { tabs: [...$('views').querySelectorAll('button')].map((b) => b.textContent).join(), first: seen(),"
      + " problem: strings(view.uninstalled_hosts).length + list(view.refused_roots).length > 0 };"
      + " $('view-value').click(); out.value = Object.assign(seen(), { text: $('value-heading').textContent });"
      + " location.hash = '#files'; await wait(); out.files = seen();"
      + " location.hash = '#value'; await wait(); out.back = seen(); $('view-live').click(); return out; })()");
    check(views.tabs === 'Live,Value' && JSON.stringify(views.first) === '{"hash":"#live","live":true,"value":false,"problems":' + views.problem + ',"files":false}'
      && views.value.hash === '#value' && views.value.value && !views.value.live && !views.value.problems && views.value.text === 'Value delivery'
      && views.files.hash === '#live' && views.files.live && views.back.hash === '#value' && views.back.value,
      'live: Live and Value views in the URL, #files lands on Live, problems under Live only (' + JSON.stringify(views) + ')');
    // The page picks its view after its first reads, not at load: wait for the
    // normalized fragment and its panel, the other panel hidden.
    for (const [hash, want, other] of [['#value', 'value', 'live'], ['#files', 'live', 'value']]) {
      await p.go('about:blank');
      await p.go(live.url + hash);
      const landed = await until('a view from ' + hash, () => p.eval("location.hash === '#" + want + "' && !document.getElementById('" + want + "-view').hidden"
        + " && document.getElementById('" + other + "-view').hidden"), 15000).catch(() => false);
      check(landed, 'live: a link to ' + hash + ' opens ' + want + ' (' + await p.eval('location.hash') + ')');
    }
    // A card's popover: its file's facts one click deeper, from this
    // repository only, as text with nothing that selects in the hidden Files panels.
    await until('the a.txt card', () => p.eval("!!document.querySelector('.card-hit[title=\"a.txt\"]')"), 15000);
    const more = await p.eval("(async () => { document.querySelector('.card-hit[title=\"a.txt\"]').click(); const pop = document.querySelector('[data-pop]');"
      + " const d = pop.querySelector('details.pop-more'); if (!d) return null; const closed = !d.open; d.querySelector('summary').click();"
      + " await new Promise((r) => setTimeout(r, 100)); const box = pop.getBoundingClientRect(), canvas = document.querySelector('[data-canvas]').getBoundingClientRect();"
      + " return { closed, label: d.querySelector('summary').textContent, text: d.textContent, actions: pop.querySelectorAll('[data-action]').length,"
      + " inside: box.top >= canvas.top - 1 && box.bottom <= canvas.bottom + 1 }; })()");
    check(more && more.closed && more.label === 'More about this file' && more.text.includes('Path') && more.text.includes('NOTE-HERE')
      && !more.text.includes('NOTE-OTHER-REPO') && more.actions === 0 && more.inside,
      'live: a card\'s popover has its file\'s facts, collapsed, from its own repository (' + JSON.stringify(more) + ')');
    // With focus inside the canvas and more lanes than it shows, the wheel
    // scrolls the lanes, but over the popover it is left to scroll the popover.
    const wheel = await p.eval("(() => { const canvas = document.querySelector('[data-canvas]'), pop = canvas.querySelector('[data-pop]');"
      + " pop.querySelector('details.pop-more summary').focus();"
      + " const send = (target, deltaY) => { const e = new WheelEvent('wheel', { deltaY, bubbles: true, cancelable: true }); target.dispatchEvent(e); return e.defaultPrevented; };"
      // The lanes go back where they were, so the card's popover stays for the checks after this.
      + " return { pop: send(pop.querySelector('[data-pop-body]'), 40), lanes: send(canvas, 40) && send(canvas, -40), focused: canvas.contains(document.activeElement) }; })()");
    check(wheel.focused && wheel.lanes && !wheel.pop, 'live: the wheel scrolls an open popover, not the lanes behind it (' + JSON.stringify(wheel) + ')');
    for (const theme of THEMES) {
      await p.size(1280, theme);
      await sleep(200);
      await audit(p, 'live popover ' + theme + ' 1280', args.axe);
    }
    // A poll redraws an open popover's facts, its disclosure still open and
    // focus still on it: a note recorded after it opened appears.
    await p.eval("document.querySelector('[data-pop] details.pop-more summary').focus()");
    const noted = spawnSync(binary, ['--state-dir', stateDir, 'remember', 'work', 'NOTE-LATER', 'a.txt', '--request-id', 'browser-fixture-later']);
    check(noted.status === 0, 'live: a note recorded while the popover is open (' + noted.stderr + ')');
    const later = await until('the open popover to show the later note', () => p.eval("(() => { const pop = document.querySelector('[data-pop]'), d = pop.querySelector('details.pop-more');"
      + " return !pop.hidden && d && d.textContent.includes('NOTE-LATER') && { open: d.open, focus: document.activeElement === d.querySelector('summary') }; })()"), 15000).catch(() => null);
    check(later && later.open && later.focus, 'live: an open popover shows newer facts, disclosure open and focus kept (' + JSON.stringify(later) + ')');
    await p.eval("document.querySelector('[data-pop-close]').click()");
    await p.size(1280, 'light');
    const polled = await p.eval("performance.getEntriesByType('resource').filter((e) => e.name.includes('/api/state')).length");
    await sleep(4500);
    const polledLater = await p.eval("performance.getEntriesByType('resource').filter((e) => e.name.includes('/api/state')).length");
    check(polledLater >= polled + 2, 'live: polls /api/state about every 2 s (' + polled + ' then ' + polledLater + ')');
    // With motion on and no Pause button, the view holds while a card's
    // details are open, past the 8 s after which it otherwise resumes, and
    // resumes once they close and the view is left alone.
    await p.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-motion', value: 'no-preference' }] });
    await p.go(live.url);
    await until('the a.txt card', () => p.eval("!!document.querySelector('.card-hit[title=\"a.txt\"]')"), 15000);
    await p.eval("document.querySelector('.card-hit[title=\"a.txt\"]').click()");
    await sleep(9500);
    const holding = await p.eval("({ open: !document.querySelector('[data-pop]').hidden, playing: liveView.clock().playing })");
    await p.eval("document.querySelector('[data-pop-close]').click()");
    await sleep(9500);
    const resumed = await p.eval("liveView.clock().playing");
    check(holding.open && !holding.playing && resumed, 'live: an open card holds the view, which resumes once it closes ('
      + JSON.stringify({ ...holding, resumed }) + ')');
    // WCAG 2.2.2: the moving view has a visible Pause that Tab reaches and
    // that has an accessible name. Pressed from the keyboard, it keeps the
    // clock stopped past the 8 s after which an interaction pause resumes,
    // through another interaction, until the viewer presses Play.
    await p.go(live.url);
    await until('the Live canvas', () => p.eval("!document.querySelector('[data-camera]').hidden"), 15000);
    const key = async (k, code, vk) => {
      for (const type of ['keyDown', 'keyUp']) await p.send('Input.dispatchKeyEvent', { type, key: k, code, windowsVirtualKeyCode: vk, ...(type === 'keyDown' && k === 'Enter' ? { text: '\r' } : {}) });
    };
    await p.eval("document.activeElement && document.activeElement.blur(), true");
    let tabs = 0;
    while (tabs < 80 && !(await p.eval("!!document.activeElement && document.activeElement.matches('[data-hero-play]')"))) { await key('Tab', 'Tab', 9); tabs++; }
    const control = await p.eval("(() => { const b = document.querySelector('[data-hero-play]'); if (!b) return null; const r = b.getBoundingClientRect();"
      + " return { focused: document.activeElement === b, visible: r.width > 0 && r.height > 0 && getComputedStyle(b).visibility === 'visible' && !b.closest('[hidden]'),"
      + " playing: liveView.clock().playing }; })()");
    let named = null;
    if (control) {
      const { result } = await p.send('Runtime.evaluate', { expression: "document.querySelector('[data-hero-play]')" });
      await p.send('Accessibility.enable');
      const { nodes } = await p.send('Accessibility.getPartialAXTree', { objectId: result.objectId, fetchRelatives: false });
      named = nodes.length ? { role: nodes[0].role && nodes[0].role.value, name: nodes[0].name && nodes[0].name.value } : null;
    }
    if (control && control.focused) await key('Enter', 'Enter', 13);
    await sleep(300);
    const paused = await p.eval("({ clock: liveView.clock(), label: document.querySelector('[data-hero-play]') && document.querySelector('[data-hero-play]').textContent })");
    // Another interaction while paused must not schedule a resume.
    await p.eval("document.querySelector('[data-cam=in]').click(), true");
    await sleep(9500);
    const still = await p.eval("liveView.clock()");
    if (control && control.focused) await key('Enter', 'Enter', 13);
    await sleep(300);
    const played = await p.eval("liveView.clock().playing");
    check(control && control.visible && control.focused && control.playing && named && named.role === 'button' && named.name === 'Pause the view'
      && !paused.clock.playing && paused.clock.held && paused.label === 'Play'
      && !still.playing && still.held && !still.resumeScheduled && still.elapsed === paused.clock.elapsed && played,
      'live: a visible Pause, reached by Tab after ' + tabs + ' presses and named, keeps the clock stopped past 8 s until Play ('
      + JSON.stringify({ control, named, paused, still, played }) + ')');
    const stateRequests = p.requests.filter((url) => url.includes('/api/state'));
    check(stateRequests.length > 0 && stateRequests.every((url) => url === live.origin + '/api/state'),
      'live: requests /api/state without the token in its URL');
    // The server's answers the page depends on: no token, a wrong token, the right one.
    const codes = await p.eval("Promise.all([fetch('/api/state'), fetch('/api/state', { headers: { 'X-LangSpan-Token': '0'.repeat(64) } }),"
      + " fetch('/api/state', { headers: { 'X-LangSpan-Token': new URLSearchParams(location.search).get('t') } })].map((r) => r.then((x) => x.status)))");
    check(codes.join() === '401,403,200', 'live: /api/state answers 401 without a token, 403 with a wrong one, 200 with this run\'s (' + codes.join(', ') + ')');
    for (const theme of THEMES) {
      for (const width of WIDTHS) {
        await p.size(width, theme);
        await p.go(live.url);
        await until('a live view', () => p.eval("document.getElementById('status-text').textContent === 'Live'"), 15000);
        await until('the Live canvas', () => p.eval("!document.querySelector('[data-camera]').hidden"), 15000);
        check(await p.eval(LIVE_CHROME), 'live ' + theme + ' ' + width + ': a Pause control; no subtitle, title bar list or footer; '
          + '"N agents active", the held count once, + and − centered (' + JSON.stringify(await p.eval(LIVE_CHROME_SEEN)) + ')');
        await p.shot('live-' + theme + '-' + width + '.png');
        await audit(p, 'live ' + theme + ' ' + width, args.axe);
      }
    }
    await valueView(p, live, args.axe);
    check(p.errors.length === 0, 'live: no page errors ' + p.errors.join(' | '));
    check(p.foreign().length === 0, 'live: no request beyond the page origin ' + p.foreign().join(' '));
    check(p.console.filter((text) => /Content Security Policy|Refused to/.test(text)).length === 0, 'live: no content security policy violation ' + p.console.join(' | '));

    // A wrong token: the page says so.
    await p.go(live.origin + '/?t=' + '0'.repeat(64));
    const wrong = await p.eval('document.body.textContent');
    check(wrong.includes('wrong access token'), 'live: a wrong token is refused before the page loads');
    // The coordinator stops: the last view stays, dimmed and labeled stale.
    await p.size(1280, 'light');
    await p.go(live.url);
    // Live cards are drawn after the status says Live, at the end of the first refresh.
    await until('a live view with cards', () => p.eval("document.getElementById('status-text').textContent === 'Live' && !!document.querySelector('.card-hit')"), 15000);
    daemon.kill('SIGKILL');
    await until('the stale state', () => p.eval("document.getElementById('status-text').textContent === 'Stale'"), 15000);
    const stale = await p.eval("({ banner: document.getElementById('banner').textContent, dim: document.getElementById('live-view').classList.contains('is-stale'), kept: !!document.querySelector('.card-hit') })");
    check(stale.banner.includes('Coordinator unavailable') && stale.banner.includes('Showing what was known') && stale.dim && stale.kept,
      'live: a 503 keeps the last view, dims it and says since when (' + JSON.stringify(stale) + ')');
    await p.shot('live-stale-1280.png');
    // The dashboard restarts with a new token on the same address: the open
    // page's polls get 403 and it says its token is no longer valid.
    const port = new URL(live.url).port;
    live.child.kill('SIGKILL');
    await new Promise((resolve) => live.child.once('exit', resolve));
    const restarted = await dashboard(stateDir, false, '127.0.0.1:' + port);
    check(restarted.url !== live.url, 'live: a restarted dashboard has a new token');
    await until('the not authorized state', () => p.eval("document.getElementById('status-text').textContent === 'Not authorized'"), 15000);
    const refused = await p.eval("({ banner: document.getElementById('banner').textContent, kept: !!document.querySelector('.card-hit') })");
    check(refused.banner.includes('access token is missing or no longer valid') && refused.kept,
      'live: a 403 says the token is no longer valid and keeps the last view');
  } finally {
    b.close();
  }
}

// --docs DIR copies the demo screenshots the documentation shows. They hold
// only the demo's fictional data: no token, path or name from this machine.
const DOC_SHOTS = ['demo-light-1280.png', 'demo-dark-1280.png', 'demo-light-390.png'];
main().then(() => {
  if (args.docs && !failures.length && !args['state-dir']) {
    fs.mkdirSync(path.resolve(String(args.docs)), { recursive: true });
    for (const file of DOC_SHOTS) fs.copyFileSync(path.join(out, file), path.join(path.resolve(String(args.docs)), file));
  }
  console.log(failures.length ? failures.length + ' check(s) failed' : 'all checks passed; screenshots in ' + out);
  process.exit(failures.length ? 1 : 0);
}, (error) => { console.error(error); process.exit(1); });
