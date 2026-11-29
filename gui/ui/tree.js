'use strict';
// The Prompt tree screen: a graph of what was asked in a session and the
// branches made from it, with what the transcripts record was changed and run
// for each prompt. "Branch from here" makes a new session from an earlier
// prompt; nothing here changes an existing one. Everything shown comes from a
// transcript: shown as text.

const EVIDENCE = {
  noEdits: { short: '', long: 'No file was changed by an edit tool.' },
  nothingRan: { short: 'nothing ran', long: 'Files were edited, and no command ran after the last edit.', tone: 'warn' },
  testFailed: { short: 'test failed', long: 'The last test command run after the last edit reported an error.', tone: 'bad' },
  somethingRan: { short: 'no test seen', long: 'Commands ran after the last edit, but none looks like a test.', tone: 'warn' },
  testUnclear: { short: 'test unclear', long: 'A test command ran after the last edit, but it was piped or chained, so the record does not say whether the tests passed.', tone: 'dim' },
  testPassed: { short: 'test passed', long: 'A test command, run on its own after the last edit, succeeded. This says nothing about what the tests cover.', tone: 'good' },
};

const TREE_CARD_W = 216;
const TREE_CARD_H = 62;
const TREE_COL_W = TREE_CARD_W + 26;
const TREE_ROW_H = TREE_CARD_H + 30;
const TREE_PAD = 16;
const TREE_FILTERS = [['all', 'All'], ['path', 'Newest line'], ['changed', 'Changed code']];
const TREE_LIVE_MS = 2500;

const promptTree = { session: null, data: null, selected: null, filter: 'all', stamp: '', places: new Map(), request: 0, checking: false };

const treeKey = (s) => `${s.account}|${s.id}`;
const when = (time) => { const d = new Date(time); return Number.isNaN(d.getTime()) ? '' : d.toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }); };
const chip = (evidence) => (EVIDENCE[evidence]?.short ? h('i', { class: 'ev ' + EVIDENCE[evidence].tone }, EVIDENCE[evidence].short) : null);
const selectedIndex = () => (promptTree.data ? promptTree.data.nodes.findIndex((n) => n.id === promptTree.selected) : -1);
const openedMember = () => promptTree.data?.sessions.find((m) => m.opened);

/** A prompt and the ones it continued from. */
function lineTo(nodes, index) {
  const out = [];
  for (let i = index; i !== null && i !== undefined; i = nodes[i].parent) out.push(i);
  return out;
}

/** The sessions whose conversation goes through prompt `index`, the one the
 *  tree was opened for first. */
function sessionsThrough(index) {
  return promptTree.data.sessions
    .filter((m) => m.head !== null && lineTo(promptTree.data.nodes, m.head).includes(index))
    .sort((a, b) => Number(b.opened) - Number(a.opened));
}

// ------------------------------------------------------------------ layout

/** Which prompts to draw, each with the nearest drawn prompt above it. */
function visibleParents(nodes, filter, keep) {
  const shows = (i) => filter === 'all' || i === keep || (filter === 'path' ? nodes[i].current : nodes[i].files.length > 0);
  const parents = new Map();
  // A parent always comes before what continued from it.
  const nearest = [];
  nodes.forEach((node, i) => {
    const above = node.parent === null ? null : nearest[node.parent];
    nearest[i] = shows(i) ? i : above;
    if (shows(i)) parents.set(i, above);
  });
  return parents;
}

/** Places every drawn prompt in a column and a row. A prompt sits one row below
 *  the one it continued from. The newest line takes the first column; each
 *  other way gets the nearest column to the right with room for all of it. */
function layoutTree(nodes, parents) {
  const children = new Map([...parents.keys()].map((i) => [i, []]));
  const roots = [];
  for (const [i, parent] of parents) (parent === null ? roots : children.get(parent)).push(i);
  // The newest message under each prompt, by position in the files.
  const latest = nodes.map((_, i) => i);
  for (const i of [...parents.keys()].reverse()) {
    const parent = parents.get(i);
    if (parent !== null) latest[parent] = Math.max(latest[parent], latest[i]);
  }
  const main = (list) => list.find((c) => nodes[c].current) ?? list.reduce((a, b) => (latest[b] > latest[a] ? b : a));
  const places = new Map();
  const taken = [];
  // With a row to spare, so two ways in one column do not look joined.
  const free = (column, from, to) => (taken[column] || []).every(([a, b]) => to < a - 1 || from > b + 1);
  const waiting = [];
  const placeChain = (start, row, minColumn) => {
    const chain = [start];
    while (children.get(chain.at(-1)).length) chain.push(main(children.get(chain.at(-1))));
    let column = minColumn;
    while (!free(column, row, row + chain.length - 1)) column++;
    (taken[column] ||= []).push([row, row + chain.length - 1]);
    chain.forEach((i, step) => places.set(i, { column, row: row + step }));
    // The ways that left this chain, the lowest first so their lines cross less.
    for (let step = chain.length - 1; step >= 0; step--) {
      for (const child of children.get(chain[step])) {
        if (child !== chain[step + 1]) waiting.push({ start: child, row: row + step + 1, minColumn: column + 1 });
      }
    }
  };
  if (roots.length) {
    const first = main(roots);
    const order = [first, ...roots.filter((r) => r !== first)];
    order.forEach((root, n) => {
      placeChain(root, 0, n ? 1 : 0);
      while (waiting.length) {
        const next = waiting.shift();
        placeChain(next.start, next.row, next.minColumn);
      }
    });
  }
  return places;
}

// ----------------------------------------------------------------- drawing

function svgEl(tag, attrs) {
  const el = document.createElementNS('http://www.w3.org/2000/svg', tag);
  for (const [key, value] of Object.entries(attrs)) el.setAttribute(key, value);
  return el;
}

function scrollToNode(index) {
  const canvas = $('tree-canvas');
  const place = promptTree.places.get(index);
  if (!place) return;
  canvas.scrollTo({
    left: Math.max(0, TREE_PAD + place.column * TREE_COL_W + TREE_CARD_W / 2 - canvas.clientWidth / 2),
    top: Math.max(0, TREE_PAD + place.row * TREE_ROW_H + TREE_CARD_H / 2 - canvas.clientHeight / 2),
  });
}

function drawTreeGraph() {
  const canvas = $('tree-canvas');
  const data = promptTree.data;
  if (!data) return;
  if (!data.nodes.length) { canvas.replaceChildren(h('div', { class: 'ph' }, 'No prompts are saved in this session.')); return; }
  const { nodes } = data;
  const chosen = selectedIndex();
  const parents = visibleParents(nodes, promptTree.filter, chosen);
  const places = layoutTree(nodes, parents);
  promptTree.places = places;
  // On the way to where some session stands; the rest was left behind.
  const reached = new Set(data.sessions.flatMap((m) => (m.head === null ? [] : lineTo(nodes, m.head))));
  const opened = openedMember();
  const x = (p) => TREE_PAD + p.column * TREE_COL_W;
  const y = (p) => TREE_PAD + p.row * TREE_ROW_H;
  let columns = 0;
  let rows = 0;
  for (const p of places.values()) { columns = Math.max(columns, p.column + 1); rows = Math.max(rows, p.row + 1); }
  const width = TREE_PAD * 2 + columns * TREE_COL_W;
  const height = TREE_PAD * 2 + rows * TREE_ROW_H;
  const lines = svgEl('svg', { width, height });
  for (const [i, parent] of parents) {
    if (parent === null) continue;
    const a = places.get(parent);
    const b = places.get(i);
    const x1 = x(a) + TREE_CARD_W / 2;
    const x2 = x(b) + TREE_CARD_W / 2;
    const y1 = y(a) + TREE_CARD_H;
    const y2 = y(b);
    // Bends in the gap right under the parent, so it never crosses a card.
    const bend = y1 + (TREE_ROW_H - TREE_CARD_H);
    const path = x1 === x2 ? `M${x1} ${y1} V${y2}` : `M${x1} ${y1} C${x1} ${bend} ${x2} ${y1} ${x2} ${bend} V${y2}`;
    lines.append(svgEl('path', { d: path, class: nodes[i].current ? 'edge now' : reached.has(i) ? 'edge' : 'edge gone' }));
  }
  const cards = [...places].map(([i, place]) => {
    const node = nodes[i];
    const ends = data.sessions.filter((m) => m.head === i);
    const meta = [node.files.length ? `${node.files.length} file${node.files.length === 1 ? '' : 's'}` : 'no edits', node.tools ? `${node.tools} tool${node.tools === 1 ? '' : 's'}` : ''].filter(Boolean).join(' · ');
    return h('button', {
      class: 'pcard' + (node.current ? ' now' : reached.has(i) ? '' : ' gone') + (i === chosen ? ' sel' : ''),
      style: { left: `${x(place)}px`, top: `${y(place)}px` },
      title: node.label,
      'data-node': i,
      onclick: (e) => {
        promptTree.selected = node.id;
        canvas.querySelector('.pcard.sel')?.classList.remove('sel');
        e.currentTarget.classList.add('sel');
        drawTreeDetail();
      },
    }, h('b', { class: node.kind === 'prompt' ? '' : 'mono' }, node.label),
      h('span', { class: 'meta' }, h('span', {}, meta),
        ends.length ? h('i', { class: 'ev end' }, ends.includes(opened) ? 'you are here' : 'branch ends') : null,
        chip(node.evidence)));
  });
  canvas.replaceChildren(h('div', { class: 'plane', style: { width: `${width}px`, height: `${height}px` } }, lines, ...cards));
}

// ------------------------------------------------------------------ branch

async function branchFrom(index) {
  const s = promptTree.session;
  const node = promptTree.data.nodes[index];
  const first = node.parent === null;
  const cut = await ask('Branch from here',
    `A new session is made from “${node.label.slice(0, 120)}”. This one is not changed.\n\n`
    + 'Continue after: keeps this prompt and what came of it.\n'
    + (first ? 'Nothing comes before the first prompt, so to ask it again, open a new pane.' : 'Ask it again: keeps only what came before, and copies the prompt for you to paste and change.')
    + '\n\nOnly the conversation goes back. Your files stay as they are now.',
    [{ label: 'Cancel', value: null }, first ? null : { label: 'Ask it again', value: 'before' }, { label: 'Continue after', value: 'after', primary: true }].filter(Boolean));
  if (!cut) return;
  const made = await call('branch_session', { account: s.account, id: s.id, node: node.id, cut });
  if (!made) return;
  let copied = false;
  if (cut === 'before') {
    try { await navigator.clipboard.writeText(made.prompt); copied = true; } catch { /* said below */ }
  }
  library.sessions = null;
  const branched = { agent: s.agent, account: s.account, id: made.id, title: `Branch: ${node.label}` };
  // Coming back to the tree shows the new branch among the others.
  promptTree.session = branched;
  promptTree.data = null;
  await resumeSession(branched);
  if (cut === 'before') toast(copied ? 'The prompt is copied: paste it with Ctrl+V, change it and send it' : 'Branch made. The prompt could not be copied; copy it from the Prompt tree.', { bad: !copied });
}

function drawTreeDetail() {
  const root = $('tree-detail');
  const index = selectedIndex();
  const node = promptTree.data?.nodes[index];
  const s = promptTree.session;
  if (!node) {
    root.dataset.node = '';
    root.replaceChildren(h('div', { class: 'wt' }, h('b', {}, 'Prompt')), h('div', { class: 'talk' }, 'Choose a prompt to see what came of it.'));
    return;
  }
  const resumable = sessionsThrough(index)[0];
  const ending = resumable && resumable.head === index;
  const result = (c) => (c.failed === null ? 'no result' : c.failed ? 'error' : 'ok');
  const body = h('div', { class: 'talk' },
    h('h5', { class: 'user' }, 'You'), h('p', {}, node.text || node.label),
    node.reply ? h('h5', {}, 'Agent, last said') : null, node.reply ? h('p', {}, node.reply) : null,
    h('h5', {}, 'What the transcript records'),
    promptTree.data.records ? h('p', { class: 'verdict ' + (EVIDENCE[node.evidence]?.tone || '') }, EVIDENCE[node.evidence]?.long || '')
      : h('p', { class: 'verdict' }, 'This session is in an older format whose edits and commands are not read.'),
    node.files.length ? h('ul', {}, ...node.files.map((f) => h('li', { title: f.path }, f.path, f.edits > 1 ? h('em', {}, ` ×${f.edits}`) : null))) : null,
    node.commands.length ? h('ul', {}, ...node.commands.map((c) => h('li', { title: c.command }, h('i', { class: 'ev ' + (c.failed ? 'bad' : 'dim') }, result(c)), ' ', c.command,
      c.afterLastEdit ? h('em', {}, ' · after the last edit') : null, c.test && c.mixed ? h('em', {}, ' · result may not be the test’s') : null))) : null,
    h('p', { class: 'fine' }, `${node.tools} tool call${node.tools === 1 ? '' : 's'}. Changes made by shell commands or by sub-agents are not counted as edits.`),
    h('p', { class: 'fine' }, 'Going back in the conversation leaves your files as they are now.'),
    s.agent === 'pi' ? h('p', { class: 'fine' }, 'Branching a Pi session has not been tried with Pi itself.') : null);
  const note = !resumable ? 'Left behind in its session: branch to continue it' : ending ? '' : 'Resume goes to that session’s newest prompt';
  // A live update redraws this: keep the reader's place.
  const place = root.dataset.node === node.id ? root.querySelector('.talk')?.scrollTop : 0;
  root.dataset.node = node.id;
  root.replaceChildren(
    h('div', { class: 'wt' }, h('b', {}, node.current ? 'This prompt' : resumable ? 'Prompt on another branch' : 'Prompt left behind'), h('small', {}, when(node.time))),
    body,
    h('div', { class: 'acts' },
      h('button', { class: 'go', onclick: () => branchFrom(index) }, icon('i-tree'), 'Branch from here'),
      resumable ? h('button', { class: 'ghost', title: note, onclick: () => resumeSession({ agent: s.agent, account: s.account, id: resumable.id }) }, ending ? 'Resume' : 'Resume session') : null,
      h('button', { class: 'ghost', onclick: () => navigator.clipboard.writeText(node.text || node.label).then(() => toast('Prompt copied')) }, 'Copy prompt'),
      h('span', { class: 'info', title: note }, note)));
  body.scrollTop = place || 0;
}

function drawTreeHead() {
  const data = promptTree.data;
  const count = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;
  $('tree-sub').textContent = data ? `${count(data.nodes.length, 'prompt')} · ${count(data.forks, 'fork')}${data.sessions.length > 1 ? ` · ${data.sessions.length} sessions` : ''}` : '';
  $('tree-filters').replaceChildren(...TREE_FILTERS.map(([value, label]) => h('button', {
    class: promptTree.filter === value ? 'on' : '', 'aria-pressed': String(promptTree.filter === value),
    onclick: () => { promptTree.filter = value; drawTreeHead(); drawTreeGraph(); scrollToNode(selectedIndex()); },
  }, label)));
}

function drawTreeChooser() {
  const pick = $('tree-session');
  const all = [...(library.sessions || [])];
  const s = promptTree.session;
  if (s && !all.some((x) => treeKey(x) === treeKey(s))) all.unshift(s);
  pick.replaceChildren(...all.map((x) => h('option', { value: treeKey(x) }, `${x.account} · ${x.title || x.id}`.slice(0, 90))));
  if (s) pick.value = treeKey(s);
}

// ----------------------------------------------------------------- loading

/** Reads the tree. `fresh` starts over; otherwise it is an update, which keeps
 *  the selection and the place in the graph, and follows the newest prompt if
 *  that was the one selected. */
async function loadTree(fresh) {
  const mine = ++promptTree.request;
  const s = promptTree.session;
  if (fresh) {
    promptTree.data = null;
    promptTree.selected = null;
    promptTree.stamp = '';
    $('tree-canvas').replaceChildren(h('div', { class: 'ph' }, s ? 'Reading the session…' : 'There is no session to show yet.'));
    drawTreeHead();
    drawTreeDetail();
  }
  if (!s) return;
  const target = { account: s.account, id: s.id };
  // Taken before reading, so a change made during the read is seen next time.
  const stamp = await invoke('tree_stamp', target).catch(() => '');
  const data = await call('prompt_tree', target);
  if (mine !== promptTree.request) return;
  if (!data) { if (fresh) $('tree-canvas').replaceChildren(h('div', { class: 'ph' }, 'This session could not be read.')); return; }
  const before = promptTree.data;
  const head = (tree) => { const m = tree?.sessions.find((x) => x.opened); return m && m.head !== null ? tree.nodes[m.head]?.id : null; };
  const follow = !before || promptTree.selected === head(before);
  const moved = follow && head(data) !== promptTree.selected;
  promptTree.data = data;
  promptTree.stamp = stamp;
  if (follow || selectedIndex() < 0) promptTree.selected = head(data) || data.nodes.at(-1)?.id || null;
  drawTreeHead();
  const canvas = $('tree-canvas');
  const at = [canvas.scrollLeft, canvas.scrollTop];
  drawTreeGraph();
  if (!before || moved) scrollToNode(selectedIndex());
  else [canvas.scrollLeft, canvas.scrollTop] = at;
  drawTreeDetail();
}

/** Rereads the tree when one of its files has changed. */
async function checkTree() {
  const s = promptTree.session;
  if (state.screen !== 'tree' || !s || !promptTree.data || promptTree.checking || state.layer || document.hidden) return;
  // Not while text is selected, which a redraw would drop.
  if (String(window.getSelection())) return;
  promptTree.checking = true;
  try {
    const stamp = await invoke('tree_stamp', { account: s.account, id: s.id });
    if (s === promptTree.session && stamp !== promptTree.stamp) await loadTree(false);
  } catch { /* the file may be mid-change: the next check reads it */ } finally {
    promptTree.checking = false;
  }
}

/** Dragging the background moves the graph. */
function dragToPan(canvas) {
  let from = null;
  canvas.addEventListener('pointerdown', (e) => {
    if (e.button !== 0 || e.target.closest('.pcard')) return;
    const box = canvas.getBoundingClientRect();
    if (e.clientX - box.left >= canvas.clientWidth || e.clientY - box.top >= canvas.clientHeight) return; // a scrollbar
    from = { x: e.clientX + canvas.scrollLeft, y: e.clientY + canvas.scrollTop };
    canvas.setPointerCapture(e.pointerId);
    canvas.classList.add('panning');
  });
  canvas.addEventListener('pointermove', (e) => { if (from) { canvas.scrollLeft = from.x - e.clientX; canvas.scrollTop = from.y - e.clientY; } });
  for (const done of ['pointerup', 'pointercancel']) canvas.addEventListener(done, () => { from = null; canvas.classList.remove('panning'); });
}

function buildTreeScreen() {
  const root = $('tree');
  if (root.firstChild) return;
  const pick = h('select', { id: 'tree-session', 'aria-label': 'Session' });
  pick.addEventListener('change', () => {
    promptTree.session = (library.sessions || []).find((s) => treeKey(s) === pick.value) || promptTree.session;
    loadTree(true);
  });
  const canvas = h('div', { class: 'canvas', id: 'tree-canvas' });
  dragToPan(canvas);
  const key = (tone, label) => h('span', {}, h('i', { class: 'ev ' + tone }), label);
  root.append(
    h('article', { class: 'w dark' },
      h('div', { class: 'wt' }, icon('i-tree'), h('b', {}, 'Prompt tree'), h('small', { id: 'tree-sub' }),
        h('span', { style: { 'margin-left': 'auto' } }), h('div', { class: 'seg', id: 'tree-filters' })),
      h('div', { class: 'choosers' }, h('label', {}, 'Session', pick)),
      canvas,
      h('div', { class: 'legend' }, key('good', 'test passed'), key('bad', 'test failed'), key('warn', 'edited, not tested'), key('dim', 'result unclear'),
        h('span', {}, h('i', { class: 'dash' }), 'left behind'), h('span', { class: 'live' }, 'Updates as the agent works'))),
    h('article', { class: 'w dark', id: 'tree-detail' }));
  setInterval(checkTree, TREE_LIVE_MS);
}

/** Opens the tree of `session`, or else of the focused pane's, the one last
 *  shown, the one picked in Sessions, or the newest. */
async function showTree(session) {
  state.screen = 'tree';
  buildTreeScreen();
  render();
  if (!library.sessions) await loadSessionList();
  if (state.screen !== 'tree') return;
  const focused = state.panes.get(state.focus)?.info;
  const wanted = session
    || (library.sessions || []).find((s) => focused && s.id === focused.sessionId && s.account === focused.account)
    || promptTree.session
    || library.selected
    || (library.sessions || [])[0]
    || null;
  const same = wanted && promptTree.session && treeKey(wanted) === treeKey(promptTree.session) && promptTree.data;
  promptTree.session = wanted;
  drawTreeChooser();
  await loadTree(!same);
  if (same) scrollToNode(selectedIndex());
}
