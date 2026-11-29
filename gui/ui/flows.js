'use strict';
// The Processes screen: the state and sequence diagrams in
// docs/architecture/flows, the code each step names, and whether a person has
// checked one against the other. A diagram here is written by a person or an
// agent: nothing says it is right until someone reads the code and says so.
// Page text and code are shown as text.

const flowScreen = { data: null, selected: null, view: 'diagram', step: null, editing: null, request: 0, checking: null, dragging: false };

const FLOW_STATUS = {
  draft: ['draft, not reviewed', 'dim'], reviewed: ['reviewed', 'good'], 'code-changed': ['code changed', 'warn'],
  'diagram-changed': ['diagram edited', 'warn'], broken: ['broken', 'bad'],
};
const FLOW_LINK = { reviewed: ['as reviewed', 'good'], changed: ['changed since review', 'warn'], new: ['not reviewed', 'dim'], missing: ['not found', 'bad'] };
const FLOW_MEANS = {
  draft: 'No one has checked this against the code yet. Read the linked code for each step, then mark it reviewed.',
  reviewed: 'A person checked this, and neither the diagrams nor the linked code has changed since. Code that no step links to is not watched.',
  'code-changed': 'Linked code changed since the review. The diagram may or may not still be true: read what changed.',
  'diagram-changed': 'The diagram was edited since the review. Check the new version against the code.',
  broken: 'This cannot be checked until the page is fixed.',
};

const theFlow = () => flowScreen.data?.flows.find((f) => f.name === flowScreen.selected);
const flowChip = (status) => h('i', { class: 'ev ' + FLOW_STATUS[status][1] }, FLOW_STATUS[status][0]);
const flowClip = (value, most) => (value.length > most ? `${value.slice(0, most - 1)}…` : value);
/** `[*]` is kept as `start:` or `end:`, followed by the state it is within. */
const flowEnd = (id) => (id.startsWith('start:') ? 'start' : id.startsWith('end:') ? 'end' : null);

async function loadFlows(quiet) {
  const mine = ++flowScreen.request;
  const dir = viz.dir;
  if (!quiet) $('fl-list').replaceChildren(h('div', { class: 'ph' }, 'Reading the processes…'));
  const [data, changes, checking] = await Promise.all([
    invoke('flows_list', { dir }).catch((error) => ({ error: String(error) })),
    quiet ? null : invoke('map_changes', { dir }).catch(() => null),
    invoke('models_running').catch(() => null),
  ]);
  if (mine !== flowScreen.request) return;
  const checkingChanged = JSON.stringify(checking) !== JSON.stringify(flowScreen.checking);
  flowScreen.checking = checking;
  if (changes) viz.checkouts = changes.checkouts;
  fillPicker('fl-folder');
  $('fl-new').disabled = !!data.error;
  if (data.error) {
    flowScreen.data = null;
    $('fl-list').replaceChildren(h('div', { class: 'ph' }, data.error));
    $('fl-detail').replaceChildren();
    return;
  }
  // Redrawing what has not changed would lose where the person scrolled to.
  // Nor in the middle of moving a box.
  const same = (quiet && !checkingChanged && JSON.stringify(data) === JSON.stringify(flowScreen.data)) || flowScreen.dragging;
  flowScreen.data = data;
  if (!theFlow()) {
    flowScreen.selected = (data.flows.find((f) => !['reviewed', 'draft'].includes(f.status)) || data.flows[0])?.name ?? null;
    flowScreen.step = null;
  }
  if (!same) drawFlowScreen();
}

function drawFlowScreen() {
  const flows = flowScreen.data?.flows || [];
  const need = flows.filter((f) => !['reviewed', 'draft'].includes(f.status)).length;
  $('fl-sub').textContent = flows.length ? (need ? `${need} of ${flows.length} need you` : plural1(flows.length, 'process page')) : '';
  $('fl-list').replaceChildren(...(flows.length ? flows.map((f) => h('button', { class: 'row vz-rule' + (f.name === flowScreen.selected ? ' sel' : ''), onclick: () => { if (f.name !== flowScreen.selected) { flowScreen.selected = f.name; flowScreen.step = null; } drawFlowScreen(); } },
    h('span', { class: 'grow' }, h('b', {}, f.title), h('small', {}, `${f.name}.md`)), modelFails(f) ? h('i', { class: 'ev bad' }, 'model fails') : null, flowChip(f.status)))
    : [h('div', { class: 'ph' }, 'No processes yet. Start one for something that goes through steps and can fail, such as a handoff or signing in.')]));
  drawFlow();
}

function drawFlow() {
  const root = $('fl-detail');
  const flow = theFlow();
  if (!flow) {
    root.replaceChildren(h('div', { class: 'wt' }, h('b', {}, 'Process')), h('div', { class: 'talk' }, 'A process page holds a state or sequence diagram, with each step linked to the code that does it.'));
    return;
  }
  if (flowScreen.editing?.name === flow.name) { drawFlowEditor(root, flow); return; }
  const kept = root.querySelector('.vz-body');
  const scrolled = kept && root.dataset.shows === `${flow.name} ${flowScreen.view}` ? [kept.scrollLeft, kept.scrollTop] : null;
  root.dataset.shows = `${flow.name} ${flowScreen.view}`;
  const tabs = h('div', { class: 'seg' }, ...[['diagram', 'Diagram'], ['code', `Linked code (${flow.links.length})`], ['model', flow.checks.length ? `Model (${flow.checks.length})` : 'Model'], ['page', 'Page']].map(([key, name]) => h('button', { class: flowScreen.view === key ? 'on' : '', onclick: () => { flowScreen.view = key; drawFlow(); } }, name)));
  const body = h('div', { class: 'vz-body' }, flowScreen.view === 'diagram' ? flowDiagramView(flow) : flowScreen.view === 'code' ? flowCodeView(flow.links) : flowScreen.view === 'model' ? flowModelView(flow) : h('div', { class: 'code vz-md' }, ...flow.text.split('\n').slice(0, 3000).map((line) => h('div', {}, line || ' '))));
  const why = flow.why.length ? h('p', {}, flow.why.slice(0, 6).join(' · ')) : null;
  root.replaceChildren(
    h('div', { class: 'wt' }, h('b', {}, flow.title), flowChip(flow.status), h('span', { style: { 'margin-left': 'auto' } }), tabs),
    h('div', { class: 'vz-note' }, FLOW_MEANS[flow.status], why),
    body,
    h('div', { class: 'acts' },
      h('button', { class: 'go', disabled: flow.status === 'broken' || flow.status === 'reviewed', onclick: () => reviewFlow(flow) }, 'Mark reviewed'),
      h('button', { class: 'ghost', onclick: () => { flowScreen.editing = { name: flow.name, version: flow.version, text: flow.text }; drawFlow(); } }, 'Edit page'),
      h('button', { class: 'ghost', onclick: () => draftFlow(flow) }, 'Draft with an agent')));
  if (scrolled) [body.scrollLeft, body.scrollTop] = scrolled;
}

// ----------------------------------------------------------------- the views

function flowDiagramView(flow) {
  const out = h('div', { class: 'vz-diagrams' });
  flow.diagrams.forEach((diagram, which) => {
    const picked = flowScreen.step?.[0] === which ? flowScreen.step[1] : null;
    const pick = (i) => { flowScreen.step = picked === i ? null : [which, i]; drawFlow(); };
    const state = diagram.kind === 'state';
    const scroll = h('div', { class: 'vz-scroll' });
    // Drawn again while a box is dragged, with it where the pointer is.
    const draw = (moving = null) => {
      const onBox = (id, e, at) => (state ? dragState(flow, which, id, e, at, draw) : dragParticipant(flow, which, id, e, at, draw));
      const drawing = state
        ? stateDrawing(diagram, flow, picked, pick, { placed: { ...(flow.layout[which] || {}), ...(moving || {}) }, onBox })
        : sequenceDrawing(diagram, flow, picked, pick, { moving, onBox });
      scroll.replaceChildren(drawing);
      return drawing;
    };
    draw();
    const names = new Map(diagram.boxes.map((b) => [b.id, flowEnd(b.id) || b.label]));
    const tool = (label, title, onclick) => h('button', { class: 'ghost', title, onclick }, label);
    out.append(h('section', {},
      h('div', { class: 'vz-tools' }, h('h5', {}, state ? 'States' : 'Sequence'),
        h('small', {}, state ? 'Drag a state to move it; click one to rename or delete it.' : 'Drag a participant to reorder; click one to rename or delete it.'),
        h('span', { style: { 'margin-left': 'auto' } }),
        tool(state ? '+ State' : '+ Participant', '', () => boxDialog(flow, which, null)),
        tool(state ? '+ Step' : '+ Message', '', () => stepDialog(flow, which, null)),
        state && flow.layout[which] ? tool('Reset layout', 'Place the states automatically again', () => saveLayout(flow, which, null)) : null),
      scroll,
      diagram.unread.length ? h('p', { class: 'vz-callout' }, `Not drawn here (GitHub may draw them):\n${diagram.unread.slice(0, 8).join('\n')}`) : null,
      h('div', { class: 'vz-steps' }, ...diagram.steps.map((step, i) => {
        const links = step.code.map((name) => flow.links.find((l) => l.name === name)).filter(Boolean);
        return h('div', { class: 'vz-step' + (picked === i ? ' sel' : '') },
          h('button', { onclick: () => pick(i) }, h('em', {}, String(i + 1)), h('span', {}, h('b', {}, step.text || '(no label)'), h('small', {}, `${names.get(step.from)} → ${names.get(step.to)}`)),
            links.length ? flowChip(flowWorst(links)) : h('i', { class: 'ev dim' }, 'no code')),
          picked === i ? (links.length ? flowCodeView(links) : h('p', { class: 'muted' }, 'This step names no code, so nothing will flag it when behaviour changes. Edit the step to link some.')) : null,
          picked === i ? h('div', { class: 'vz-chips vz-step-acts' }, h('button', { class: 'ghost', onclick: () => stepDialog(flow, which, i) }, state ? 'Edit step' : 'Edit message'),
            h('button', { class: 'ghost', onclick: () => deleteStep(flow, which, i) }, 'Delete')) : null);
      }))));
  });
  if (!flow.diagrams.length) out.append(h('p', { class: 'muted' }, 'There is no state or sequence diagram to draw. See the Page tab.'));
  return out;
}

/** How a step stands, from its links, in the page's own words. */
function flowWorst(links) {
  if (links.some((l) => l.state === 'missing')) return 'broken';
  if (links.some((l) => l.state === 'changed')) return 'code-changed';
  return links.some((l) => l.state === 'new') ? 'draft' : 'reviewed';
}

function flowCodeView(links) {
  if (!links.length) return h('p', { class: 'muted vz-pad' }, 'No code is linked, so nothing will flag this page when behaviour changes.');
  return h('div', { class: 'vz-codes' }, ...links.map((l) => h('div', {},
    h('div', { class: 'vz-line' }, h('button', { class: 'vz-chip', title: 'Open in the map', onclick: () => l.path && showMap(l.path) }, l.name), h('i', { class: 'ev ' + FLOW_LINK[l.state][1] }, FLOW_LINK[l.state][0]), l.why ? h('small', {}, l.why) : null),
    l.excerpt ? h('pre', { class: 'vz-excerpt' }, ...l.excerpt.split('\n').map((line, i) => h('div', {}, h('em', {}, line === '…' ? '' : String(l.line + i)), line || ' '))) : null)));
}

/** A step drawn so it can be pointed at and chosen. */
function flowHit(parts, i, picked, pick, title) {
  const g = svgEl('g', { class: 'hit' + (picked === i ? ' picked' : '') });
  const tip = svgEl('title', {});
  tip.textContent = title;
  g.append(tip, ...parts);
  g.addEventListener('click', () => pick(i));
  return g;
}

const flowStale = (flow, step) => step.code.some((name) => flow.links.find((l) => l.name === name)?.state === 'changed');

/** States in rows, each below what first leads to it, ends below all that
 *  reaches them. Between two rows is a band that holds no box: every step to
 *  the next row has its own line of it for its label, and every other step
 *  goes through the bands to a lane at the side, so no arrow passes behind a
 *  state it has nothing to do with. */
function stateDrawing(diagram, flow, picked, pick, { placed = {}, onBox = null } = {}) {
  const ids = diagram.boxes.map((b) => b.id);
  const next = new Map(ids.map((id) => [id, []]));
  for (const s of diagram.steps) next.get(s.from)?.push(s.to);
  // A state that holds others leads to where they start.
  const holds = ids.filter((id) => ids.includes(`start:${id}`)).map((id) => [id, `start:${id}`]);
  for (const [from, to] of holds) next.get(from).push(to);
  const entered = new Set([...next.values()].flat());
  const row = new Map();
  const queue = [];
  const from = (id) => { if (!row.has(id)) { row.set(id, 0); queue.push(id); } };
  ids.filter((id) => id === 'start:' || !entered.has(id)).forEach(from);
  let head = 0;
  for (const id of [...ids, null]) {
    while (head < queue.length) {
      const at = queue[head++];
      for (const to of next.get(at) || []) if (!row.has(to)) { row.set(to, row.get(at) + 1); queue.push(to); }
    }
    if (id) from(id);
  }
  for (const id of ids.filter((id) => id.startsWith('end:'))) row.set(id, Math.max(row.get(id), ...diagram.steps.filter((s) => s.to === id).map((s) => row.get(s.from) + 1)));
  const rows = Array.from({ length: Math.max(0, ...row.values()) + 1 }, () => []);
  for (const id of ids) rows[row.get(id)].push(id);
  const label = new Map(diagram.boxes.map((b) => [b.id, b]));
  const width = (id) => (flowEnd(id) ? 20 : Math.max(110, flowClip(label.get(id).label, 28).length * 7.4 + 28));
  const height = (id) => (flowEnd(id) ? 20 : label.get(id).group ? 44 : 34);
  const rowBy = (s) => row.get(s.to) - row.get(s.from);
  const nextRow = (s) => s.from !== s.to && rowBy(s) === 1;
  const side = diagram.steps.filter((s) => s.from !== s.to && rowBy(s) !== 1);
  const down = side.filter((s) => rowBy(s) > 1);
  const up = side.filter((s) => rowBy(s) <= 0);
  // The band under row n; band 0 is above the first row.
  const LINE = 18;
  const bands = Array.from({ length: rows.length + 1 }, (_, n) => {
    const straight = diagram.steps.filter((s) => nextRow(s) && row.get(s.from) === n - 1).length;
    const leaving = side.filter((s) => row.get(s.from) === n - 1).length;
    const arriving = side.filter((s) => row.get(s.to) === n).length;
    return { straight, leaving, arriving, tall: Math.max(n ? 46 : 20, 22 + straight * LINE + (leaving + arriving) * 8), used: [0, 0, 0] };
  });
  const top = [];
  let bottom = 0;
  rows.forEach((r, n) => { top[n] = bottom + bands[n].tall; bottom = top[n] + 44; });
  const GAP = 56;
  const beside = (id) => Math.max(0, ...diagram.steps.flatMap((s, i) => (s.from === id && s.to === id ? [flowClip(s.text, 30).length * 6 + 70] : [])));
  const rowWidth = rows.map((r) => r.reduce((sum, id) => sum + width(id) + beside(id) + GAP, -GAP));
  const LANE = 24;
  const left = 30 + down.length * LANE + (down.length ? 40 : 0);
  const middle = left + Math.max(...rowWidth, 260) / 2;
  const loops = diagram.steps.some((s) => s.from === s.to);
  const sheetWidth = middle + Math.max(...rowWidth, 260) / 2 + 30 + up.length * LANE + (up.length ? 40 : 0) + (loops ? 200 : 20);
  const place = new Map();
  rows.forEach((r, n) => {
    let x = middle - rowWidth[n] / 2;
    for (const id of r) {
      place.set(id, [x, top[n] + (44 - height(id)) / 2, width(id), height(id)]);
      x += width(id) + beside(id) + GAP;
    }
  });
  // Placed by hand: those boxes where they were put, and arrows straight
  // between boxes, since the rows no longer hold.
  const free = ids.some((id) => placed[id]);
  for (const id of ids) if (placed[id]) place.set(id, [placed[id][0], placed[id][1], width(id), height(id)]);
  const extent = (k) => Math.max(...[...place.values()].map((p) => p[k] + p[k + 2]));
  const { board, arrow } = free ? dSheet(Math.max(sheetWidth, extent(0) + 200), Math.max(bottom, extent(1) + 60)) : dSheet(sheetWidth, bottom + bands[rows.length].tall);
  for (const [a, b] of holds) {
    const [x1, y1] = boxEdge(place.get(a), place.get(b)[0] + 10, place.get(b)[1] + 10);
    const [x2, y2] = [place.get(b)[0] + 10, place.get(b)[1]];
    board.append(svgEl('path', { d: `M${x1} ${y1} L${x2} ${y2}`, class: 'edge dash' }), dLabel(x1 + (x2 - x1) * 0.75, y1 + (y2 - y1) * 0.75, 'inside'));
  }
  const parallel = new Map();
  const freeLabels = [];
  const lanes = [0, 0];
  const drawn = [];
  const words = [];
  diagram.steps.forEach((step, i) => {
    const a = place.get(step.from);
    const b = place.get(step.to);
    if (!a || !b) return;
    const by = rowBy(step);
    const text = `${i + 1}${step.text ? ` · ${flowClip(step.text, 30)}` : ''}`;
    const wide = text.length * 6 + 8;
    const pair = `${step.from} ${step.to}`;
    const nth = parallel.get(pair) || 0;
    parallel.set(pair, nth + 1);
    const under = row.get(step.from) + 1;
    let d;
    let at;
    if (free && step.from !== step.to) {
      // Steps between the same two states fan out, either way round.
      const both = diagram.steps.filter((s) => (s.from === step.from && s.to === step.to) || (s.from === step.to && s.to === step.from));
      const k = both.indexOf(step);
      const [ca, cb] = [[a[0] + a[2] / 2, a[1] + a[3] / 2], [b[0] + b[2] / 2, b[1] + b[3] / 2]];
      const flip = step.from < step.to ? 1 : -1;
      const len = Math.hypot(cb[0] - ca[0], cb[1] - ca[1]) || 1;
      const bend = (k - (both.length - 1) / 2) * 44 * flip;
      const mid = [(ca[0] + cb[0]) / 2 - ((cb[1] - ca[1]) / len) * bend, (ca[1] + cb[1]) / 2 + ((cb[0] - ca[0]) / len) * bend];
      const [x1, y1] = boxEdge(a, ...mid);
      const [x2, y2] = boxEdge(b, ...mid);
      d = `M${x1} ${y1} Q${mid[0]} ${mid[1]} ${x2} ${y2}`;
      // The label at the first point along the arrow where it covers no
      // state and no other label.
      const point = (t) => [(1 - t) ** 2 * x1 + 2 * (1 - t) * t * mid[0] + t * t * x2, (1 - t) ** 2 * y1 + 2 * (1 - t) * t * mid[1] + t * t * y2];
      const hits = ([cx, cy]) => {
        const r = [cx - wide / 2 - 3, cy - 10, wide + 6, 20];
        const meets = ([x, y, w, ht]) => r[0] < x + w && x < r[0] + r[2] && r[1] < y + ht && y < r[1] + r[3];
        return [...place.values()].some(meets) || freeLabels.some(meets);
      };
      at = [0.5, 0.4, 0.6, 0.3, 0.7, 0.25, 0.75, 0.2, 0.8].map(point).find((p) => !hits(p)) || point(0.5);
      freeLabels.push([at[0] - wide / 2, at[1] - 8, wide, 16]);
    } else if (step.from === step.to) {
      const x = a[0] + a[2];
      d = `M${x} ${a[1] + 8} C${x + 40 + nth * 14} ${a[1] - 6} ${x + 40 + nth * 14} ${a[1] + a[3] + 6} ${x} ${a[1] + a[3] - 8}`;
      at = [x + 36 + nth * 14 + wide / 2, a[1] + a[3] / 2 + nth * 16];
    } else if (by === 1) {
      const fan = diagram.steps.filter((s) => `${s.from} ${s.to}` === pair).length;
      const shift = (nth - (fan - 1) / 2) * Math.min(26, (Math.min(a[2], b[2]) - 20) / Math.max(1, fan - 1) || 0);
      const [x1, y1, x2, y2] = [a[0] + a[2] / 2 + shift, a[1] + a[3], b[0] + b[2] / 2 + shift, b[1]];
      const k = (y2 - y1) / 2;
      d = `M${x1} ${y1} C${x1} ${y1 + k} ${x2} ${y2 - k} ${x2} ${y2}`;
      // The label sits where the curve crosses its own line of the band.
      const wanted = top[under - 1] + 44 + 14 + bands[under].used[0]++ * LINE;
      let x = x1;
      let nearest = Infinity;
      for (let t = 0; t <= 1; t += 0.02) {
        const y = (1 - t) ** 3 * y1 + 3 * (1 - t) ** 2 * t * (y1 + k) + 3 * (1 - t) * t ** 2 * (y2 - k) + t ** 3 * y2;
        if (Math.abs(y - wanted) < nearest) { nearest = Math.abs(y - wanted); x = (1 - t) ** 3 * x1 + 3 * (1 - t) ** 2 * t * x1 + 3 * (1 - t) * t ** 2 * x2 + t ** 3 * x2; }
      }
      at = [x, wanted];
    } else {
      const goingDown = by > 1;
      const sign = goingDown ? -1 : 1;
      const lane = lanes[goingDown ? 0 : 1]++;
      const x = goingDown ? left - 24 - lane * LANE : middle + Math.max(...rowWidth, 260) / 2 + 24 + lane * LANE;
      const x1 = a[0] + a[2] / 2 + sign * a[2] * 0.3;
      const x2 = b[0] + b[2] / 2 + sign * b[2] * 0.3;
      const out = top[under - 1] + 44 + 8 + bands[under].straight * LINE + bands[under].used[1]++ * 8;
      const into = top[row.get(step.to)] - 8 - bands[row.get(step.to)].used[2]++ * 8;
      d = `M${x1} ${a[1] + a[3]} V${out} H${x} V${into} H${x2} V${b[1]}`;
      // A number by the lane; the list below has the words.
      at = [x, (out + into) / 2 + lane * 3];
    }
    const title = `${i + 1}. ${step.text || '(no label)'}`;
    const short = !free && by !== 1 && step.from !== step.to ? String(i + 1) : text;
    const tone = flowStale(flow, step) ? ' stale' : step.code.length ? '' : ' loose';
    drawn.push(flowHit([svgEl('path', { d, class: 'reach' }), svgEl('path', { d, class: 'edge' + tone, 'marker-end': arrow })], i, picked, pick, title));
    const w = short.length * 6 + 8;
    words.push(flowHit([dRect(at[0] - w / 2, at[1] - 8, w, 15, 'back', 4), dText(at[0], at[1] + 3, short, 'lbl', 'middle')], i, picked, pick, title));
  });
  board.append(...drawn);
  for (const [id, [x, y, w, ht]] of place) {
    const end = flowEnd(id);
    const node = svgEl('g', { class: 'node', 'data-id': id });
    if (onBox) node.addEventListener('pointerdown', (e) => onBox(id, e, [x, y]));
    if (end) {
      node.append(svgEl('circle', { cx: x + 10, cy: y + 10, r: end === 'start' ? 8 : 9, class: end === 'start' ? 'dot' : 'ring' }));
      if (end === 'end') node.append(svgEl('circle', { cx: x + 10, cy: y + 10, r: 4.5, class: 'dot' }));
    } else {
      const box = label.get(id);
      node.append(dRect(x, y, w, ht, 'box', 12), dText(x + w / 2, y + 21, flowClip(box.label, 28), 'title', 'middle'));
      if (box.group) node.append(dText(x + w / 2, y + 36, `in ${flowClip(box.group, 20)}`, 'stereo', 'middle'));
    }
    board.append(node);
  }
  board.append(...words);
  board.place = place;
  return board;
}

function sequenceDrawing(diagram, flow, picked, pick, { moving = null, onBox = null } = {}) {
  const COLUMN = 210;
  const x = new Map(diagram.boxes.map((b, i) => [b.id, 110 + i * COLUMN]));
  if (moving) for (const [id, at] of Object.entries(moving)) x.set(id, at);
  const sheetWidth = 220 + Math.max(0, diagram.boxes.length - 1) * COLUMN;
  const parts = [];
  const frames = [];
  const open = [];
  let y = 62;
  for (const item of diagram.rows) {
    if (item.kind === 'step') {
      const step = diagram.steps[item.step];
      const a = x.get(step.from);
      const b = x.get(step.to);
      const text = `${item.step + 1} · ${flowClip(step.text, a === b ? 26 : Math.max(24, Math.floor(Math.abs(b - a) / 6.4)))}`;
      const top = y;
      const d = a === b ? `M${a} ${y + 8} h34 v18 h-30` : `M${a} ${y + 20} H${b + (b > a ? -2 : 2)}`;
      const tone = (step.dashed ? ' dash' : '') + (flowStale(flow, step) ? ' stale' : step.code.length ? '' : ' loose');
      parts.push((arrow) => flowHit([svgEl('path', { d, class: 'reach' }), svgEl('path', { d, class: 'edge' + tone, 'marker-end': arrow }), dText(a === b ? a + 40 : (a + b) / 2, a === b ? top + 20 : top + 13, text, 'lbl', a === b ? 'start' : 'middle')], item.step, picked, pick, `${item.step + 1}. ${step.text}`));
      y += 38;
    } else if (item.kind === 'note') {
      const at = item.over.map((id) => x.get(id));
      const from = Math.min(...at) - 80;
      const wide = Math.max(...at) - Math.min(...at) + 160;
      const shown = flowClip(item.text, Math.floor(wide / 6.4));
      const top = y;
      parts.push(() => dRect(from, top + 4, wide, 22, 'note', 5), () => dText(from + wide / 2, top + 19, shown, 'lbl', 'middle'));
      y += 34;
    } else if (item.word === 'end') {
      const frame = open.pop();
      if (frame) frame.bottom = y + 2;
      y += 12;
    } else if (['else', 'and', 'option'].includes(item.word)) {
      const frame = open[open.length - 1];
      frame?.branches.push([y + 6, `${item.word}${item.text ? ` ${item.text}` : ''}`]);
      y += 28;
    } else {
      const frame = { top: y + 2, bottom: null, inset: 8 + open.length * 8, name: `${item.word}${item.text ? ` · ${item.text}` : ''}`, branches: [] };
      frames.push(frame);
      open.push(frame);
      y += 30;
    }
  }
  const { board, arrow } = dSheet(sheetWidth, y + 20);
  for (const box of diagram.boxes) {
    const at = x.get(box.id);
    const node = svgEl('g', { class: 'node' + (moving?.[box.id] !== undefined ? ' lifted' : ''), 'data-id': box.id });
    if (onBox) node.addEventListener('pointerdown', (e) => onBox(box.id, e, [at, 12]));
    node.append(dRect(at - 80, 12, 160, 32), dText(at, 33, flowClip(box.label, 22), 'title', 'middle'));
    board.append(svgEl('path', { d: `M${at} 44 V${y + 10}`, class: 'edge dash life' }), node);
  }
  for (const f of frames) {
    board.append(dRect(f.inset, f.top, sheetWidth - 2 * f.inset, (f.bottom ?? y) - f.top, 'frame', 8), dText(f.inset + 8, f.top + 15, flowClip(f.name, 60), 'stereo'));
    for (const [at, name] of f.branches) board.append(svgEl('path', { d: `M${f.inset} ${at} H${sheetWidth - f.inset}`, class: 'edge dash' }), dText(f.inset + 8, at + 15, flowClip(name, 60), 'stereo'));
  }
  board.append(...parts.map((part) => part(arrow)));
  return board;
}

// ----------------------------------------------------------------- editing

/** Follows the pointer from a press on a box. A press that does not move is a
 *  click. `moved(dx, dy)` and `done(dx, dy)` get the move in the drawing's units. */
function follow(e, moved, done, clicked) {
  if (e.button !== 0) return;
  e.preventDefault();
  const svg = e.currentTarget.ownerSVGElement;
  const scale = svg.viewBox.baseVal.width / svg.getBoundingClientRect().width || 1;
  const [sx, sy] = [e.clientX, e.clientY];
  let going = false;
  const at = (ev) => [(ev.clientX - sx) * scale, (ev.clientY - sy) * scale];
  const move = (ev) => {
    const [dx, dy] = at(ev);
    if (!going && Math.hypot(dx, dy) < 4) return;
    going = true;
    flowScreen.dragging = true;
    moved(dx, dy);
  };
  const up = (ev) => {
    window.removeEventListener('pointermove', move);
    window.removeEventListener('pointerup', up);
    flowScreen.dragging = false;
    if (going) done(...at(ev));
    else clicked();
  };
  window.addEventListener('pointermove', move);
  window.addEventListener('pointerup', up);
}

function dragState(flow, which, id, e, [x0, y0], draw) {
  let board = null;
  const box = flow.diagrams[which].boxes.find((b) => b.id === id);
  follow(e, (dx, dy) => { board = draw({ [id]: [Math.max(4, x0 + dx), Math.max(4, y0 + dy)] }); },
    () => {
      if (!board) return;
      saveLayout(flow, which, Object.fromEntries([...board.place].map(([key, [x, y]]) => [key, [Math.round(x), Math.round(y)]])));
    },
    () => { if (!flowEnd(id)) boxDialog(flow, which, box); });
}

function dragParticipant(flow, which, id, e, [x0], draw) {
  const diagram = flow.diagrams[which];
  const box = diagram.boxes.find((b) => b.id === id);
  follow(e, (dx) => draw({ [id]: x0 + dx }),
    (dx) => {
      const at = new Map(diagram.boxes.map((b, i) => [b.id, 110 + i * 210]));
      at.set(id, x0 + dx);
      const order = diagram.boxes.map((b) => b.id).sort((a, b) => at.get(a) - at.get(b));
      if (order.join(' ') === diagram.boxes.map((b) => b.id).join(' ')) { draw(); return; }
      const lines = flow.text.split('\n');
      declareParticipants(lines, diagram, order, new Map());
      saveLines(flow, lines, 'Moved. The order is in the page, so GitHub shows it too.');
    },
    () => boxDialog(flow, which, box));
}

async function saveLayout(flow, which, positions) {
  const saved = (await call('flows_layout', { dir: viz.dir, name: flow.name, diagram: which, positions })) !== undefined;
  if (saved && positions) flow.layout[which] = positions;
  else if (saved) delete flow.layout[which];
  await loadFlows(true);
  drawFlow();
}

/** Writes `lines` as the page, over the version that was read. */
async function saveLines(flow, lines, said) {
  if ((await call('flows_save', { dir: viz.dir, name: flow.name, body: lines.join('\n'), version: flow.version })) === undefined) {
    loadFlows(true);
    return false;
  }
  if (said) toast(said);
  closeLayer();
  await loadFlows(true);
  drawFlow();
  return true;
}

const indentOf = (line) => line.match(/^\s*/)[0];
/** Text that stays one line of Mermaid, with no comment or statement break in it. */
const oneLine = (text) => text.replace(/[\r\n;"]+/g, ' ').replace(/%%/g, '%').replace(/\s+/g, ' ').trim();
/** The indent of the lines inside a diagram. */
function innerIndent(lines, d) {
  const first = d.steps[0]?.line ?? d.boxes.find((b) => b.line !== null)?.line;
  return first !== undefined ? indentOf(lines[first]) : `${indentOf(lines[d.header])}    `;
}
const asEnd = (id) => (flowEnd(id) ? '[*]' : id);

function newId(label, taken) {
  let base = label.toLowerCase().replace(/[^a-z0-9]+/g, '_').replace(/^_+|_+$/g, '').slice(0, 40) || 'state';
  if (/^\d/.test(base)) base = `s_${base}`;
  let id = base;
  for (let n = 2; taken.has(id); n++) id = `${base}_${n}`;
  return id;
}

/** Every participant declared at the top, in `order`, with new labels from `labels`. */
function declareParticipants(lines, d, order, labels) {
  const kind = new Map(d.boxes.map((b) => [b.id, b.line !== null && /^\s*actor\b/.test(lines[b.line]) ? 'actor' : 'participant']));
  const inner = innerIndent(lines, d);
  for (const at of d.boxes.map((b) => b.line).filter((l) => l !== null).sort((a, b) => b - a)) lines.splice(at, 1);
  const declared = order.map((id) => {
    const box = d.boxes.find((b) => b.id === id);
    const label = labels.get(id) ?? box?.label ?? id;
    return `${inner}${kind.get(id) || 'participant'} ${id}${label !== id ? ` as ${label}` : ''}`;
  });
  lines.splice(d.header + 1, 0, ...declared);
}

/** The lines of step `i`, written again from `next`. */
function stepLines(d, step, next, inner) {
  const text = oneLine(next.text);
  let line;
  if (d.kind === 'state') line = `${inner}${asEnd(next.from)} --> ${asEnd(next.to)}${text ? ` : ${text}` : ''}`;
  else {
    let arrow = step?.arrow || '->>';
    if (step && next.dashed !== step.dashed) arrow = next.dashed ? '-->>' : '->>';
    if (!step) arrow = next.dashed ? '-->>' : '->>';
    line = `${inner}${next.from}${arrow}${next.to}: ${text || '…'}`;
  }
  const code = next.code.map((c) => c.trim()).filter((c) => c && !/[\s,%]/.test(c));
  return code.length ? [`${inner}%% code: ${code.join(', ')}`, line] : [line];
}

function deleteStep(flow, which, i) {
  const d = flow.diagrams[which];
  const step = d.steps[i];
  const lines = flow.text.split('\n');
  for (const at of [step.line, ...step.code_lines].sort((a, b) => b - a)) lines.splice(at, 1);
  flowScreen.step = null;
  saveLines(flow, lines, 'Deleted from the page.');
}

/** The dialog for a step or message, new (`i` null) or to change. */
function stepDialog(flow, which, i, from = null) {
  const d = flow.diagrams[which];
  const step = i === null ? null : d.steps[i];
  const state = d.kind === 'state';
  // States inside another are left to the page: their lines belong in its block.
  const plain = d.boxes.filter((b) => !b.group && !flowEnd(b.id));
  const choices = (ends) => [...(state ? ends : []), ...plain.map((b) => [b.id, b.label])];
  const select = (options, value, label) => {
    // An end the dialog does not offer, kept as it is: a state inside another, say.
    if (value !== null && !options.some(([v]) => v === value)) options = [[value, flowEnd(value) ? `${flowEnd(value)} of ${value.split(':')[1]}` : d.boxes.find((b) => b.id === value)?.label || value], ...options];
    const s = h('select', { 'aria-label': label }, ...options.map(([v, name]) => h('option', { value: v }, name)));
    if (value !== null && options.some(([v]) => v === value)) s.value = value;
    return s;
  };
  const fromBox = select(choices([['start:', 'start']]), step?.from ?? from, 'From');
  const toBox = select(choices([['end:', 'end']]), step?.to ?? null, 'To');
  const text = h('input', { spellcheck: true, 'aria-label': 'Label', placeholder: state ? 'what makes it move' : 'what is asked or said' });
  text.value = step?.text || '';
  const code = h('input', { spellcheck: false, list: 'fl-code', 'aria-label': 'Code', placeholder: 'path/to/file.rs#function, another/file.py' });
  code.value = (step?.code || []).join(', ');
  const known = h('datalist', { id: 'fl-code' }, ...flow.links.map((l) => h('option', { value: l.name })));
  const dashed = h('input', { type: 'checkbox', 'aria-label': 'Dashed' });
  dashed.checked = !!step?.dashed;
  const problem = h('p', { class: 'vz-problem' });
  const save = () => {
    if (!fromBox.value || !toBox.value) { problem.textContent = 'Choose where it goes from and to.'; return; }
    if (!state && !oneLine(text.value)) { problem.textContent = 'A message needs words.'; return; }
    const next = { from: fromBox.value, to: toBox.value, text: text.value, code: code.value.split(','), dashed: dashed.checked };
    const lines = flow.text.split('\n');
    const inner = step ? indentOf(lines[step.line]) : innerIndent(lines, d);
    const written = stepLines(d, step, next, inner);
    if (step) {
      // The step's line and its code lines make way for the new ones.
      const gone = [step.line, ...step.code_lines].sort((a, b) => b - a);
      for (const at of gone) lines.splice(at, 1);
      lines.splice(Math.min(...gone), 0, ...written);
    } else {
      lines.splice(d.close, 0, ...written);
    }
    saveLines(flow, lines, step ? 'Changed in the page.' : 'Added to the page.');
  };
  openLayer(h('section', { class: 'navy vz-dialog', role: 'dialog', 'aria-label': step ? 'Edit step' : 'New step' },
    h('div', { class: 'sh' }, h('h3', {}, step ? (state ? 'Edit step' : 'Edit message') : (state ? 'New step' : 'New message'))),
    h('div', { class: 'form' },
      h('div', { class: 'vz-add' }, h('label', {}, 'From', fromBox), h('label', {}, 'To', toBox)),
      h('label', {}, 'Label'), h('div', { class: 'field' }, text),
      h('label', {}, 'Code it is about'), h('div', { class: 'field' }, code), known,
      state ? null : h('label', { class: 'vz-check' }, dashed, ' Dashed, as a reply is drawn'),
      h('p', {}, 'Saving writes the page. In Rust, Python, Java, Go, C, C++ and Zig a link can name one item, as file#function or file#Type::method.'), problem),
    h('div', { class: 'sf' }, h('span', { class: 'note' }),
      step ? h('button', { class: 'ghost', onclick: () => deleteStep(flow, which, i) }, 'Delete') : null,
      h('button', { class: 'ghost', onclick: () => closeLayer() }, 'Cancel'), h('button', { class: 'go', onclick: save }, 'Save'))));
  text.focus();
}

/** The dialog for a state or participant, new (`box` null) or to change. */
function boxDialog(flow, which, box) {
  const d = flow.diagrams[which];
  const state = d.kind === 'state';
  const name = h('input', { spellcheck: true, 'aria-label': 'Name', placeholder: state ? 'such as copying' : 'such as Desktop app' });
  name.value = box?.label || '';
  const problem = h('p', { class: 'vz-problem' });
  const save = () => {
    const label = oneLine(name.value);
    if (!label) { problem.textContent = 'Give it a name.'; return; }
    const lines = flow.text.split('\n');
    const inner = innerIndent(lines, d);
    if (!state) {
      const ids = d.boxes.map((b) => b.id);
      const id = box?.id || newId(label, new Set(ids));
      declareParticipants(lines, d, box ? ids : [...ids, id], new Map([[id, label]]));
    } else {
      const id = box?.id || newId(label, new Set(d.boxes.map((b) => b.id)));
      const declaration = `${box?.line != null ? indentOf(lines[box.line]) : inner}state "${label}" as ${id}`;
      if (box?.line != null) lines[box.line] = declaration;
      else lines.splice(d.header + 1, 0, declaration);
    }
    saveLines(flow, lines, box ? 'Renamed in the page.' : 'Added to the page.');
  };
  const remove = async () => {
    const touching = d.steps.filter((s) => s.from === box.id || s.to === box.id);
    const answer = await ask(`Delete ${box.label}?`, `${touching.length ? `${plural1(touching.length, state ? 'step' : 'message')} to or from it go too. ` : ''}The page is changed; git can bring it back.`,
      [{ label: 'Cancel', value: null }, { label: 'Delete', value: 'yes', primary: true, danger: true }]);
    if (answer !== 'yes') return;
    const lines = flow.text.split('\n');
    const gone = [box.line, ...touching.flatMap((s) => [s.line, ...s.code_lines])].filter((l) => l !== null);
    for (const at of [...new Set(gone)].sort((a, b) => b - a)) lines.splice(at, 1);
    flowScreen.step = null;
    saveLines(flow, lines, 'Deleted from the page.');
  };
  openLayer(h('section', { class: 'navy vz-dialog', role: 'dialog', 'aria-label': box ? 'Edit' : 'New' },
    h('div', { class: 'sh' }, h('h3', {}, box ? box.label : state ? 'New state' : 'New participant')),
    h('div', { class: 'form' }, h('label', {}, 'Name'), h('div', { class: 'field' }, name),
      box ? h('p', {}, `Its id in the page is ${box.id}; renaming changes only what is shown.`) : null, problem),
    h('div', { class: 'sf' }, h('span', { class: 'note' }),
      box && state ? h('button', { class: 'ghost', onclick: () => { closeLayer(); stepDialog(flow, which, null, box.id); } }, 'Add a step from it') : null,
      box && !box.group ? h('button', { class: 'ghost', onclick: () => { closeLayer(); remove(); } }, 'Delete') : null,
      h('button', { class: 'ghost', onclick: () => closeLayer() }, 'Cancel'), h('button', { class: 'go', onclick: save }, box ? 'Rename' : 'Add'))));
  name.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); save(); } });
  name.focus();
}

// ----------------------------------------------------------------- models

const modelFails = (flow) => flow.checks.some((c) => c.latest?.verdict === 'violated');
const modelKey = (m) => `${m.path} ${m.main} ${m.invariant}`;
const MODEL_LINE = '<!-- cockpit:model docs/models/name.qnt main=module invariant=name -->';

/** How a model stands, in a chip. */
function modelChip(check) {
  const say = (text, tone) => h('i', { class: 'ev ' + tone }, text);
  const run = check.latest;
  if (!check.hash) return say('model file missing', 'bad');
  if (!run) return say('not checked', 'dim');
  const tone = { holds: ['holds', 'good'], violated: [`breaks ${run.model.invariant}`, 'bad'], error: ['could not check', 'bad'], timeout: ['timed out', 'warn'], cancelled: ['cancelled', 'dim'] }[run.verdict];
  if (!check.current) return say(run.verdict === 'holds' ? 'held, model changed since' : 'model changed since', 'warn');
  return say(...tone);
}

function flowModelView(flow) {
  const out = h('div', { class: 'vz-diagrams' });
  if (flow.modelProblems.length) out.append(h('p', { class: 'vz-callout red' }, `These lines name a model but could not be read:\n${flow.modelProblems.join('\n')}`));
  if (!flow.checks.length) {
    out.append(h('div', { class: 'vz-pad' },
      h('p', {}, 'No model is linked to this process. A model describes its steps in Quint. Checking it tries every order of the steps, and every step failing, for a state that breaks a rule: two hand-offs at once, say. It runs on this computer and uses no AI.'),
      h('p', { class: 'muted' }, 'To link one, add a line like this to the page:'),
      h('pre', { class: 'vz-excerpt' }, MODEL_LINE),
      h('p', { class: 'muted' }, 'See docs/models/README.md in this repository for one that is checked.')));
    return out;
  }
  for (const check of flow.checks) out.append(modelCard(flow, check));
  return out;
}

function modelCard(flow, check) {
  const m = check.model;
  const run = check.latest;
  const busy = flowScreen.checking;
  const mine = busy && busy.id === modelKey(m) && samePlace(busy.root, flowScreen.data.root);
  const when = run ? new Date(run.started * 1000).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }) : '';
  const states = run?.states != null ? `${run.states.toLocaleString()} states` : null;
  const said = {
    holds: `No reachable state breaks ${m.invariant}${states ? `: ${states} checked` : ''}. That is about the model; code it leaves out, or that does something else, is not covered.`,
    violated: `A run of ${plural1(run?.trace.length || 0, 'step')} reaches a state where ${m.invariant} is false. Below, each step shows what it changed; the last one shows the state that breaks it.`,
    error: 'Quint could not check the model. Its output is below.',
    timeout: 'The check ran out of time. The model may have too many states; make it smaller.',
    cancelled: 'The check was cancelled.',
  };
  const button = mine
    ? h('button', { class: 'go', onclick: () => invoke('models_cancel') }, 'Cancel')
    : h('button', { class: 'go', disabled: !!busy || !check.hash, title: busy ? 'Another check is running' : '', onclick: () => checkModel(flow, m) }, 'Check model');
  return h('section', { class: 'vz-model' },
    h('div', { class: 'vz-line' }, h('b', { class: 'grow' }, m.path), modelChip(check)),
    h('p', { class: 'muted' }, `module ${m.main} · invariant ${m.invariant}`),
    mine ? h('p', { class: 'vz-callout' }, busy.id === 'install' ? 'Installing Quint…' : 'Checking every reachable state… This can take a few minutes; it stops after 10.') : null,
    !check.hash ? h('p', { class: 'vz-callout red' }, `${m.path} is not in this checkout, or cannot be read.`) : null,
    run && !mine ? h('div', {},
      h('p', {}, said[run.verdict]),
      h('p', { class: 'muted' }, `${when} · ${run.seconds.toFixed(1)} s${check.current ? '' : ' · the model has changed since: check again'}`)) : null,
    run?.verdict === 'violated' && !mine ? modelTrace(run.trace) : null,
    run && !mine && run.output ? h('details', { class: 'vz-output-box', open: run.verdict === 'error' || undefined }, h('summary', {}, 'What Quint printed'), h('pre', { class: 'vz-output' }, run.output)) : null,
    h('div', { class: 'vz-chips' }, button));
}

/** The steps to the bad state: where it starts, then what each step changed,
 *  then everything at the end, where the invariant is false. */
function modelTrace(trace) {
  if (!trace.length) return h('p', { class: 'muted' }, 'The steps could not be read from the output.');
  const names = trace[0].values.map(([name]) => name);
  const value = (step, name) => step.values.find(([n]) => n === name)?.[1] ?? '';
  const fixed = names.filter((n) => trace.every((step) => value(step, n) === value(trace[0], n)));
  const pairs = (step, list, changed) => h('div', { class: 'vz-vals' }, ...list.map((n) => h('div', { class: changed ? 'chg' : '' }, h('b', {}, n), ` = ${value(step, n)}`)));
  const last = trace.length - 1;
  return h('div', { class: 'vz-steps vz-run' },
    fixed.length ? h('p', { class: 'muted' }, `Never changes: ${fixed.map((n) => `${n} = ${value(trace[0], n)}`).join(' · ')}`) : null,
    ...trace.map((step, i) => {
      const moving = names.filter((n) => !fixed.includes(n));
      const changed = i ? moving.filter((n) => value(step, n) !== value(trace[i - 1], n)) : moving;
      return h('div', { class: 'vz-step' + (i === last ? ' bad' : '') },
        h('div', { class: 'vz-line' }, h('em', {}, String(i + 1)), h('b', {}, step.action), i === last ? h('i', { class: 'ev bad' }, 'breaks the invariant') : null, i && !changed.length ? h('small', {}, 'nothing changed') : null),
        pairs(step, changed, i > 0),
        i === last && changed.length < moving.length ? h('details', {}, h('summary', {}, 'Everything else at this point'), pairs(step, moving.filter((n) => !changed.includes(n)), false)) : null);
    }));
}

async function checkModel(flow, model) {
  const tools = await call('models_tools');
  if (!tools) return;
  if (!tools.node || !tools.java) {
    const missing = [!tools.node ? 'Node.js' : null, !tools.java ? 'Java 17 or newer' : null].filter(Boolean).join(' and ');
    await ask('Checking needs more', `Checking a model needs ${missing} on this computer, which could not be found. Install ${missing}, then try again.`, [{ label: 'Close', value: null, primary: true }]);
    return;
  }
  const dir = viz.dir;
  if (!tools.quint) {
    const answer = await ask('Install Quint?',
      `Checking uses Quint ${tools.version}, downloaded from npm into Tayson's own data folder (about 40 MB), not into this repository. Its install scripts are not run.\n\nThe first check then downloads Quint's model checker (about 190 MB) from GitHub into .quint in your home folder.\n\nNothing here uses AI.`,
      [{ label: 'Cancel', value: null }, { label: 'Install and check', value: 'yes', primary: true }]);
    if (answer !== 'yes') return;
    flowScreen.checking = { id: 'install', root: '' };
    drawFlow();
    const installed = await invoke('models_install').then(() => true, (error) => { toast(error, { bad: true }); return false; });
    flowScreen.checking = null;
    if (!installed) { drawFlow(); return; }
  }
  const finished = invoke('models_check', { dir, model });
  flowScreen.checking = { id: modelKey(model), root: flowScreen.data.root };
  flowScreen.view = 'model';
  drawFlow();
  try {
    const run = await finished;
    const said = { holds: `${model.invariant} holds in every reachable state`, violated: `found a run that breaks ${model.invariant}`, error: 'Quint could not check the model', timeout: 'the check ran out of time', cancelled: 'check cancelled' }[run.verdict];
    toast(`${model.path}: ${said}`, { bad: run.verdict !== 'holds' });
  } catch (error) {
    toast(error, { bad: true });
  }
  flowScreen.checking = null;
  if (state.screen === 'flows') loadFlows(true);
}

// ----------------------------------------------------------------- changing

async function reviewFlow(flow) {
  const unlinked = flow.unlinkedSteps ? `\n\n${plural1(flow.unlinkedSteps, 'step')} name no code, so nothing will flag them later.` : '';
  const answer = await ask('Mark this process reviewed?',
    `This records that you checked the diagrams against the code and they are right. Tayson cannot check that for you. It writes a line to ${flow.path} and will ask you to look again when the diagrams or the linked code change.${unlinked}`,
    [{ label: 'Cancel', value: null }, { label: 'I checked it', value: 'yes', primary: true }]);
  if (answer !== 'yes') return;
  const seen = Object.fromEntries(flow.links.map((l) => [l.name, l.now]));
  if ((await call('flows_review', { dir: viz.dir, name: flow.name, diagramHash: flow.diagramHash, seen })) !== undefined) toast('Marked reviewed. The record is in the page, so it shows in git.');
  loadFlows(true);
}

function drawFlowEditor(root, flow) {
  // The screen redraws now and then; the same editor must stay in place.
  if (root.querySelector('.vz-editor')?.dataset.name === flow.name) return;
  root.dataset.shows = '';
  const editing = flowScreen.editing;
  const area = h('textarea', { class: 'vz-editor', spellcheck: false, 'aria-label': 'Page text', 'data-name': flow.name });
  area.value = editing.text;
  area.addEventListener('input', () => { editing.text = area.value; });
  const done = () => { flowScreen.editing = null; root.replaceChildren(); };
  root.replaceChildren(
    h('div', { class: 'wt' }, h('b', {}, `${flow.name}.md`), h('small', {}, 'editing')),
    h('div', { class: 'vz-note' }, 'Markdown with ```mermaid blocks of type stateDiagram-v2 or sequenceDiagram. A “%% code: path#item” line links the step below it.'),
    area,
    h('div', { class: 'acts' },
      h('button', { class: 'go', onclick: async () => {
        if ((await call('flows_save', { dir: viz.dir, name: flow.name, body: editing.text, version: editing.version })) === undefined) return;
        done();
        await loadFlows(true);
        drawFlow();
      } }, 'Save page'),
      h('button', { class: 'ghost', onclick: async () => {
        if (editing.text !== flow.text && (await ask('Discard your changes?', 'The page on disk stays as it is.', [{ label: 'Keep editing', value: null }, { label: 'Discard', value: 'yes', primary: true, danger: true }])) !== 'yes') return;
        done();
        drawFlow();
      } }, 'Cancel')));
  area.focus();
}

async function draftFlow(flow) {
  const answer = await ask('Draft with an agent',
    `Copy this request and paste it to an agent in a pane working in ${flowScreen.data.root}. Nothing is sent from here; sending it uses that account’s tokens. What comes back is a draft until you check it.\n\n${flow.prompt}`,
    [{ label: 'Close', value: null }, { label: 'Copy request', value: 'yes', primary: true }]);
  if (answer !== 'yes') return;
  navigator.clipboard.writeText(flow.prompt).then(() => toast('Copied. Paste it to an agent.'), () => toast('Could not copy', { bad: true }));
}

function newFlow() {
  const name = h('input', { spellcheck: false, placeholder: 'such as hand-off', 'aria-label': 'Name' });
  const kind = h('select', { 'aria-label': 'Kind' }, h('option', { value: 'state' }, 'States: what it can be in, and what moves it'), h('option', { value: 'sequence' }, 'Sequence: who asks whom, in what order'));
  const problem = h('p', { class: 'vz-problem' });
  const make = async () => {
    const wanted = name.value.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');
    try {
      await invoke('flows_create', { dir: viz.dir, name: wanted, sequence: kind.value === 'sequence' });
    } catch (error) {
      problem.textContent = String(error);
      return;
    }
    flowScreen.selected = wanted;
    flowScreen.step = null;
    closeLayer(true);
  };
  name.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); make(); } });
  openLayer(h('section', { class: 'navy vz-dialog', role: 'dialog', 'aria-label': 'New process' },
    h('div', { class: 'sh' }, h('h3', {}, 'New process')),
    h('div', { class: 'form' }, h('label', {}, 'Name'), h('div', { class: 'field' }, name), h('label', {}, 'Kind'), kind,
      h('p', {}, 'This writes a page with an example to replace, in docs/architecture/flows. Write it yourself, or have an agent draft it. It shows as broken until the example links point at real code.'), problem),
    h('div', { class: 'sf' }, h('span', { class: 'note' }), h('button', { class: 'ghost', onclick: () => closeLayer() }, 'Cancel'), h('button', { class: 'go', onclick: make }, 'Start page'))), () => loadFlows(true));
  name.focus();
}

function buildFlowScreen() {
  const root = $('flows');
  if (root.firstChild) return;
  root.append(
    h('article', { class: 'w light' },
      h('div', { class: 'wt' }, icon('i-flow'), h('b', {}, 'Processes'), h('small', { id: 'fl-sub' }), h('span', { style: { 'margin-left': 'auto' } }), vizPicker('fl-folder', () => { flowScreen.editing = null; $('fl-detail').replaceChildren(); loadFlows(); })),
      h('div', { class: 'list', id: 'fl-list' }),
      h('p', { class: 'vz-foot' }, '“Reviewed” means a person said so. It is not a proof, and behaviour in code that no step links to can change unnoticed.'),
      h('div', { class: 'acts' }, h('button', { class: 'go', id: 'fl-new', onclick: newFlow }, 'New process'), h('button', { class: 'ghost', title: 'F5', onclick: () => loadFlows() }, 'Check again'))),
    h('article', { class: 'w dark', id: 'fl-detail' }));
  setInterval(() => { if (state.screen === 'flows' && !state.layer && !document.hidden && flowScreen.data && !flowScreen.editing && !String(window.getSelection())) loadFlows(true); }, VZ_LIVE_MS);
}

async function showFlows() {
  state.screen = 'flows';
  buildFlowScreen();
  vizStart();
  render();
  await loadFlows();
}
