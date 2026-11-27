'use strict';
// The Prompt tree screen: what was asked in a Claude Code session, where it
// was taken back and continued another way, and what the transcript records
// was changed and run for each prompt. It only reads. Everything here comes
// from a transcript: shown as text.

const EVIDENCE = {
  noEdits: { short: '', long: 'No file was changed by an edit tool.' },
  nothingRan: { short: 'nothing ran', long: 'Files were edited, and no command ran after the last edit.', tone: 'warn' },
  testFailed: { short: 'test failed', long: 'The last test command run after the last edit reported an error.', tone: 'bad' },
  somethingRan: { short: 'no test seen', long: 'Commands ran after the last edit, but none looks like a test.', tone: 'warn' },
  testUnclear: { short: 'test unclear', long: 'A test command ran after the last edit, but it was piped or chained, so the record does not say whether the tests passed.', tone: 'dim' },
  testPassed: { short: 'test passed', long: 'A test command, run on its own after the last edit, succeeded. This says nothing about what the tests cover.', tone: 'good' },
};

const promptTree = { session: null, data: null, selected: null, onlyCurrent: false, request: 0 };

const treeKey = (s) => `${s.account}|${s.id}`;

/** The order to list prompts in, each with how far in it is drawn: at a fork
 *  the abandoned ways come first, indented, and the line that went on keeps
 *  its place. */
function treeRows(nodes, onlyCurrent) {
  const children = nodes.map(() => []);
  const roots = [];
  nodes.forEach((node, i) => (node.parent === null ? roots : children[node.parent]).push(i));
  // The newest message under each prompt, by position in the file.
  const latest = nodes.map((_, i) => i);
  for (let i = nodes.length - 1; i >= 0; i--) {
    const parent = nodes[i].parent;
    if (parent !== null) latest[parent] = Math.max(latest[parent], latest[i]);
  }
  const out = [];
  // A stack, not recursion: a long session is one very deep chain.
  const stack = roots.slice().reverse().map((i) => ({ i, depth: 0, fork: false }));
  while (stack.length) {
    const { i, depth, fork } = stack.pop();
    if (onlyCurrent && !nodes[i].current) continue;
    out.push({ i, depth, fork });
    const next = children[i];
    if (!next.length) continue;
    const main = next.find((c) => nodes[c].current) ?? next.reduce((a, b) => (latest[b] > latest[a] ? b : a));
    stack.push({ i: main, depth, fork: false });
    for (const c of next.filter((x) => x !== main).reverse()) stack.push({ i: c, depth: depth + 1, fork: true });
  }
  return out;
}

const chip = (evidence) => (EVIDENCE[evidence]?.short ? h('i', { class: 'ev ' + EVIDENCE[evidence].tone }, EVIDENCE[evidence].short) : null);
const when = (time) => { const d = new Date(time); return Number.isNaN(d.getTime()) ? '' : d.toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }); };

function drawTreeList(reveal) {
  const list = $('tree-list');
  const data = promptTree.data;
  if (!data) return;
  if (!data.nodes.length) { list.replaceChildren(h('div', { class: 'ph' }, 'No prompts are saved in this session.')); return; }
  const rows = treeRows(data.nodes, promptTree.onlyCurrent);
  list.replaceChildren(...rows.map(({ i, depth, fork }) => {
    const node = data.nodes[i];
    return h('button', {
      class: 'node' + (node.current ? '' : ' left') + (i === promptTree.selected ? ' sel' : '') + (fork ? ' fork' : ''),
      style: { '--depth': Math.min(depth, 8) },
      title: node.label,
      'data-node': i,
      onclick: (e) => {
        promptTree.selected = i;
        list.querySelector('.node.sel')?.classList.remove('sel');
        e.currentTarget.classList.add('sel');
        drawTreeDetail();
      },
    }, h('span', { class: 'nd' }), h('span', { class: 'what' + (node.kind === 'prompt' ? '' : ' mono') }, node.label),
      node.files.length ? h('small', {}, `${node.files.length} file${node.files.length === 1 ? '' : 's'}`) : null, chip(node.evidence));
  }));
  if (reveal) list.querySelector('.node.sel')?.scrollIntoView({ block: 'center' });
}

function drawTreeDetail() {
  const root = $('tree-detail');
  const node = promptTree.data?.nodes[promptTree.selected];
  const s = promptTree.session;
  const resume = s ? h('button', { class: 'go', onclick: () => resumeSession(s) }, 'Resume session') : null;
  if (!node) { root.replaceChildren(h('div', { class: 'wt' }, h('b', {}, 'Prompt')), h('div', { class: 'talk' }, 'Choose a prompt to see what came of it.')); return; }
  const result = (c) => (c.failed === null ? 'no result' : c.failed ? 'error' : 'ok');
  const body = h('div', { class: 'talk' },
    h('h5', { class: 'user' }, 'You'), h('p', {}, node.text || node.label),
    node.reply ? h('h5', {}, 'Agent, last said') : null, node.reply ? h('p', {}, node.reply) : null,
    h('h5', {}, 'What the transcript records'),
    h('p', { class: 'verdict ' + (EVIDENCE[node.evidence]?.tone || '') }, EVIDENCE[node.evidence]?.long || ''),
    node.files.length ? h('ul', {}, ...node.files.map((f) => h('li', { title: f.path }, f.path, f.edits > 1 ? h('em', {}, ` ×${f.edits}`) : null))) : null,
    node.commands.length ? h('ul', {}, ...node.commands.map((c) => h('li', { title: c.command }, h('i', { class: 'ev ' + (c.failed ? 'bad' : 'dim') }, result(c)), ' ', c.command,
      c.afterLastEdit ? h('em', {}, ' · after the last edit') : null, c.test && c.mixed ? h('em', {}, ' · result may not be the test’s') : null))) : null,
    h('p', { class: 'fine' }, `${node.tools} tool call${node.tools === 1 ? '' : 's'}. Changes made by shell commands or by sub-agents are not counted as edits.`));
  root.replaceChildren(
    h('div', { class: 'wt' }, h('b', {}, node.current ? 'Prompt' : 'Prompt on a branch left behind'), h('small', {}, when(node.time))),
    body,
    h('div', { class: 'acts' }, resume, h('button', { class: 'ghost', onclick: () => navigator.clipboard.writeText(node.text || node.label).then(() => toast('Prompt copied')) }, 'Copy prompt'),
      h('span', { class: 'info' }, node.current ? '' : 'Resume continues the newest branch, not this one')));
  body.scrollTop = 0;
}

function drawTreeHead() {
  const data = promptTree.data;
  $('tree-sub').textContent = data ? `${data.nodes.length} prompt${data.nodes.length === 1 ? '' : 's'} · ${data.forks} fork${data.forks === 1 ? '' : 's'}` : '';
  $('tree-only').setAttribute('aria-pressed', String(promptTree.onlyCurrent));
  $('tree-only').classList.toggle('on', promptTree.onlyCurrent);
}

function drawTreeChooser() {
  const pick = $('tree-session');
  const all = (library.sessions || []).filter((s) => s.agent === 'claude');
  const s = promptTree.session;
  if (s && !all.some((x) => treeKey(x) === treeKey(s))) all.unshift(s);
  pick.replaceChildren(...all.map((x) => h('option', { value: treeKey(x) }, `${x.account} · ${x.title}`.slice(0, 90))));
  if (s) pick.value = treeKey(s);
}

async function loadTree(fresh) {
  const mine = ++promptTree.request;
  const s = promptTree.session;
  if (fresh) {
    promptTree.data = null;
    promptTree.selected = null;
    $('tree-list').replaceChildren(h('div', { class: 'ph' }, s ? 'Reading the session…' : 'There is no Claude Code session to show yet.'));
    drawTreeHead();
    drawTreeDetail();
  }
  if (!s) return;
  const data = await call('prompt_tree', { account: s.account, id: s.id });
  if (mine !== promptTree.request) return;
  if (!data) { if (fresh) $('tree-list').replaceChildren(h('div', { class: 'ph' }, 'This session could not be read.')); return; }
  promptTree.data = data;
  if (promptTree.selected === null || !data.nodes[promptTree.selected]) {
    // The newest prompt on the way the conversation went.
    promptTree.selected = data.nodes.reduce((best, node, i) => (node.current ? i : best), data.nodes.length - 1);
  }
  drawTreeHead();
  drawTreeList(true);
  drawTreeDetail();
}

function buildTreeScreen() {
  const root = $('tree');
  if (root.firstChild) return;
  const pick = h('select', { id: 'tree-session', 'aria-label': 'Session' });
  pick.addEventListener('change', () => {
    promptTree.session = (library.sessions || []).find((s) => treeKey(s) === pick.value) || promptTree.session;
    loadTree(true);
  });
  root.append(
    h('article', { class: 'w light' },
      h('div', { class: 'wt' }, icon('i-tree'), h('b', {}, 'Prompt tree'), h('small', { id: 'tree-sub' }),
        h('span', { style: { 'margin-left': 'auto' } }),
        h('button', { class: 'ghost', id: 'tree-only', onclick: () => { promptTree.onlyCurrent = !promptTree.onlyCurrent; drawTreeHead(); drawTreeList(true); } }, 'Newest line only'),
        h('button', { class: 'ghost', title: 'F5', onclick: () => loadTree(false) }, 'Refresh')),
      h('div', { class: 'choosers' }, h('label', {}, 'Session', pick)),
      h('div', { class: 'nodes', id: 'tree-list' })),
    h('article', { class: 'w dark', id: 'tree-detail' }));
}

/** Opens the tree of `session`, or else of the focused pane's, the one picked
 *  in Sessions, or the newest. */
async function showTree(session) {
  state.screen = 'tree';
  buildTreeScreen();
  render();
  if (!library.sessions) await loadSessionList();
  if (state.screen !== 'tree') return;
  const claude = (s) => s?.agent === 'claude';
  const focused = state.panes.get(state.focus)?.info;
  const wanted = (claude(session) && session)
    || (library.sessions || []).find((s) => claude(s) && focused && s.id === focused.sessionId && s.account === focused.account)
    || (claude(library.selected) && library.selected)
    || promptTree.session
    || (library.sessions || []).find(claude)
    || null;
  const same = wanted && promptTree.session && treeKey(wanted) === treeKey(promptTree.session) && promptTree.data;
  promptTree.session = wanted;
  drawTreeChooser();
  await loadTree(!same);
}
