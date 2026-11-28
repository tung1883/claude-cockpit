'use strict';
// The Processes screen: the state and sequence diagrams in
// docs/architecture/flows, the code each step names, and whether a person has
// checked one against the other. A diagram here is written by a person or an
// agent: nothing says it is right until someone reads the code and says so.
// Page text and code are shown as text.

const flowScreen = { data: null, selected: null, view: 'diagram', step: null, editing: null, request: 0 };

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
  const same = quiet && JSON.stringify(data) === JSON.stringify(flowScreen.data);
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
    const drawing = diagram.kind === 'state' ? stateDrawing(diagram, flow, picked, pick) : sequenceDrawing(diagram, flow, picked, pick);
    const names = new Map(diagram.boxes.map((b) => [b.id, flowEnd(b.id) || b.label]));
    out.append(h('section', {},
      h('h5', {}, diagram.kind === 'state' ? 'States' : 'Sequence'),
      h('div', { class: 'vz-scroll' }, drawing),
      diagram.unread.length ? h('p', { class: 'vz-callout' }, `Not drawn here (GitHub may draw them):\n${diagram.unread.slice(0, 8).join('\n')}`) : null,
      h('div', { class: 'vz-steps' }, ...diagram.steps.map((step, i) => {
        const links = step.code.map((name) => flow.links.find((l) => l.name === name)).filter(Boolean);
        return h('div', { class: 'vz-step' + (picked === i ? ' sel' : '') },
          h('button', { onclick: () => pick(i) }, h('em', {}, String(i + 1)), h('span', {}, h('b', {}, step.text || '(no label)'), h('small', {}, `${names.get(step.from)} → ${names.get(step.to)}`)),
            links.length ? flowChip(flowWorst(links)) : h('i', { class: 'ev dim' }, 'no code')),
          picked === i ? (links.length ? flowCodeView(links) : h('p', { class: 'muted' }, 'This step names no code, so nothing will flag it when behaviour changes. Add a “%% code:” line above it.')) : null);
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
function stateDrawing(diagram, flow, picked, pick) {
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
  const { board, arrow } = dSheet(sheetWidth, bottom + bands[rows.length].tall);
  for (const [a, b] of holds) {
    const [x1, y1] = boxEdge(place.get(a), place.get(b)[0] + 10, place.get(b)[1] + 10);
    const [x2, y2] = [place.get(b)[0] + 10, place.get(b)[1]];
    board.append(svgEl('path', { d: `M${x1} ${y1} L${x2} ${y2}`, class: 'edge dash' }), dLabel(x1 + (x2 - x1) * 0.75, y1 + (y2 - y1) * 0.75, 'inside'));
  }
  const parallel = new Map();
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
    if (step.from === step.to) {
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
    const short = by !== 1 && step.from !== step.to ? String(i + 1) : text;
    const tone = flowStale(flow, step) ? ' stale' : step.code.length ? '' : ' loose';
    drawn.push(flowHit([svgEl('path', { d, class: 'reach' }), svgEl('path', { d, class: 'edge' + tone, 'marker-end': arrow })], i, picked, pick, title));
    const w = short.length * 6 + 8;
    words.push(flowHit([dRect(at[0] - w / 2, at[1] - 8, w, 15, 'back', 4), dText(at[0], at[1] + 3, short, 'lbl', 'middle')], i, picked, pick, title));
  });
  board.append(...drawn);
  for (const [id, [x, y, w, ht]] of place) {
    const end = flowEnd(id);
    if (end) {
      board.append(svgEl('circle', { cx: x + 10, cy: y + 10, r: end === 'start' ? 8 : 9, class: end === 'start' ? 'dot' : 'ring' }));
      if (end === 'end') board.append(svgEl('circle', { cx: x + 10, cy: y + 10, r: 4.5, class: 'dot' }));
      continue;
    }
    const box = label.get(id);
    board.append(dRect(x, y, w, ht, 'box', 12), dText(x + w / 2, y + 21, flowClip(box.label, 28), 'title', 'middle'));
    if (box.group) board.append(dText(x + w / 2, y + 36, `in ${flowClip(box.group, 20)}`, 'stereo', 'middle'));
  }
  board.append(...words);
  return board;
}

function sequenceDrawing(diagram, flow, picked, pick) {
  const COLUMN = 210;
  const x = new Map(diagram.boxes.map((b, i) => [b.id, 110 + i * COLUMN]));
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
    board.append(svgEl('path', { d: `M${at} 44 V${y + 10}`, class: 'edge dash life' }), dRect(at - 80, 12, 160, 32), dText(at, 33, flowClip(box.label, 22), 'title', 'middle'));
  }
  for (const f of frames) {
    board.append(dRect(f.inset, f.top, sheetWidth - 2 * f.inset, (f.bottom ?? y) - f.top, 'frame', 8), dText(f.inset + 8, f.top + 15, flowClip(f.name, 60), 'stereo'));
    for (const [at, name] of f.branches) board.append(svgEl('path', { d: `M${f.inset} ${at} H${sheetWidth - f.inset}`, class: 'edge dash' }), dText(f.inset + 8, at + 15, flowClip(name, 60), 'stereo'));
  }
  board.append(...parts.map((part) => part(arrow)));
  return board;
}

// ----------------------------------------------------------------- changing

async function reviewFlow(flow) {
  const unlinked = flow.unlinkedSteps ? `\n\n${plural1(flow.unlinkedSteps, 'step')} name no code, so nothing will flag them later.` : '';
  const answer = await ask('Mark this process reviewed?',
    `This records that you checked the diagrams against the code and they are right. Cockpit cannot check that for you. It writes a line to ${flow.path} and will ask you to look again when the diagrams or the linked code change.${unlinked}`,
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
