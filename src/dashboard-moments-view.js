// The Moments view's renderer (issue #756, ADR 0013 and ADR 0045): the tour
// of scenes and the Scoreboard, drawn from LangSpanMoments over the rows the
// Live view already read from `/api/events` and the GitHub figures the Value
// view already read from `/api/value`. It makes no request of its own. It
// runs inside the page's script and uses its helpers (el, add, byId, feed,
// valueView). Every value from the log is placed as text, never as markup.
// Left and Right move between scenes while the tour has focus.
const momentsView = { index: 0 };
function momentsScenes() {
  return LangSpanMoments.tour(LangSpanMoments.classify(feed.events, LangSpanLive.isEditTool));
}
function momentsGithub() {
  const g = valueView.model && valueView.model.github;
  const day = g && g.ok && g.last_24h;
  return day && typeof day.prs === 'number' ? { merged: day.prs, state: 'on' } : null;
}
function renderMoments() {
  const root = byId('moments-body');
  const scenes = momentsScenes();
  momentsView.index = Math.max(0, Math.min(scenes.length - 1, momentsView.index));
  const tour = el('section', 'mv-tour');
  tour.setAttribute('aria-labelledby', 'moments-tour-heading');
  add(tour, el('h3', null, 'Moments'));
  tour.firstChild.id = 'moments-tour-heading';
  if (!scenes.length) {
    add(tour, el('p', 'vv-gap', 'No scenes yet. Briefings, held writes and heard changes appear here as agents work.'));
  } else {
    const shown = LangSpanMoments.describe(scenes[momentsView.index]);
    const card = el('div', 'mv-scene');
    card.setAttribute('aria-live', 'polite');
    add(card, el('p', 'mv-count', 'Scene ' + (momentsView.index + 1) + ' of ' + scenes.length));
    if (shown.skipped) add(card, el('p', 'mv-skip', shown.skipped));
    add(card, el('h4', null, shown.title));
    if (shown.sessions.length) add(card, el('p', null, 'Sessions: ' + shown.sessions.join(' and ')));
    if (shown.paths.length) add(card, el('p', null, 'Paths: ' + shown.paths.join(', ')));
    for (const fact of shown.facts) add(card, el('p', null, fact));
    add(card, el('p', 'mv-seqs', 'From ' + shown.seqs));
    const controls = el('div', 'mv-controls');
    for (const [name, label, step] of [['prev', 'Previous', -1], ['next', 'Next', 1]]) {
      const button = el('button', 'button', label);
      button.type = 'button';
      button.dataset.scene = name;
      button.addEventListener('click', () => { momentsView.index += step; renderMoments(); });
      add(controls, button);
    }
    add(tour, card, controls);
  }
  const board = el('section', 'mv-board');
  board.setAttribute('aria-labelledby', 'moments-board-heading');
  add(board, el('h3', null, 'Scoreboard'));
  board.firstChild.id = 'moments-board-heading';
  const list = el('ul', 'mv-counts');
  for (const count of LangSpanMoments.scoreboard(feed.events, momentsGithub())) {
    const shown = LangSpanMoments.describeCount(count);
    const item = el('li', shown.shown === 'Not measured' ? 'mv-unmeasured' : null);
    add(item, el('strong', null, shown.shown), ' ' + shown.label, el('span', 'mv-source', ' (source: ' + shown.source + (shown.note ? '; ' + shown.note : '') + ')'));
    add(list, item);
  }
  add(board, list);
  root.replaceChildren(tour, board);
}
byId('view-moments').addEventListener('click', () => showView('moments'));
byId('moments-view').addEventListener('keydown', (event) => {
  const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
  if (!step || event.target.closest('button')) return;
  momentsView.index += step;
  renderMoments();
  event.preventDefault();
});
