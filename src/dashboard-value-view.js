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

const one = (key, label, color) => [{ key, label, color: color || 's1' }];
const valueHours = (h) => (h < 1 ? [String(Math.round(h * 60)), 'min'] : h < 48 ? [h.toFixed(1), 'h'] : [(h / 24).toFixed(1), 'days']);
const valueWhen = (ms) => new Date(ms).toLocaleString(undefined, { weekday: 'short', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
// A stat card with notes under its number, for a figure with no arrow.
function valueCard(label, value, unit, ...notes) {
  const figure = add(el('p', 'kpi-value', value), unit ? el('span', 'bound', unit) : null);
  return add(el('li', 'kpi'), el('p', 'kpi-label', label), figure, ...notes.map((note) => (typeof note === 'string' ? el('p', 'kpi-note', note) : note)));
}
function valueKey(...items) {
  return add(el('div', 'vv-key'), ...items.map(([label, swatch]) => add(el('span'), el('span', 'vv-swatch ' + swatch), label)));
}

// 1. Value delivered (issue #743): the features and fixes the last 24 hours'
// releases delivered, the work waiting for a release, and each release of
// the 7 days beside the waiting work.
function valueDelivered(m) {
  if (!m.delivery.ok) return [valueState('The Git history could not be read', m.delivery.why, true)];
  const v = LangSpanValue.delivered(m), w = v.waiting;
  if (!v.releases.length && !w.total) return [valueState('No value yet', 'No release and no landed change in the last ' + m.days + ' days.')];
  const released = (label, key, better) => valueTile({ state: 'full', label, value: String(v.day[key]), unit: '',
    delta: LangSpanValue.delta(v.day[key], v.before[key], better, LangSpanValue.FORMAT.count) });
  const off = m.delivery.landed_on ? '; ' + (w.total - w.promoted) + ' not yet on the release branch' : '';
  const [age, unit] = w.hours === null ? ['none', ''] : valueHours(w.hours);
  const cards = add(el('ul', 'vv-work'), released('Features released, 24 h', 'feature', 'up'), released('Fixes released, 24 h', 'bug', null),
    valueCard('Waiting for a release', String(w.feature + w.bug), '', w.feature + ' features and ' + w.bug + ' fixes landed' + off),
    valueCard('Oldest waiting change', age, unit, w.oldest === null ? 'Nothing waits' : 'Landed ' + valueWhen(w.oldest)));
  const most = Math.max(1, w.feature + w.bug, ...v.releases.map((r) => r.feature + r.bug));
  const row = (name, sub, f, b, waiting) => {
    const bar = el('span', 'vv-rbar');
    bar.setAttribute('aria-hidden', 'true');
    for (const [n, color] of [[f, 's1'], [b, 's2']]) if (n) bar.appendChild(el('i', color)).style.width = (100 * n) / most + '%';
    const counted = add(el('span', 'vv-rn'), String(f), el('span', 'vv-sep', '·'), String(b));
    counted.setAttribute('aria-label', f + ' features, ' + b + ' fixes');
    return add(el('li', 'vv-rel' + (waiting ? ' vv-waiting' : '')), add(el('span', 'vv-rname'), el('b', null, name), el('span', null, sub)), bar, counted);
  };
  const since = w.oldest === null ? '' : 'since ' + new Date(w.oldest).toLocaleString(undefined, { weekday: 'short', hour: 'numeric' });
  const ledger = add(el('div', 'vv-chart'), el('h3', null, 'Per release, last ' + m.days + ' days'), el('p', 'vv-chart-sub', 'Newest first. Enablers are counted in the table, not drawn'),
    valueKey(['Features', 's1'], ['Fixes', 's2'], ['Not released yet', 'vv-wait-i']),
    add(el('ol', 'vv-rels'), row('Waiting', since, w.feature, w.bug, true), ...v.releases.map((r) => row(r.tag, valueWhen(r.at), r.feature, r.bug))));
  const every = valueMore('val', 'Every release', valueTable(['Release', 'Published', 'Features', 'Fixes', 'Enablers', 'No type'],
    v.releases.map((r) => [r.tag, valueWhen(r.at), String(r.feature), String(r.bug), String(r.enabler), String(r.unclassified)]), 'Every release and what it delivered'));
  return [cards, ledger, every];
}

// 2. Delivery performance: DORA's four keys over the 7 days, each with its
// band and a line of its days, then a small chart of each, the batch size
// and every day's numbers.
function valueDoraCard(m, spec, days, note) {
  const t = LangSpanValue.dora(m, spec), node = el('li', 'kpi' + (t.state === 'connect' ? ' vv-off' : ''));
  add(node, el('p', 'kpi-label', t.label), add(el('p', 'kpi-value', t.state === 'full' ? t.value : '–'), t.state === 'full' && t.unit ? el('span', 'bound', t.unit) : null));
  if (t.state === 'connect') return add(node, connectLink());
  if (t.state !== 'full') return add(node, el('p', 'kpi-note', t.state === 'failed' ? 'Not read: ' + t.why : 'No value in the last ' + m.days + ' days'));
  const mark = { Elite: 'check', High: 'check', Medium: 'warn', Low: 'fail' }[t.band] || 'arrow-flat';
  add(node, add(el('p', 'vv-band vv-' + t.tone), icon(mark), t.band || 'No band'), el('p', 'kpi-note', note));
  const drawn = LangSpanValue.spark(days, spec.key);
  if (!drawn) return add(node, el('p', 'kpi-note', 'Too few days for a trend'));
  const line = shapesSvg('vv-spark', drawn, null);
  line.setAttribute('preserveAspectRatio', 'none');
  return add(node, line);
}
function valueDora(m) {
  const days = LangSpanValue.daily(m), week = (from) => (m[from].ok ? (m[from].dora || {}).last_7d || {} : {});
  const git = week('delivery'), gh = week('github');
  const notes = { deploys: count(git.deploys) + ' releases in ' + m.days + ' days', lead_h: 'Median, landed to released',
    cfr: count(gh.main_fail) + ' of ' + count(gh.main_runs) + ' main CI runs failed', recover_min: 'Median, red to green on main' };
  const cards = add(el('ul', 'vv-work vv-dora4'), ...LangSpanValue.DORA.map((spec) => valueDoraCard(m, spec, days, notes[spec.key])));
  const at24 = { hours: 24, rows: days };
  const charts = valueCharts(m, [
    Object.assign({ from: 'delivery', title: 'Releases', kind: 'bars', whole: true, series: one('deploys', 'Releases'), what: 'releases' }, at24),
    Object.assign({ from: 'delivery', title: 'Lead time', sub: 'Hours, landed to released', kind: 'line', series: one('lead_h', 'Median'), unit: ' h',
      target: { v: 24, label: 'Elite: 1 day' }, what: 'released changes' }, at24),
    Object.assign({ from: 'github', title: 'Change failure rate', sub: 'Main CI runs failed', kind: 'bars', zero: true,
      series: [{ key: 'cfr', label: 'Failed', color: 's1', over: 'sbad' }], unit: '%', target: { v: 5, label: 'Elite: 5%' },
      what: 'completed CI runs on main', needs: 'failed runs on main from GitHub Actions' }, at24),
    Object.assign({ from: 'github', title: 'Time to restore', sub: 'Minutes, red to green', kind: 'line', series: one('recover_min', 'Restore'), unit: ' min',
      target: { v: 60, label: 'Elite: 60 min' }, what: 'red runs on main', needs: 'when main went red and green again' }, at24)], 'small');
  const d = m.delivery.ok ? m.delivery.dora || {} : {}, promotions = m.delivery.ok ? m.delivery.promotions : null;
  const batch = !m.delivery.ok ? null : Array.isArray(promotions)
    ? 'Batch size: a median of ' + (typeof d.batch === 'number' ? d.batch : 'no') + ' landings per promotion over ' + promotions.length + ' promotions to the release branch in the last ' + m.days + ' days.'
    : 'Batch size: not measured. Changes land on the release branch itself; name the branch they land on first with git config langspan.dashboardLanded BRANCH.';
  const columns = [['Releases', 'deploys', 'delivery'], ['Lead time (h)', 'lead_h', 'delivery'], ['Main runs', 'main_runs', 'github'],
    ['Failed', 'main_fail', 'github'], ['Failure rate (%)', 'cfr', 'github'], ['Restore (min)', 'recover_min', 'github']].filter((c) => m[c[2]].ok);
  const table = LangSpanValue.table(days, columns, valueClock, 24);
  return [cards, charts, batch ? add(el('p', 'vv-gap'), batch) : null,
    add(el('p', 'vv-gap'), icon('arrow-flat'), 'Not measured yet: released changes that later needed a fix. That needs a fix to name the change it repairs.'),
    valueMore('dora', 'Every day', valueTable(table.head, table.body, 'DORA keys, one row per day'))];
}

// 4. Backlog: open issues by type, and the open ones the repository ranks
// highest by WSJF, by number.
function valueBacklog(m) {
  const g = m.github;
  if (m.connect) return [add(valueState('Needs GitHub', 'Open issues and their types come from GitHub issues.'), connectLink())];
  if (!g.ok) return [valueState('GitHub could not be read', g.why, true)];
  const types = g.open_by_type || {}, open = ['story', 'bug', 'enabler', 'epic', 'untyped'].reduce((n, t) => n + count(types[t]), 0);
  const names = { story: 'Open stories', bug: 'Open bugs', enabler: 'Open enablers', epic: 'Open epics', untyped: 'Open, no type' };
  const cards = add(el('ul', 'vv-work'), ...Object.keys(names).filter((t) => ['story', 'bug'].includes(t) || count(types[t]))
    .map((t) => valueCard(names[t], String(count(types[t])), '')));
  const r = g.ranking || {};
  if (r.state !== 'ok') return [cards, add(el('p', 'vv-gap'), icon('arrow-flat'), str(r.detail || r.error || 'The answer has no ranking.'))];
  const top = Array.isArray(r.top) ? r.top.filter((t) => t && typeof t.issue === 'number') : [];
  // The issue's number only: the page holds no address beyond its own origin.
  const body = top.map((t) => {
    const link = el('span', 'vv-claim', '#' + t.issue);
    const how = el('span', 'vv-how', 'value ' + count(t.value) + ', time ' + count(t.time) + ', risk ' + count(t.risk) + ', size ' + count(t.size));
    return add(el('tr'), add(el('th'), link, how), el('td', null, str(t.type)), el('td', 'vv-n', typeof t.wsjf === 'number' ? t.wsjf.toFixed(1) : ''));
  });
  const head = add(el('tr'), ...['Issue', 'Type', 'WSJF'].map((h) => el('th', h === 'WSJF' ? 'vv-n' : null, h)));
  for (const cell of head.children) cell.scope = 'col';
  const table = add(el('div', 'vv-tw'), add(el('table', 'vv-table vv-claims'), add(el('thead'), head), add(el('tbody'), ...body)));
  table.setAttribute('role', 'region');
  table.setAttribute('aria-label', 'The open issues with the highest WSJF');
  table.tabIndex = 0;
  return [cards, top.length ? table : null, add(el('p', 'vv-gap'), open + ' open issues. ' + count(r.ranked_open) + ' of the ' + count(r.ranked)
    + ' issues scored in ' + str(r.source) + ' are open' + (top.length ? '; the ' + top.length + ' with the highest WSJF are listed.' : '.'))];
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
// 3. Work mix (issues #736, #741): landed changes by class against the
// repository's target, or the default, in one bar per period with the
// target's two marks, then each class's and each type's numbers.
const MIX_NAMES = { feature: 'Features', bug: 'Bugs', enabler: 'Enablers', unclassified: 'No type' };
const MIX_COLORS = { feature: 's1', bug: 's2', enabler: 's3', unclassified: 's0' };
function valueMixBar(label, w) {
  const track = el('div', 'vv-mix-bar');
  track.setAttribute('role', 'img');
  track.setAttribute('aria-label', label + ': ' + w.parts.map((p) => MIX_NAMES[p.key].toLowerCase() + ' ' + (p.share || 0) + '%').join(', '));
  for (const p of w.parts) if (p.count) track.appendChild(el('i', MIX_COLORS[p.key], (p.share || 0) + '%')).style.width = (100 * p.count) / w.total + '%';
  for (const at of w.ticks) track.appendChild(el('span', 'vv-tick')).style.left = at + '%';
  return add(el('div', 'vv-mix'), add(el('div', 'vv-mix-l'), el('b', null, label), el('span', null, w.total + ' changes')), track);
}
function valueMix(m) {
  if (!m.delivery.ok) return [valueState('The Git history could not be read', m.delivery.why, true)];
  const mix = m.delivery.mix || {}, policy = m.delivery.policy || {};
  const day = LangSpanValue.mix(mix.last_24h, policy), week = LangSpanValue.mix(mix.last_7d, policy);
  if (!week.total) return [valueState('No value yet', 'No change landed in the last ' + m.days + ' days.')];
  const target = week.target;
  const said = (w) => {
    const share = w.parts[0].share;
    if (!target || typeof share !== 'number') return 'No features to compare';
    const under = target.feature - share;
    return 'Features at ' + share + '%, ' + (under > 0 ? under + ' points under' : 'on or above') + ' the ' + target.feature + '% target';
  };
  const key = [...Object.keys(MIX_NAMES).map((k) => [MIX_NAMES[k], MIX_COLORS[k]]),
    ...(target ? [[(policy.state === 'ok' ? 'Target ' : 'Default target ') + target.feature + ' / ' + target.bug + ' / ' + target.enabler, 'vv-tick-k']] : [])];
  const chart = add(el('div', 'vv-chart'), valueKey(...key), valueMixBar('Last 24 hours', day), valueMixBar('Last 7 days', week),
    el('p', 'vv-chart-sub vv-mix-note', said(day) + ' in the last 24 hours. ' + said(week) + ' over 7 days.'));
  const cell = (w, k) => { const p = w.parts.find((x) => x.key === k); return p.count + ' (' + (p.share || 0) + '%)'; };
  const classes = valueMore('mix', 'Numbers', valueTable(['Kind', 'Target', 'Last 24 h', 'Last 7 days'],
    Object.keys(MIX_NAMES).map((k) => [MIX_NAMES[k], target && typeof target[k] === 'number' ? target[k] + '%' : '–', cell(day, k), cell(week, k)]), 'Landed work by kind against the target'));
  const types = [['feat', 'Features'], ['fix', 'Fixes'], ['test', 'Tests'], ['docs', 'Docs'], ['refactor', 'Refactors'], ['chore', 'Chores'], ['ci', 'CI'], ['other', 'Other']];
  const typed = (w, k) => { const e = ((w || {}).types || {})[k] || {}; return typeof e.count === 'number' ? e.count + (typeof e.share === 'number' ? ' (' + e.share + '%)' : '') : '0'; };
  const byType = valueTable(['Type', 'Last 24 h', 'Last 7 days'], [...types.map(([k, label]) => [label, typed(mix.last_24h, k), typed(mix.last_7d, k)]),
    ['All landed', String(day.total), String(week.total)]], 'Landed work by Conventional Commits type');
  byType.querySelector('tbody').lastChild.className = 'vv-all';
  const why = policy.state === 'ok' ? null : add(el('p', 'vv-gap'), icon('arrow-flat'), str(policy.detail || policy.error));
  return [chart, why, classes, valueMore('mix-types', 'By commit type', byType), ...valueWip(m.wip)];
}
// Work in progress by area (issue #741): the sessions working now on each
// area's issues against the policy's limit per area.
function valueWip(w) {
  if (!w.ok) return w.why ? [add(el('p', 'vv-gap'), icon('arrow-flat'), 'Work in progress by area: ' + w.why)] : [];
  const plural = (n, one, many) => n + ' ' + (n === 1 ? one : many);
  const against = w.limit === null ? 'with no limit per area' : 'against a limit of ' + w.limit + ' per area';
  const lead = plural(w.working, 'session', 'sessions') + ' working now, ' + against + '. '
    + (w.over ? plural(w.over, 'area is', 'areas are') + ' over it.' : 'No area is over it.')
    + (w.no_issue ? ' ' + plural(w.no_issue, 'session names', 'sessions name') + ' no issue.' : '');
  const rows = w.rows.map((r) => [r.area || 'No area', r.sessions + (r.over ? ' (over the limit)' : ''), r.issues.map((n) => '#' + n).join(', ') || '–']);
  return [el('p', 'vv-chart-sub vv-wip', lead),
    valueMore('wip', 'Work in progress by area', valueTable(['Area', 'Sessions', 'Issues'], rows, 'Sessions working now by area'))];
}
// The landing queue (issue #814): what waits for the integration branch to
// turn green and how long, and how the queued landings that ran ended.
function valueQueue(q) {
  if (!q.ok) return [];
  const plural = (n, one, many) => n + ' ' + (n === 1 ? one : many);
  const took = (ms) => valueHours(ms / 3600000).join(' ');
  const d = q.day;
  const lead = 'Landing queue: ' + plural(q.waiting.length, 'landing waits', 'landings wait') + ' for the integration branch to turn green'
    + (q.longest === null ? '. ' : ', the longest for ' + took(q.longest) + '. ')
    + 'In the last 24 hours ' + plural(d.ran, 'queued landing ran', 'queued landings ran') + ' and ' + d.landed + ' landed'
    + (d.median === null ? '.' : ', after a median wait of ' + took(d.median) + ' (longest ' + took(d.max) + ').');
  const when = (ms) => (ms === null ? '–' : valueWhen(ms));
  const rows = [...q.waiting.map((w) => [when(w.queued), 'Waiting', took(w.waited) + ' so far', String(w.commits), '–']),
    ...q.ran.map((r) => [when(r.queued), when(r.ran), took(r.waited), String(r.commits), r.result || '–'])];
  return [el('p', 'vv-chart-sub vv-queue', lead),
    rows.length ? valueMore('queue', 'Queued landings', valueTable(['Queued', 'Ran', 'Waited', 'Commits', 'Result'], rows, 'Landings queued while the integration branch was red, waiting first')) : null];
}
function valueMethod(m) {
  const source = (s) => (s.ok ? str(s.source) : 'Not read: ' + s.why);
  return [facts([['Released', 'A change is released by the first tag on the release branch that contains it. Lead time runs from its landing to then.'],
    ['Landed', 'The commit time on the branch changes land on: the landing branch where one is set, otherwise the release branch.'],
    ['Kinds', 'From the Conventional Commits type: feat is a feature, fix a bug, test, docs, refactor, chore and ci enablers, anything else no type.'],
    ['Promotion', 'The first release-branch commit that carries a landing’s tree. Its batch is the landings it was the first to carry.'],
    ['Change failure rate', 'Failed main CI runs over completed ones; main’s CI stands in for production.'],
    ['Time to restore', 'From the first failed main run of a red streak finishing to the next green run finishing.'],
    ['Days', 'Seven 24-hour spans ending now, lined up with the ' + m.hours + '-hour windows.'],
    ['Bands', 'Deployment frequency elite at a release a day, high at one a week. Lead time elite under a day, high under a week, medium under 30 days. Change failure rate elite to 5%, high to 10%, medium to 15%. Time to restore elite under an hour, high under a day, medium under a week.'],
    ['WSJF', 'Weighted shortest job first: value, time criticality and risk reduction added up, over the job size, as the repository scores them.'],
    ['Arrows', 'Change from the 24 hours before. Green is better, red is worse, gray has no better direction.'],
    ['Trend', 'Least-squares line over the closed days or windows, drawn when at least 3 have a value.'],
    ['Coordinator', source(m.coordination)], ['Git', source(m.delivery)], ['GitHub', m.connect ? 'Not connected' : source(m.github)]]),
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
  const regions = { val: [], dora: [], mix: [], backlog: [], work: [] };
  if (m) {
    byId('value-scope').textContent = (valueView.failure ? 'Not refreshed: ' + valueView.failure + ' Showing the last ' : 'Last ') + m.days + ' days, measured ' + measured + '.';
    Object.assign(regions, { val: valueDelivered(m), dora: valueDora(m), mix: valueMix(m), backlog: valueBacklog(m), work: valueWork(m).concat(valueQueue(m.queue)),
      method: valueMethod(m), steps: valueSteps(m) });
  } else {
    byId('value-scope').textContent = 'No value data.';
    for (const name of Object.keys(regions)) regions[name] = [valueState('The value data could not be read', valueView.failure, true)];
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
