// The Value view's renderer (issue #658, ADR 0045): `/api/value`, read on
// this origin with the page's token, drawn from LangSpanValue's figures and
// shapes. It runs inside the page's script and uses its helpers (el, add,
// icon, facts, byId). Every value from the answer is placed as text or as an
// attribute value, never parsed as markup. It asks only while the Value view
// shows, at most once a minute, one request at a time, and each region
// draws one of four states: loading, empty, error or full.
// A minute between requests, and as long for one to answer.
const VALUE_EVERY_MS = 60 * 1000;
const SVG_NS = 'http://www.w3.org/2000/svg';
// The icon for each direction of a measured arrow, named in full so the
// page's tests find each one.
const VALUE_ARROWS = { up: 'arrow-up', down: 'arrow-down', flat: 'arrow-flat' };
const valueView = { model: null, failure: '', asked: 0, reading: false };
const valueRegion = (name) => byId('value-view').querySelector('[data-region="' + name + '"]');
const valueClock = {
  hour: (ms) => new Date(ms).getHours(),
  day: (ms) => new Date(ms).toLocaleString(undefined, { weekday: 'short', day: 'numeric' }),
  window: (ms, hours, partial) => new Date(ms).toLocaleString(undefined, { weekday: 'short', hour: 'numeric' }) + ' to '
    + new Date(ms + hours * 3600 * 1000).toLocaleString(undefined, { hour: 'numeric' }) + (partial ? ', so far' : ''),
};

function shapesSvg(className, drawn, label) {
  const node = document.createElementNS(SVG_NS, 'svg');
  node.setAttribute('class', className);
  node.setAttribute('viewBox', '0 0 ' + drawn.W + ' ' + drawn.H);
  if (label) { node.setAttribute('role', 'img'); node.setAttribute('aria-label', label); } else node.setAttribute('aria-hidden', 'true');
  for (const [tag, attributes, text, title] of drawn.shapes) {
    const shape = document.createElementNS(SVG_NS, tag);
    for (const [name, value] of Object.entries(attributes)) shape.setAttribute(name, value);
    if (text) shape.textContent = text;
    if (title) shape.appendChild(document.createElementNS(SVG_NS, 'title')).textContent = title;
    node.appendChild(shape);
  }
  return node;
}
// A chart is drawn at its box's own width, so its text keeps one size on
// every screen; `sizeValuePlots` draws it again when that width changes.
// Each box is watched, since its width also changes without a window
// resize: the layout around it settles, or its disclosure opens. Drawing
// waits a frame, so a redrawn chart's new height is not reported back in
// the same pass.
const valueSizer = 'ResizeObserver' in window ? new ResizeObserver(() => window.requestAnimationFrame(sizeValuePlots)) : null;
// The narrowest a chart is drawn; four small charts in a row at 1024 px are
// about 210 px wide, and are drawn at that width too.
const PLOT_MIN_W = 200;
function plotBox(draw, label, H) {
  const box = el('div', 'vv-plot-box');
  // The box keeps the chart's height before it is drawn.
  box.style.minHeight = (H || 190) + 'px';
  box.draw = (width) => {
    const node = shapesSvg('vv-plot', draw(Math.max(PLOT_MIN_W, width)), label);
    if (box.firstChild && box.firstChild.tagName === 'svg') box.firstChild.replaceWith(node); else box.prepend(node);
  };
  return box;
}
function sizeValuePlots() {
  for (const box of byId('value-view').querySelectorAll('.vv-plot-box')) {
    const width = box.clientWidth;
    if (width > 0 && width !== box.drawn) { box.drawn = width; box.draw(width); }
  }
}
function valueButton(className, text, mark) {
  const node = el('button', className, text);
  node.type = 'button';
  node.dataset[mark] = '';
  return node;
}
const connectLink = () => add(valueButton('vv-link', null, 'connect'), icon('plug'), 'Connect GitHub');
function valueState(title, detail, failed, tag) {
  const node = add(el(tag || 'div', 'vv-state' + (failed ? ' vv-error' : '')), el('strong', null, title), detail);
  return failed ? add(node, valueButton('button', 'Read it again', 'valueRetry')) : node;
}

// A stat card is its label, its number and its change: no icon, no sparkline.
function valueTile(tile) {
  const node = el('li', 'kpi' + (tile.state === 'connect' ? ' vv-off' : ''));
  const figure = el('p', 'kpi-value', tile.state === 'full' ? tile.value : '–');
  if (tile.state === 'full' && tile.unit) add(figure, el('span', 'bound', tile.unit));
  add(node, el('p', 'kpi-label', tile.label), figure);
  if (tile.state === 'connect') return add(node, connectLink());
  if (tile.state !== 'full') return add(node, el('p', 'kpi-note', tile.state === 'failed' ? 'Not read: ' + tile.why : 'No value yet'));
  const shown = el('span', null, tile.delta.text);
  shown.setAttribute('aria-hidden', 'true');
  return add(node, add(el('p', 'vv-delta vv-' + tile.delta.tone), icon(VALUE_ARROWS[tile.delta.dir]), shown, el('span', 'sr-only', tile.delta.said)));
}

// One chart: a ghost with the Connect GitHub link while GitHub is not
// connected, why its source could not be read, an empty state, or the plot.
function valueChart(m, spec) {
  const cell = add(el('div', 'vv-chart'), el('h3', null, spec.title), spec.sub ? el('p', 'vv-chart-sub', spec.sub) : null);
  if (spec.from === 'github' && m.connect) {
    return add(cell, add(plotBox((W) => LangSpanValue.ghost(W, spec.H), null, spec.H),
      add(el('div', 'vv-ghost'), add(el('div'), el('p', null, 'Needs GitHub: ' + spec.needs + '.'), connectLink()))));
  }
  if (!m[spec.from].ok) return add(cell, valueState('Not read', m[spec.from].why, true));
  const draw = (W) => (spec.draw ? spec.draw(W) : LangSpanValue.plot(spec.rows || m.rows, Object.assign({}, spec, { W }), valueClock));
  const first = draw(520);
  if (!first || first.empty) return add(cell, valueState('No value yet', 'No ' + spec.what + ' in the last ' + m.days + ' days.'));
  const key = el('div', 'vv-key');
  if (spec.series.length > 1) for (const s of spec.series) add(key, add(el('span'), el('span', 'vv-swatch ' + s.color), s.label));
  if (spec.series[0].over && spec.target) add(key, add(el('span'), el('span', 'vv-swatch ' + spec.series[0].over), 'Above target'));
  if (first.trend) add(key, add(el('span', 'vv-trend'), el('span', 'vv-swatch'), spec.trend || 'Trend'));
  if (spec.target) add(key, add(el('span', 'vv-target'), el('span', 'vv-swatch'), 'Target'));
  return add(cell, key, plotBox(draw, spec.title, first.H));
}
// `one` puts each chart on a row of its own; `small` puts every chart in one
// row of shorter ones (two rows on a tablet, one column on a phone).
function valueCharts(m, specs, layout) {
  const small = layout === 'small';
  return add(el('div', 'vv-charts' + (layout ? ' vv-' + layout : '')),
    ...specs.map((spec) => valueChart(m, small ? Object.assign({ H: 140 }, spec) : spec)));
}
function valueTable(head, body, label) {
  const row = (texts, heads) => add(el('tr'), ...texts.map((text, i) => {
    const cell = el(heads || !i ? 'th' : 'td', null, text);
    if (heads || !i) cell.scope = heads ? 'col' : 'row';
    return cell;
  }));
  const wrap = add(el('div', 'vv-tw'), add(el('table', 'vv-table'), add(el('thead'), row(head, true)), add(el('tbody'), ...body.map((texts) => row(texts)))));
  wrap.tabIndex = 0;
  wrap.setAttribute('role', 'region');
  wrap.setAttribute('aria-label', label);
  return wrap;
}
// A disclosure that stays open across refreshes, by its name.
function valueMore(keep, summary, ...children) {
  const node = add(el('details', 'explain'), el('summary', null, summary), ...children);
  node.dataset.keep = keep;
  return node;
}
// Every charted value as text, for the sources that answered.
function valueNumbers(m, keep, summary, columns) {
  const table = LangSpanValue.table(m.rows, columns.filter((column) => m[column[2]].ok), valueClock, m.hours);
  return valueMore(keep, summary, valueTable(table.head, table.body, summary + ', one row per window'));
}

const one = (key, label, color) => [{ key, label, color: color || 's1' }];
function valueDelivery(m) {
  return [valueCharts(m, [
    { from: 'delivery', title: 'Releases', kind: 'bars', whole: true, series: one('deploys', 'Releases'), what: 'releases' },
    { from: 'delivery', title: 'Lead time for changes', sub: 'Hours, first commit to release', kind: 'line', series: one('lead_h', 'Lead time'), unit: ' h',
      target: { v: 24, label: 'Elite: 24 h' }, what: 'released changes' },
    { from: 'github', title: 'Change failure rate', sub: 'Main CI runs failed', kind: 'bars', zero: true,
      series: [{ key: 'cfr', label: 'Failed', color: 's1', over: 'sbad' }], unit: '%',
      target: { v: 5, label: 'Elite: 5%' }, what: 'completed CI runs on main', needs: 'failed runs on main from GitHub Actions' },
    { from: 'github', title: 'Recovery time', sub: 'Minutes, red to green', kind: 'line', series: one('recover_min', 'Recovery'), unit: ' min',
      target: { v: 60, label: 'Elite: 60 min' }, what: 'red runs on main', needs: 'when main went red and green again' }], 'small'),
  valueNumbers(m, 'delivery', 'Numbers', [['Releases', 'deploys', 'delivery'], ['Lead time (h)', 'lead_h', 'delivery'], ['Main runs', 'main_runs', 'github'],
    ['Failed', 'main_fail', 'github'], ['Failure rate (%)', 'cfr', 'github'], ['Recovery (min)', 'recover_min', 'github'], ['Landed', 'merged', 'delivery'], ['Fixes', 'fix', 'delivery']])];
}
function valueBacklog(m) {
  const g = m.github, day = m.day, kinds = strings(g.kinds);
  const filed = { from: 'github', title: 'Scope and done', H: 230, trend: 'Closing rate, last 24 h', what: 'issues', needs: 'issues filed and closed',
    sub: g.ok ? count(day.open) + ' open. Last 24 h: ' + count(day.filed) + ' filed, ' + count(day.closed) + ' closed. Ticks are releases.' : '',
    series: [{ label: 'Filed', color: 's1' }, { label: 'Closed', color: 's2' }], draw: (W) => LangSpanValue.burn(g, m.delivery.releases, valueClock, W) };
  if (!g.ok) return [valueCharts(m, [filed], 'one')];
  const every = { from: 'github', title: 'Filed and closed, every 6 hours', kind: 'bars', whole: true, hours: 6, H: 140, rows: LangSpanValue.six(g), what: 'issues',
    series: [{ key: 'closed', label: 'Closed', color: 's2' }, { key: 'filed', label: 'Filed', color: 's1' }] };
  const of = (map, kind) => String(count(map && map[kind]));
  const table = valueTable(['Kind', 'Filed, 24 h', 'Open'], [...kinds.map((kind) => [kind, of(g.filed_by_kind_24h, kind), of(g.open_by_kind, kind)]),
    ['All', String(count(day.filed)), String(count(day.open))]], 'Issues by kind');
  table.querySelector('tbody').lastChild.className = 'vv-all';
  const note = g.truncated === true ? add(el('p', 'vv-gap'), 'More than 1,000 items of one kind: the oldest are not counted.') : null;
  return [valueCharts(m, [filed, every], 'one'), table, note];
}
function valueCost(m) {
  const t = m.tokens;
  if (!t.ok) return [valueState('Token usage could not be read', t.why, true)];
  if (!count(t.messages)) return [valueState('No value yet', 'No token usage in the last ' + m.days + ' days: ' + str(t.source) + '.')];
  return [valueCharts(m, [
    { from: 'tokens', title: 'Tokens used', sub: 'Millions, cache reads included', kind: 'bars', H: 140, series: one('tokens_m', 'Tokens'), unit: 'M', what: 'token usage' },
    { from: 'tokens', title: 'Tokens per landed change', sub: 'Thousands, input and output; cache reads apart', kind: 'line', H: 140, series: one('per_change_io_k', 'Per change'),
      unit: 'k', what: 'landed changes to divide by' }]),
  valueNumbers(m, 'cost', 'Numbers', [['Tokens (M)', 'tokens_m', 'tokens'], ['Uncached input', 'tok_in', 'tokens'], ['Cache reads', 'tok_cache', 'tokens'],
    ['Output', 'tok_out', 'tokens'], ['Landed', 'merged', 'delivery'], ['Per change (k)', 'per_change_io_k', 'tokens'],
    ['Cache reads per change (k)', 'per_change_cache_k', 'tokens']])];
}
function valueWork(m) {
  const c = m.coordination;
  if (!c.ok) return [valueState('The coordinator’s log could not be read', c.why, true)];
  if (!count(c.events)) return [valueState('No value yet', 'The coordinator has recorded no events.')];
  const sum = (key) => m.rows.reduce((total, row) => total + (row[key] || 0), 0);
  // The Live view's last answer names the hooks turned away (issue #726).
  const turned = LangSpanValue.refused(view && view.refused_roots);
  return [turned ? add(el('p', 'vv-gap'), icon('warn'), turned) : null, add(el('ul', 'vv-work'), ...LangSpanValue.WORK.map((spec) => valueTile(LangSpanValue.tile(m, spec)))),
    add(el('p', 'vv-gap'), icon('arrow-flat'), 'Not measured yet: how often a person steps in per landed change. ' + sum('settled') + ' of ' + sum('refused')
      + ' refused writes in the last ' + m.days + ' days were completed by the same agent.' + (c.complete === false ? ' The log is still being read; these are the figures so far.' : '')),
    valueMore('work', 'Charts by window', valueCharts(m, [
      { from: 'coordination', title: 'Refused writes, and completed', kind: 'bars', whole: true, what: 'refused writes',
        series: [{ key: 'refused', label: 'Refused', color: 's2' }, { key: 'settled', label: 'Completed by the same agent', color: 's1' }] },
      { from: 'coordination', title: 'Interface notices to dependents', kind: 'bars', whole: true, series: one('iface', 'Notices'), what: 'interface notices' },
      { from: 'coordination', title: 'Agents working at once', kind: 'line', series: one('conc', 'Agents'), what: 'working agents' },
      { from: 'coordination', title: 'Landed per agent', kind: 'line', series: one('per_agent', 'Landed per agent'), what: 'landed changes while agents worked' }]))];
}
// The share of landed changes by Conventional Commits type, last 24 h and 7 days.
function valueMix(m) {
  const mix = m.delivery.ok ? m.delivery.mix : null;
  if (!mix || typeof mix !== 'object') return [];
  const names = [['feat', 'Features'], ['fix', 'Fixes'], ['test', 'Tests'], ['docs', 'Docs'], ['refactor', 'Refactors'], ['chore', 'Chores'], ['ci', 'CI'], ['other', 'Other']];
  const cell = (window, key) => {
    const entry = window && window.types && window.types[key];
    return entry && typeof entry.count === 'number' ? entry.count + (typeof entry.share === 'number' ? ' (' + entry.share + '%)' : '') : '0';
  };
  const day = mix.last_24h, week = mix.last_7d;
  const body = names.map(([key, label]) => [label, cell(day, key), cell(week, key)]);
  body.push(['All landed', String(count(day && day.total)), String(count(week && week.total))]);
  const table = valueTable(['Type', 'Last 24 h', 'Last 7 days'], body, 'Landed work by type');
  table.querySelector('tbody').lastChild.className = 'vv-all';
  return [table, ...valuePolicy(m.delivery.policy, day, week)];
}
// The landed classes against the repository's work-mix policy (issue #741).
function valuePolicy(policy, day, week) {
  if (!policy || typeof policy !== 'object') return [];
  if (policy.state !== 'ok') return [add(el('p', 'vv-gap'), icon('arrow-flat'), str(policy.detail || policy.error))];
  const share = (window, key) => {
    const entry = window && window.classes && window.classes[key];
    return entry && typeof entry.share === 'number' ? entry.share + '%' : '–';
  };
  const mix = policy.mix && typeof policy.mix === 'object' ? policy.mix : {};
  const target = (key) => (typeof mix[key] === 'number' ? mix[key] + '%' : '–');
  const names = [['feature', 'Features'], ['bug', 'Bug fixes'], ['enabler', 'Enablers'], ['unclassified', 'No type']];
  const body = names.map(([key, label]) => [label, key === 'unclassified' ? '–' : target(key), share(day, key), share(week, key)]);
  return [valueTable(['Class', 'Policy', 'Last 24 h', 'Last 7 days'], body, 'Landed work against the work-mix policy in ' + str(policy.source))];
}
function valueFlow(m) {
  return [...valueMix(m), valueCharts(m, [
    { from: 'delivery', title: 'Throughput', sub: 'Changes landed' + (m.delivery.landed_on ? ' on ' + str(m.delivery.landed_on) : ''), kind: 'stack', whole: true, what: 'landed changes',
      series: [{ key: 'feat', label: 'Features', color: 's1' }, { key: 'fix', label: 'Fixes', color: 's2' }, { key: 'other', label: 'Docs, tests and CI', color: 's3' }] },
    { from: 'github', title: 'Cycle time', sub: 'Minutes, opened to merged', kind: 'line', series: one('cycle_min', 'Cycle time'), unit: ' min',
      target: { v: 45, label: 'Target: 45 min' }, what: 'merged pull requests', needs: 'when each pull request opened and merged' },
    { from: 'github', title: 'Bugs filed', kind: 'bars', whole: true, series: one('bugs', 'Bugs', 's2'), what: 'issues labeled bug', needs: 'issues labeled bug' },
    { from: 'github', title: 'Review debt', sub: 'Open follow-up issues', kind: 'line', zero: true, series: one('debt', 'Review debt'),
      target: { v: 5, label: 'Target: 5' }, what: 'review follow-up issues', needs: 'open review follow-up issues' }], 'small'),
  valueNumbers(m, 'flow', 'Every window', [['Landed', 'merged', 'delivery'], ['Features', 'feat', 'delivery'], ['Fixes', 'fix', 'delivery'], ['Cycle (min)', 'cycle_min', 'github'],
    ['Releases', 'deploys', 'delivery'], ['Lead time (h)', 'lead_h', 'delivery'], ['Main failure (%)', 'cfr', 'github'], ['Recovery (min)', 'recover_min', 'github'],
    ['Bugs', 'bugs', 'github'], ['Open issues', 'open', 'github'], ['Review debt', 'debt', 'github'], ['Agents', 'conc', 'coordination'], ['Refused', 'refused', 'coordination'],
    ['Completed', 'settled', 'coordination'], ['Interface notices', 'iface', 'coordination'], ['Tokens (M)', 'tokens_m', 'tokens']])];
}
function valueMethod(m) {
  const source = (s) => (s.ok ? str(s.source) : 'Not read: ' + s.why);
  return [facts([['Arrows', 'Change from the 24 hours before. Green is better, red is worse, gray has no better direction.'],
    ['Trend', 'Least-squares line over the closed windows, drawn when at least 3 have a value.'],
    ['Elite', 'DORA 2024 levels: lead time 24 h, change failure rate 5%, recovery 60 min.'],
    ['Target', 'Cycle time 45 min and 5 open review follow-ups, set by the owner.'],
    ['Windows', m.hours + ' hours, aligned to UTC. The newest is still open and drawn lighter.'],
    ['Landed per agent', 'Landed changes over the mean number of agents working at once.'],
    ['Coordinator', source(m.coordination)], ['Git', source(m.delivery)], ['Tokens', source(m.tokens)], ['GitHub', m.connect ? 'Not connected' : source(m.github)]]),
  add(el('ul', 'vv-list'), ...m.confounders.map((text) => el('li', null, text)))];
}
function valueSteps(m) {
  return LangSpanValue.steps(m.github).map((step) => {
    const copy = valueButton('button', 'Copy', 'copy');
    copy.dataset.copy = step.command;
    copy.setAttribute('aria-label', 'Copy the command ' + step.command);
    return add(el('li'), add(el('div'), add(el('strong'), step.title, step.done ? el('span', 'vv-done', 'Done') : null), el('span', 'muted', step.note),
      step.command ? add(el('div', 'vv-cmd'), el('code', null, step.command), copy) : null));
  });
}

// Draw what is known: the last answer, or why there is none. Open
// disclosures and keyboard focus are kept across a redraw.
function renderValue() {
  const view = byId('value-view'), m = valueView.model;
  if (view.hidden || (!m && !valueView.failure)) return;
  const stops = () => [...view.querySelectorAll('button, summary, [tabindex]')];
  const open = new Set([...view.querySelectorAll('details[data-keep]')].filter((d) => d.open).map((d) => d.dataset.keep));
  const focused = stops().indexOf(document.activeElement);
  const measured = m && m.asof !== null ? new Date(m.asof).toLocaleString(undefined, { weekday: 'short', hour: 'numeric', minute: '2-digit' }) : 'at a time not given';
  const regions = { strip: [], delivery: [], backlog: [], cost: [], work: [], flow: [] };
  if (m) {
    byId('value-scope').textContent = (valueView.failure ? 'Not refreshed: ' + valueView.failure + ' Showing the last ' : 'Last ') + m.days + ' days, measured ' + measured + '.';
    Object.assign(regions, { strip: LangSpanValue.HEADLINE.map((spec) => valueTile(LangSpanValue.tile(m, spec))), delivery: valueDelivery(m),
      backlog: valueBacklog(m), cost: valueCost(m), work: valueWork(m), flow: valueFlow(m), method: valueMethod(m), steps: valueSteps(m) });
  } else {
    byId('value-scope').textContent = 'No value data.';
    for (const name of Object.keys(regions)) regions[name] = [valueState('The value data could not be read', valueView.failure, true, name === 'strip' ? 'li' : 'div')];
  }
  byId('value-connect').hidden = !(m && m.connect);
  if (valueSizer) valueSizer.disconnect();
  for (const [name, nodes] of Object.entries(regions)) valueRegion(name).replaceChildren(...nodes.filter(Boolean));
  for (const more of view.querySelectorAll('details[data-keep]')) if (open.has(more.dataset.keep)) more.open = true;
  sizeValuePlots();
  if (valueSizer) for (const box of view.querySelectorAll('.vv-plot-box')) valueSizer.observe(box);
  if (focused >= 0 && !view.contains(document.activeElement) && stops()[focused]) stops()[focused].focus({ preventScroll: true });
}
async function refreshValue() {
  if (valueView.reading) return;
  Object.assign(valueView, { reading: true, asked: Date.now() });
  const controller = new AbortController();
  const timer = window.setTimeout(() => controller.abort(), VALUE_EVERY_MS);
  try {
    const response = await fetch('/api/value', { headers: { 'X-LangSpan-Token': token }, cache: 'no-store', signal: controller.signal });
    if (!response.ok) throw new Error('it answered HTTP ' + response.status);
    const next = LangSpanValue.model(await response.json());
    Object.assign(valueView, next.error ? { model: null, failure: next.error } : { model: next, failure: '' });
  } catch (error) {
    valueView.failure = 'The dashboard server gave no value data (' + (error && error.name === 'AbortError' ? 'no answer within 60 s' : str(error && error.message))
      + '). Check that langspan dashboard is still running.';
  } finally {
    window.clearTimeout(timer);
    valueView.reading = false;
  }
  renderValue();
}
// Called when the Value view opens, and every few seconds while it shows.
function valueDue() {
  if (!LIVE || byId('value-view').hidden || document.hidden || Date.now() - valueView.asked < VALUE_EVERY_MS) return;
  refreshValue();
}
function startValue() {
  const view = byId('value-view'), sheet = byId('value-sheet');
  view.addEventListener('click', (event) => {
    const hit = (mark) => event.target.closest('[data-' + mark + ']');
    const copy = hit('copy');
    if (hit('connect')) sheet.showModal();
    else if (hit('sheet-close')) sheet.close();
    else if (hit('value-retry')) refreshValue();
    else if (copy) {
      // Without clipboard access, select the command so one keystroke copies it.
      const said = (text) => { copy.textContent = text; window.setTimeout(() => { copy.textContent = 'Copy'; }, 1500); };
      navigator.clipboard.writeText(copy.dataset.copy).then(() => said('Copied'), () => {
        window.getSelection().selectAllChildren(copy.previousElementSibling);
        said('Selected');
      });
    }
  });
  if (!valueSizer) window.addEventListener('resize', () => window.requestAnimationFrame(sizeValuePlots));
  window.setInterval(valueDue, 5000);
}
