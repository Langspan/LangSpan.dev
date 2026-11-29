// The Replay view's renderer (issue #495): `/api/replay` on this origin with
// the page's token, drawn from LangSpanReplay's model, one column per arm.
// It runs inside the page's script and uses its helpers (el, add, byId, str).
// Every value is placed as text, never parsed as markup. It asks once, when
// the page opens, and offers the view only when the dashboard was started
// with --replay: without it the request is a 404 and the tab stays hidden.
const replayView = { model: null, failure: '' };
const REPLAY_FIGURES = [['writes', 'Stale-name writes admitted'], ['build', 'Combined build'], ['fixed', 'Time to fix the last caller']];

function replayColumn(arm) {
  const column = el('section', 'rp-arm');
  add(column, el('h3', null, arm.title));
  const label = arm.label;
  const runs = label.runs + (label.runs === 1 ? ' run' : ' runs');
  add(column, el('p', 'rp-label', [label.date, label.host, label.model, runs].filter(Boolean).join(' · ')));
  const figures = el('dl', 'rp-figures');
  for (const [key, name] of REPLAY_FIGURES) {
    const figure = arm.outcome[key];
    add(figures, el('dt', null, name), el('dd', figure.state === 'measured' ? null : 'rp-none', figure.text));
  }
  add(column, figures);
  if (arm.arm === 'langspan') {
    const step = el('div', 'rp-step');
    add(step, el('h4', null, 'Where LangSpan steps in'));
    if (!arm.holds.length) add(step, el('p', 'rp-none', 'The record lists no held write.'));
    const holds = el('ul');
    for (const hold of arm.holds) {
      const where = hold.paths.join(', ');
      add(holds, el('li', null, 'Session ' + str(hold.session) + ': ' + hold.kind.replace(/_/g, ' ') + (where ? ' on ' + where : '') + (hold.followed_by ? ', then ' + hold.followed_by.replace(/_/g, ' ') : '')));
    }
    if (arm.holds.length) add(step, holds);
    add(column, step);
  }
  const line = el('div', 'rp-line');
  add(line, el('h4', null, 'Timeline'));
  if (!arm.timeline.length) add(line, el('p', 'rp-none', arm.label.measured ? 'The oracle recorded nothing going stale.' : 'No timeline: this run has no numbers.'));
  const items = el('ol');
  for (const item of arm.timeline) {
    add(items, el('li', null, item.after_s + ' s: ' + item.text + (item.session === null ? '' : ' (session ' + item.session + ')') + (item.path ? ' ' + item.path : '')));
  }
  if (arm.timeline.length) add(line, items);
  return add(column, line);
}

function renderReplay() {
  const box = byId('replay-body');
  box.replaceChildren();
  if (replayView.failure) return add(box, el('p', 'rp-none', replayView.failure));
  const m = replayView.model;
  if (!m) return add(box, el('p', 'rp-none', 'Reading the run records'));
  if (m.error) return add(box, el('p', 'rp-none', m.error));
  const grid = el('div', 'rp-grid');
  for (const arm of m.arms) add(grid, replayColumn(arm));
  return add(box, grid);
}

async function startReplay() {
  let response;
  try {
    response = await fetch('/api/replay', { headers: { 'X-LangSpan-Token': token }, cache: 'no-store' });
  } catch (error) { return; }
  if (!response.ok) return; // 404: not started with --replay.
  byId('view-replay').hidden = false;
  try {
    const body = await response.json();
    if (!body || body.available !== true) replayView.failure = str(body && body.error) || 'No run records to replay.';
    else replayView.model = LangSpanReplay.model({ worktrees: body.worktrees, langspan: body.langspan });
  } catch (error) { replayView.failure = 'The run records could not be read: ' + error.message; }
  renderReplay();
}
