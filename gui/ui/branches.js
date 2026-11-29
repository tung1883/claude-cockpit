'use strict';
// The Branches screen: the repository's graph, what a commit or a worktree's
// uncommitted work changed, and warnings about branches that clash. It only
// reads. Names, messages and diffs come from the repository: shown as text.

const LANE_COLOURS = ['#6D5EF5', '#2F9BE8', '#E8860C', '#149E6E', '#E0447F', '#8B6D3F'];
const ROW_H = 46;
const LANE_W = 16;
const MAX_LANES_DRAWN = 8;
const MAX_DIFF_LINES = 4000;

const git = {
  repo: null, // the folder asked about
  view: null,
  signature: '',
  row: null, // selected row id
  files: [],
  file: null, // selected path
  wanted: null, // a file to select once the row's files arrive
  request: 0,
  loading: false,
};

const laneColour = (lane) => LANE_COLOURS[lane % LANE_COLOURS.length];
const laneX = (lane) => 18 + Math.min(lane, MAX_LANES_DRAWN - 1) * LANE_W;
const samePath = (a) => String(a).replace(/[\\/]+/g, '/').replace(/\/$/, '').toLowerCase();

/** Folders worth offering: where cockpit started and where panes are. */
function repoChoices() {
  const seen = new Map();
  for (const dir of [state.about.cwd, ...[...state.panes.values()].map((p) => p.info.project)]) {
    if (dir && !seen.has(samePath(dir))) seen.set(samePath(dir), dir);
  }
  return [...seen.values()];
}

/** The panes whose folder is inside `path`, but not inside a deeper worktree. */
function panesIn(path) {
  const trees = git.view.worktrees.map((w) => samePath(w.path)).sort((a, b) => b.length - a.length);
  const home = (dir) => trees.find((t) => dir === t || dir.startsWith(t + '/'));
  return [...state.panes.values()].filter((p) => !p.dead && home(samePath(p.info.dir)) === samePath(path));
}

const treeOfRow = (row) => (row.id.startsWith('wt:') ? git.view.worktrees[Number(row.id.slice(3))] : git.view.worktrees.find((w) => w.head === row.id));

function buildBranchesScreen() {
  const root = $('branches');
  if (root.firstChild) return;
  const repos = h('select', { id: 'git-repo', 'aria-label': 'Repository folder' });
  repos.addEventListener('change', () => { git.repo = repos.value; git.row = null; git.signature = ''; loadBranches(true); });
  root.append(
    h('div', { class: 'warns', id: 'git-warns' }),
    h('article', { class: 'w light' },
      h('div', { class: 'wt' }, icon('i-branch'), h('b', {}, 'Branches'), h('small', { id: 'git-sub' }),
        h('span', { style: { 'margin-left': 'auto' } }), repos,
        h('button', { class: 'ghost', title: 'F5', onclick: () => loadBranches(true) }, 'Refresh')),
      h('div', { class: 'graph', id: 'git-graph' })),
    h('article', { class: 'w dark' },
      h('div', { class: 'wt' }, h('b', { id: 'git-title' }, 'Changes'), h('small', { id: 'git-meta' })),
      h('div', { class: 'diffwrap' }, h('div', { class: 'files', id: 'git-files' }), h('div', { class: 'code', id: 'git-code' })),
      h('div', { class: 'acts', id: 'git-acts' })));
}

function showBranches() {
  state.screen = 'branches';
  buildBranchesScreen();
  const focused = state.panes.get(state.focus);
  if (!git.repo) git.repo = focused?.info.project || state.about.cwd;
  render();
  loadBranches(true);
}

/** Reads the repository again; redraws only when something changed. */
async function loadBranches(byUser) {
  if (git.loading && !byUser) return;
  const mine = ++git.request;
  git.loading = true;
  const choices = repoChoices();
  if (!choices.some((c) => samePath(c) === samePath(git.repo))) choices.push(git.repo);
  const select = $('git-repo');
  select.replaceChildren(...choices.map((c) => h('option', { value: c, title: c }, folderName(c))));
  select.value = choices.find((c) => samePath(c) === samePath(git.repo));
  if (!git.view || byUser) $('git-sub').textContent = 'reading…';
  let view;
  try {
    view = await invoke('git_overview', { dir: git.repo });
  } catch (error) {
    if (mine !== git.request) return;
    git.loading = false;
    git.view = null;
    git.signature = '';
    $('git-sub').textContent = '';
    $('git-warns').replaceChildren();
    $('git-graph').replaceChildren(h('div', { class: 'ph' }, String(error)));
    $('git-files').replaceChildren();
    $('git-code').replaceChildren();
    $('git-acts').replaceChildren();
    $('git-title').textContent = 'Changes';
    $('git-meta').textContent = '';
    return;
  }
  if (mine !== git.request) return;
  git.loading = false;
  git.view = view;
  $('git-sub').textContent = `${folderName(view.repo)} · ${view.worktrees.length} checkout${view.worktrees.length === 1 ? '' : 's'} · compared with ${view.base}`;
  const signature = JSON.stringify([view, [...state.panes.values()].map((p) => [p.key, p.info.dir, p.title])]);
  const changed = signature !== git.signature;
  git.signature = signature;
  if (!view.rows.some((r) => r.id === git.row)) git.row = view.rows[0]?.id ?? null;
  if (changed || byUser) {
    drawWarnings();
    drawGraph();
  }
  // Uncommitted work can change without the list of files changing.
  if (changed || byUser || git.row?.startsWith('wt:')) loadFiles(!changed && !byUser);
}

function drawWarnings() {
  const { conflicts, overlaps, can_try_merge: canTryMerge } = git.view;
  const warns = [];
  for (const c of conflicts) {
    warns.push(h('div', { class: 'warn hard' }, h('span', { class: 'mark' }, '!'),
      h('span', { class: 'grow' }, h('b', {}, `${c.first} and ${c.second} would conflict in ${c.files.join(', ') || 'some files'}`),
        h('small', {}, 'From a trial merge of their commits. Uncommitted work is not included.')),
      h('button', { class: 'ghost', onclick: () => showFile(c.second, c.files[0]) }, 'Show')));
  }
  if (overlaps.length) {
    warns.push(h('div', { class: 'warn' }, h('span', { class: 'mark' }, '≈'),
      h('span', { class: 'grow' }, h('b', {}, `${overlaps.length} file${overlaps.length === 1 ? ' is' : 's are'} being changed in more than one checkout`),
        h('small', { title: overlaps.map((o) => `${o.file}: ${o.branches.join(', ')}`).join('\n') }, overlaps.slice(0, 4).map((o) => `${o.file} (${o.branches.join(' + ')})`).join(' · ') + (overlaps.length > 4 ? ' …' : '')))));
  }
  if (!canTryMerge) {
    warns.push(h('div', { class: 'warn' }, h('span', { class: 'mark' }, '?'), h('span', { class: 'grow' }, h('b', {}, 'Conflicts were not checked'), h('small', {}, 'This needs Git 2.38 or newer.'))));
  }
  $('git-warns').replaceChildren(...warns);
}

/** Selects the tip of `branch` and, in it, the last commit that changed `file`. */
async function showFile(branch, file) {
  const byId = new Map(git.view.rows.map((r) => [r.id, r]));
  let row = git.view.rows.find((r) => r.refs.includes(branch) && !r.id.startsWith('wt:'));
  // Walk back along the branch to a commit that touched the file.
  for (let steps = 0; row && steps < 30; steps++) {
    const files = await call('git_files', { repo: git.view.repo, id: row.id });
    if (!files) return;
    if (files.some((f) => f.path === file)) break;
    row = byId.get(row.parents[0]);
  }
  if (!row) { toast(`No recent commit on ${branch} changes ${file}`); return; }
  git.row = row.id;
  git.wanted = file;
  drawGraph();
  $('git-graph').querySelector('.commit.sel')?.scrollIntoView({ block: 'nearest' });
  loadFiles();
}

function graphPaths(rows) {
  const index = new Map(rows.map((r, i) => [r.id, i]));
  const y = (i) => i * ROW_H + ROW_H / 2 + 4;
  const paths = [];
  rows.forEach((row, i) => {
    row.parents.forEach((parent, n) => {
      const j = index.get(parent);
      const x1 = laneX(row.lane);
      if (j === undefined) { paths.push([`M${x1} ${y(i)} L${x1} ${rows.length * ROW_H + 8}`, row.lane, row]); return; }
      const x2 = laneX(rows[j].lane);
      const bend = ROW_H * 0.9;
      let d;
      if (x1 === x2) d = `M${x1} ${y(i)} L${x2} ${y(j)}`;
      // A branch runs down its own line and bends in where it started; a
      // merged-in parent bends away right after the merge.
      else if (n === 0) d = `M${x1} ${y(i)} L${x1} ${y(j) - bend} C${x1} ${y(j) - bend / 3} ${x2} ${y(j) - (bend * 2) / 3} ${x2} ${y(j)}`;
      else d = `M${x1} ${y(i)} C${x1} ${y(i) + (bend * 2) / 3} ${x2} ${y(i) + bend / 3} ${x2} ${y(i) + bend} L${x2} ${y(j)}`;
      paths.push([d, n === 0 ? row.lane : rows[j].lane, row]);
    });
  });
  return paths;
}

function drawGraph() {
  const { rows, lanes } = git.view;
  const box = $('git-graph');
  const keep = box.scrollTop;
  const gutter = laneX(Math.max(0, lanes - 1)) + 16;
  const height = rows.length * ROW_H + 8;
  const NS = 'http://www.w3.org/2000/svg';
  const make = (tag, attrs) => {
    const el = document.createElementNS(NS, tag);
    for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
    return el;
  };
  const svg = make('svg', { width: gutter, height });
  for (const [d, lane, row] of graphPaths(rows)) {
    svg.append(make('path', { d, fill: 'none', stroke: laneColour(lane), 'stroke-width': 2.5, ...(row.id.startsWith('wt:') ? { 'stroke-dasharray': '4 4' } : {}) }));
  }
  rows.forEach((r, i) => svg.append(make('circle', { cx: laneX(r.lane), cy: i * ROW_H + ROW_H / 2 + 4, r: 5.5, fill: r.id.startsWith('wt:') ? '#fff' : laneColour(r.lane), stroke: laneColour(r.lane), 'stroke-width': 3 })));
  const items = rows.map((r, i) => {
    const uncommitted = r.id.startsWith('wt:');
    const tree = treeOfRow(r);
    const panes = tree ? panesIn(tree.path) : [];
    const sub = uncommitted ? `${tree.changed.length} file${tree.changed.length === 1 ? '' : 's'} · ${folderName(tree.path)}` : `${r.short} · ${r.author} · ${ago(r.time)}`;
    return h('button', { class: 'commit' + (r.id === git.row ? ' sel' : ''), style: { top: i * ROW_H + 5 + 'px', left: gutter + 'px' }, title: r.subject, onclick: () => { git.row = r.id; git.wanted = null; drawGraph(); loadFiles(); } },
      h('span', { class: 'grow' }, h('b', {}, r.subject), h('small', {}, sub)),
      // Where a pane is working now. It says nothing about who wrote a commit.
      ...panes.slice(0, 3).map((p) => h('span', { title: `${p.title} (${p.info.account}) is working here` }, avatar(p.info.account, true))),
      ...r.refs.slice(0, 2).map((name) => h('span', { class: 'ref', style: { '--c': laneColour(r.lane) } }, name)));
  });
  box.replaceChildren(h('div', { class: 'inner', style: { height: height + 'px' } }, svg, ...items));
  box.scrollTop = keep;
}

function ago(seconds) {
  const s = Math.max(0, Date.now() / 1000 - seconds);
  if (s < 90) return 'just now';
  if (s < 3600) return `${Math.round(s / 60)} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86400)} d ago`;
}

async function loadFiles(quiet) {
  const row = git.view.rows.find((r) => r.id === git.row);
  const list = $('git-files');
  if (!row) { list.replaceChildren(); $('git-code').replaceChildren(h('div', { class: 'note' }, 'No commits yet.')); $('git-acts').replaceChildren(); return; }
  const wanted = row.id;
  $('git-title').textContent = row.subject;
  const files = await call('git_files', { repo: git.view.repo, id: row.id });
  if (git.row !== wanted || !files) return;
  const same = quiet && JSON.stringify(files) === JSON.stringify(git.files);
  git.files = files;
  const pick = git.wanted || git.file;
  git.file = files.some((f) => f.path === pick) ? pick : files[0]?.path ?? null;
  git.wanted = null;
  $('git-meta').textContent = `${files.length} file${files.length === 1 ? '' : 's'}${row.id.startsWith('wt:') ? '' : row.parents.length > 1 ? ' · merge, compared with its first parent' : ''}`;
  drawFileList();
  drawActions(row);
  loadDiff(same);
}

function drawFileList() {
  $('git-files').replaceChildren(...git.files.map((f) => h('button', { class: f.path === git.file ? 'sel' : '', title: f.path, onclick: () => { git.file = f.path; drawFileList(); loadDiff(); } },
    // Right-to-left so a long path is cut at its start; the mark keeps it in order.
    h('span', {}, '‎' + f.path), h('em', {}, f.added === null ? 'binary' : `+${f.added}`, f.removed ? h('i', {}, `−${f.removed}`) : null))));
}

function drawActions(row) {
  const tree = treeOfRow(row);
  const acts = [];
  if (tree) {
    for (const p of panesIn(tree.path).slice(0, 3)) acts.push(h('button', { class: 'ghost', onclick: () => reveal(p.key) }, avatar(p.info.account, true), `Show ${p.title}`));
    acts.push(h('button', { class: 'go', onclick: () => newPane({ dir: tree.path }) }, icon('i-plus'), 'New pane here'));
  }
  acts.push(h('span', { class: 'info' }, tree ? tree.path : 'This screen only reads the repository.'));
  $('git-acts').replaceChildren(...acts);
}

async function loadDiff(quiet) {
  const code = $('git-code');
  const row = git.row;
  const path = git.file;
  if (!path) { code.replaceChildren(h('div', { class: 'note' }, 'No file changes here.')); return; }
  const text = await call('git_diff', { repo: git.view.repo, id: row, path });
  if (git.row !== row || git.file !== path || text === undefined) return;
  const signature = `${row}\n${path}\n${text}`;
  if (quiet && code.dataset.signature === signature) return;
  const scroll = code.dataset.signature?.startsWith(`${row}\n${path}\n`) ? code.scrollTop : 0;
  code.dataset.signature = signature;
  const lines = text.replace(/\n$/, '').split('\n');
  let inHunk = false;
  const out = [];
  for (const line of lines.slice(0, MAX_DIFF_LINES)) {
    if (line.startsWith('@@')) { inHunk = true; out.push(h('div', { class: 'hunk' }, line)); continue; }
    if (line.startsWith('diff --git')) { inHunk = false; continue; }
    if (!inHunk) {
      if (/^(Binary |new file|deleted file|old mode|new mode)/.test(line)) out.push(h('div', { class: 'note' }, line));
      continue;
    }
    out.push(h('div', { class: line.startsWith('+') ? 'add' : line.startsWith('-') ? 'del' : '' }, line || ' '));
  }
  if (lines.length > MAX_DIFF_LINES) out.push(h('div', { class: 'note' }, `… ${lines.length - MAX_DIFF_LINES} more lines not shown`));
  code.replaceChildren(...(out.length ? out : [h('div', { class: 'note' }, 'No text changes to show.')]));
  code.scrollTop = scroll;
}

// Agents keep changing the repository while it is on screen.
setInterval(() => { if (state.screen === 'branches' && !state.layer && document.hasFocus()) loadBranches(false); }, 6000);
