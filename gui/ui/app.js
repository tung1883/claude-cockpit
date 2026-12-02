'use strict';
// The Umbr window. Session titles and messages come from transcripts, which
// can hold anything, and this page can start programs: all such text goes in as
// text (see `h`), never as HTML.

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const appWindow = window.__TAURI__.window.getCurrentWindow();

/** Most panes tiled at once; the rest wait in the rail. */
const MAX_TILED = 6;

const state = {
  about: { cwd: '' },
  accounts: [],
  panes: new Map(), // key -> pane
  focus: null,
  screen: 'workspace', // or 'sessions'
  nextKey: 1,
  clock: 0,
  limit: null, // the account to announce
  layer: null, // the open overlay
  maximized: false,
};

// ------------------------------------------------------------------ helpers

const $ = (id) => document.getElementById(id);

/** An element. Strings among the children become text nodes. */
function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [key, value] of Object.entries(attrs || {})) {
    if (value === undefined || value === null || value === false) continue;
    if (key.startsWith('on')) el.addEventListener(key.slice(2), value);
    else if (key === 'style') for (const [p, v] of Object.entries(value)) el.style.setProperty(p, v);
    else if (key in el && typeof value !== 'string') el[key] = value;
    else el.setAttribute(key, value === true ? '' : value);
  }
  el.append(...children.flat().filter((c) => c !== null && c !== undefined && c !== false));
  return el;
}

function icon(name, cls = 'ic') {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('class', cls);
  const use = document.createElementNS('http://www.w3.org/2000/svg', 'use');
  use.setAttribute('href', '#' + name);
  svg.append(use);
  return svg;
}

const stored = {
  get(key) { try { return localStorage.getItem(key); } catch { return null; } },
  set(key, value) { try { localStorage.setItem(key, value); } catch { /* a convenience only */ } },
};

const folderName = (path) => String(path).replace(/[\\/]+$/, '').split(/[\\/]/).pop() || path;
const account = (name) => state.accounts.find((a) => a.name === name);
const colour = (name) => 'c' + (Math.max(0, state.accounts.findIndex((a) => a.name === name)) % 6);
/** An account's picture: its agent's logo, ringed in the account's colour so two
 *  accounts of one agent can still be told apart. Never the name's letter. */
const AGENT_LOGO = { claude: ['i-logo-claude', 'Claude Code'], codex: ['i-logo-openai', 'Codex'], pi: ['i-logo-pi', 'Pi'] };
const avatar = (name, small) => {
  const kind = AGENT_LOGO[account(name)?.agent] ? account(name).agent : 'claude';
  return h('span', { class: `av logo ${kind} ${colour(name)}${small ? ' s' : ''}`, title: `${name} · ${AGENT_LOGO[kind][1]}` }, icon(AGENT_LOGO[kind][0], 'mark'));
};
const agentBadge = (kind) => (kind && kind !== 'claude' ? h('span', { class: 'badge ' + kind }, kind) : null);

function toast(message, { bad = false, action, label, sticky = false } = {}) {
  const el = h('div', { class: 'toast' + (bad ? ' bad' : '') }, h('span', {}, String(message)));
  if (action) el.append(h('button', { class: 'go', onclick: () => { el.remove(); action(); } }, label));
  el.append(h('button', { class: 'wb', 'aria-label': 'Dismiss', onclick: () => el.remove() }, icon('i-x')));
  $('toasts').append(el);
  if (!sticky) setTimeout(() => el.remove(), bad ? 12000 : 5000);
}

/** Runs a backend command, showing its error. Returns undefined on failure. */
async function call(command, args) {
  try {
    return await invoke(command, args);
  } catch (error) {
    toast(error, { bad: true });
    return undefined;
  }
}

// ----------------------------------------------------------------- overlays

function closeLayer(result) {
  const layer = state.layer;
  if (!layer) return;
  state.layer = null;
  layer.el.remove();
  layer.done?.(result);
  focusTerminal();
}

/** Shows `box` over the window. Esc and a click outside close it. */
function openLayer(box, done) {
  closeLayer();
  const el = h('div', { class: 'scrim', onmousedown: (e) => { if (e.target === el) closeLayer(); } }, box);
  state.layer = { el, done };
  $('layers').append(el);
}

/** A question with buttons: resolves to the chosen value, or null. */
function ask(title, text, buttons) {
  return new Promise((resolve) => {
    const row = buttons.map((b) => h('button', { class: b.primary ? 'go' + (b.danger ? ' danger' : '') : 'ghost', disabled: b.disabled, onclick: () => closeLayer(b.value) }, b.label));
    openLayer(h('section', { class: 'navy', role: 'dialog', 'aria-label': title },
      h('div', { class: 'sh' }, h('h3', {}, title)),
      h('div', { class: 'body' }, h('p', {}, text)),
      h('div', { class: 'sf' }, h('span', { class: 'note' }), row)), (v) => resolve(v ?? null));
    (row.find((b) => b.classList.contains('ghost')) || row[0]).focus();
  });
}

// -------------------------------------------------------------------- panes


const bytesOf = (base64) => Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));

/** What the terminal sends by itself, as opposed to what was typed. */
const isReport = (data) => /^\x1b(\[<|\[M|\[I$|\[O$|\[[?>]|\]|P)/.test(data) || /^\x1b\[\d+;\d+R$/.test(data);

function send(key, data) {
  // A session that ended at its limit has no program to type to.
  if (state.panes.get(key)?.ended) return;
  invoke('write_pane', { key, data, typed: !isReport(data) }).catch(() => {});
}

function makeTerminal(key) {
  const term = new window.Terminal({
    fontFamily: '"JetBrains Mono", "Cascadia Mono", Consolas, monospace',
    fontSize: 13,
    cursorBlink: true,
    scrollback: 5000,
    allowProposedApi: false,
    windowsPty: { backend: 'conpty', buildNumber: 21376 },
    theme: { background: '#10141B', foreground: '#D8E0F0', cursor: '#D8E0F0', selectionBackground: '#6D5EF566' },
  });
  const fit = new window.FitAddon.FitAddon();
  term.loadAddon(fit);
  // The backend answers these two queries itself (it must, even before the
  // page is ready); a second answer would reach the program as typing.
  term.parser.registerCsiHandler({ final: 'n' }, (params) => params[0] === 6);
  term.parser.registerCsiHandler({ final: 'c' }, () => true);
  term.onData((data) => send(key, data));
  term.onBinary((data) => send(key, data));
  term.onResize(({ cols, rows }) => invoke('resize_pane', { key, cols, rows }).catch(() => {}));
  term.attachCustomKeyEventHandler((e) => {
    if (e.type !== 'keydown') return true;
    const k = e.key.toLowerCase();
    if (e.ctrlKey && e.shiftKey && (k === 'k' || k === 'n')) return false; // the app's own
    if (e.ctrlKey && k === 'c' && term.hasSelection()) {
      navigator.clipboard.writeText(term.getSelection()).catch(() => toast('Could not copy', { bad: true }));
      term.clearSelection();
      e.preventDefault();
      return false;
    }
    if (e.ctrlKey && k === 'v') return false; // the browser pastes, and xterm brackets it
    if (e.key === 'Enter' && e.shiftKey) { // a new line in an agent's prompt
      send(key, '\x1b\r');
      e.preventDefault();
      return false;
    }
    return true;
  });
  return { term, fit };
}

function makePane(key, spec) {
  const { term, fit } = makeTerminal(key);
  const host = h('div', { class: 'host' });
  const head = h('div', { class: 'wt' });
  const screen = h('div', { class: 'screen' }, host);
  const el = h('article', { class: 'w dark', onmousedown: () => setFocus(key) }, head, screen);
  const pane = {
    key, term, fit, el, head, screen,
    info: { key, account: spec.account, kind: spec.shell ? 'shell' : account(spec.account)?.agent || 'claude', dir: spec.dir || state.about.cwd, project: spec.project || spec.dir || state.about.cwd },
    title: '', mode: 'small', status: 'unknown', limited: false, lastFocus: ++state.clock, dead: false, starting: true,
  };
  state.panes.set(key, pane);
  $('tiles').append(el);
  term.open(host);
  new ResizeObserver(() => { if (el.offsetParent) fit.fit(); }).observe(screen);
  return pane;
}

function dropPane(pane) {
  state.panes.delete(pane.key);
  pane.term.dispose();
  pane.el.remove();
  if (state.focus === pane.key) {
    const next = [...state.panes.values()].filter((p) => p.mode !== 'hidden').sort((a, b) => b.lastFocus - a.lastFocus)[0];
    state.focus = next ? next.key : null;
  }
}

function numberTitle(pane) {
  const same = [...state.panes.values()].filter((p) => p !== pane && p.info.account === pane.info.account && p.info.kind === pane.info.kind && p.info.project === pane.info.project);
  let n = 1;
  while (same.some((p) => p.title === `${pane.info.kind} ${n}`)) n++;
  pane.title = `${pane.info.kind} ${n}`;
}

/** Keeps at most MAX_TILED panes tiled, hiding the longest unused. */
function limitTiled(keep) {
  const tiled = () => [...state.panes.values()].filter((p) => p.mode !== 'hidden');
  while (tiled().length > MAX_TILED) {
    const oldest = tiled().filter((p) => p !== keep).sort((a, b) => a.lastFocus - b.lastFocus)[0];
    oldest.mode = 'hidden';
  }
}

/** Starts the pane `spec` describes. Returns it, or undefined. */
async function openPane(spec, { mode } = {}) {
  state.screen = 'workspace';
  const key = state.nextKey++;
  const pane = makePane(key, spec);
  const full = [...state.panes.values()].find((p) => p.mode === 'full');
  pane.mode = mode || (full ? 'full' : 'small');
  if (full && pane.mode === 'full') full.mode = 'small';
  if (pane.mode !== 'hidden') state.focus = key;
  limitTiled(pane);
  render();
  if (pane.mode !== 'hidden') pane.fit.fit();
  let info;
  try {
    info = await invoke('open_pane', { spec: { ...spec, key, cols: pane.term.cols, rows: pane.term.rows } });
  } catch (error) {
    dropPane(pane);
    render();
    toast(error, { bad: true });
    return undefined;
  }
  if (info.duplicateOf !== null && info.duplicateOf !== undefined) {
    dropPane(pane);
    reveal(info.duplicateOf);
    toast('That session is already open');
    return state.panes.get(info.duplicateOf);
  }
  pane.info = info;
  pane.starting = false;
  numberTitle(pane);
  render();
  focusTerminal();
  return pane;
}

function setFocus(key) {
  const pane = state.panes.get(key);
  if (!pane || state.focus === key) return;
  state.focus = key;
  pane.lastFocus = ++state.clock;
  render();
}

function reveal(key) {
  const pane = state.panes.get(key);
  if (!pane) return;
  state.screen = 'workspace';
  const full = [...state.panes.values()].find((p) => p.mode === 'full' && p !== pane);
  if (full) { full.mode = 'small'; pane.mode = 'full'; }
  else if (pane.mode === 'hidden') pane.mode = 'small';
  state.focus = key;
  pane.lastFocus = ++state.clock;
  limitTiled(pane);
  render();
  focusTerminal();
}

function hide(pane) {
  pane.mode = 'hidden';
  if (state.focus === pane.key) {
    const next = [...state.panes.values()].filter((p) => p.mode !== 'hidden').sort((a, b) => b.lastFocus - a.lastFocus)[0];
    state.focus = next ? next.key : null;
  }
  render();
}

function toggleFull(pane) {
  const full = pane.mode === 'full';
  for (const p of state.panes.values()) if (p.mode === 'full') p.mode = 'small';
  pane.mode = full ? 'small' : 'full';
  state.focus = pane.key;
  render();
  focusTerminal();
}

function focusTerminal() {
  const pane = state.panes.get(state.focus);
  if (pane && !state.layer && state.screen === 'workspace' && pane.mode !== 'hidden') pane.term.focus();
}

async function closePane(pane) {
  if (pane.dead) { dropPane(pane); render(); return; }
  let removeWorktree = false;
  const tree = pane.info.worktree ? await call('worktree_status', { key: pane.key }) : null;
  if (tree) {
    const [name, changed, ahead] = tree;
    const answer = await ask(`Close the pane in worktree ${name}`,
      changed ? `${changed} file(s) changed and not committed, so the worktree is kept.` : `The worktree is clean, with ${ahead} commit(s) of its own. Removing it deletes the folder and keeps the branch.`,
      [{ label: 'Cancel', value: null }, { label: 'Remove worktree', value: 'remove', disabled: changed > 0 }, { label: 'Keep worktree', value: 'keep', primary: true }]);
    if (!answer) return;
    removeWorktree = answer === 'remove';
  } else if (!pane.ended && (pane.status === 'working' || pane.status === 'blocked')) {
    const answer = await ask('Close this pane?', 'Its agent is in the middle of something. Closing ends it.',
      [{ label: 'Cancel', value: null }, { label: 'Close pane', value: 'yes', primary: true, danger: true }]);
    if (!answer) return;
  }
  const message = await call('close_pane', { key: pane.key, removeWorktree });
  if (!state.panes.has(pane.key)) return;
  dropPane(pane);
  render();
  if (message) toast(message);
}

// ----------------------------------------------------------------- hand off

function usageRow(name) {
  const used = account(name)?.usage;
  const pct = used ? Math.max(used.five ?? 0, used.seven ?? 0) : null;
  return {
    meter: pct === null ? null : h('div', { class: 'meter' }, h('i', { style: { width: Math.min(100, pct) + '%', '--m': pct >= 95 ? 'var(--warn)' : 'var(--violet2)' } })),
    label: pct === null ? 'usage unknown' : used.text,
  };
}

/** Asks for the account to copy a session of `from` into. */
async function pickTarget(from, what, running) {
  const targets = await call('handoff_targets', { from });
  if (!targets) return null;
  if (!targets.length) { toast('Handing off needs a second Claude Code account'); return null; }
  return new Promise((resolve) => {
    let chosen = targets[0];
    const list = h('div', { class: 'results' });
    const go = h('button', { class: 'go', onclick: () => closeLayer(chosen) }, `Hand off to ${chosen}`);
    const draw = () => list.replaceChildren(...targets.map((name) => {
      const u = usageRow(name);
      return h('button', { class: 'row' + (name === chosen ? ' sel' : ''), onclick: () => { chosen = name; go.textContent = `Hand off to ${name}`; draw(); } },
        avatar(name), h('span', { class: 'grow' }, h('b', {}, name), h('small', {}, u.label), u.meter));
    }));
    draw();
    openLayer(h('section', { class: 'navy', role: 'dialog', 'aria-label': 'Hand off' },
      h('div', { class: 'sh' }, h('h3', {}, 'Hand off to…')),
      h('div', { class: 'body' }, h('p', {}, what)), list,
      h('div', { class: 'sf' }, h('span', { class: 'note' }, running ? 'It is still working: unsaved output is lost.' : ''),
        h('button', { class: 'ghost', onclick: () => closeLayer(null) }, 'Cancel'), go)), (v) => resolve(v ?? null));
    go.focus();
  });
}

/** What to do when `to` already holds the session: '' when it does not, else
 *  'replace', 'new' or 'use'; null when cancelled or it could not be checked. */
async function chooseConflict(from, to, id) {
  const found = await call('handoff_compare', { from, to, id });
  if (found === undefined) return null;
  if (!found) return '';
  const buttons = [{ label: 'Cancel', value: null }];
  if (found.relation === 'same') buttons.push({ label: 'Use the one there', value: 'use', primary: true });
  else buttons.push({ label: 'Replace', value: 'replace' }, { label: 'Copy as new', value: 'new', primary: true });
  const note = found.relation === 'older' ? '' : found.relation === 'same' ? '' : ' Replacing loses what only the one there has.';
  return ask('The session is already there', found.text + note, buttons);
}

async function handOffPane(pane) {
  if (!pane || pane.dead || pane.info.kind !== 'claude') { toast('Choose a Claude Code pane to hand off'); return false; }
  const to = await pickTarget(pane.info.account, `The session in “${pane.title}” is copied and resumed in the same place. The old pane closes only after the new one starts.`, pane.status === 'working' && !pane.ended);
  if (!to || !state.panes.has(pane.key)) return false;
  if (!pane.info.sessionId) { toast('This pane has not reported its session yet'); return false; }
  const conflict = await chooseConflict(pane.info.account, to, pane.info.sessionId);
  if (conflict === null || !state.panes.has(pane.key)) return false;
  const key = state.nextKey++;
  const next = makePane(key, { account: to, dir: pane.info.dir, project: pane.info.project });
  next.mode = 'hidden';
  let result;
  try {
    result = await invoke('hand_off', { key: pane.key, to, newKey: key, cols: pane.term.cols, rows: pane.term.rows, conflict });
  } catch (error) {
    dropPane(next);
    render();
    toast(`Handoff failed: ${error}`, { bad: true });
    return false;
  }
  const [info, stripped] = result;
  next.info = info;
  next.starting = false;
  next.mode = pane.mode;
  next.lastFocus = ++state.clock;
  // The same place in the grid.
  $('tiles').insertBefore(next.el, pane.el);
  const order = [...state.panes.entries()].filter(([k]) => k !== key);
  order.splice(order.findIndex(([k]) => k === pane.key), 1, [key, next]);
  pane.term.dispose();
  pane.el.remove();
  state.panes = new Map(order);
  state.focus = key;
  numberTitle(next);
  render();
  focusTerminal();
  toast(`Handed off to ${to}` + (stripped ? ` (${stripped} thinking blocks left out)` : ''));
  refreshAccounts();
  return true;
}

// ---------------------------------------------------------------- new pane

/** `preset.dir` opens the sheet on "Choose a folder" with it filled in. */
async function newPane(preset = {}) {
  await refreshAccounts();
  if (!state.accounts.length) { addAccount(); return; }
  const pick = { account: state.panes.get(state.focus)?.info.account || stored.get('lastAccount'), folder: 0, session: null, tree: null };
  if (!account(pick.account)) pick.account = state.accounts[0].name;
  let folders = [];
  let sessions = [];
  let request = 0; // ignores answers that arrive after a newer choice

  const accountsCol = h('div', { class: 'col' });
  const folderCol = h('div', { class: 'col' });
  const sessionCol = h('div', { class: 'col' });
  const note = h('span', { class: 'note' });
  const openButton = h('button', { class: 'go', onclick: () => confirmPick() }, 'Open pane');

  const column = (el, title, rows) => el.replaceChildren(h('div', { class: 'ph' }, title), ...rows);
  const row = (selected, onclick, lead, title, sub, extra = {}) =>
    h('button', { class: 'row' + (selected ? ' sel' : ''), onclick, ondblclick: () => confirmPick(), ...extra }, lead, h('span', { class: 'grow' }, h('b', {}, title), sub ? h('small', {}, sub) : null));
  const keepFocus = (el, draw) => {
    const index = [...el.querySelectorAll('button')].indexOf(document.activeElement);
    draw();
    if (index >= 0) el.querySelectorAll('button')[index]?.focus();
  };

  function drawAccounts() {
    keepFocus(accountsCol, () => column(accountsCol, 'Account', state.accounts.map((a) => {
      const sub = !a.installed ? `${a.agentTitle} is not installed` : `${a.agentTitle}${a.usage ? ' · ' + Math.round(Math.max(a.usage.five ?? 0, a.usage.seven ?? 0)) + '% used' : ''}`;
      return row(a.name === pick.account, () => { pick.account = a.name; loadFolders(); }, avatar(a.name), a.name, sub);
    })));
    openButton.disabled = !account(pick.account)?.installed;
  }

  function drawFolders() {
    const rows = folders.map((f, i) => row(pick.folder === i, () => { pick.folder = i; loadSessions(); }, icon('i-folder'), folderName(f.path), f.current ? `current · ${f.label}` : f.label));
    rows.push(row(pick.folder === 'choose', () => { pick.folder = 'choose'; drawFolders(); drawChoose(); }, icon('i-search'), 'Choose a folder…'));
    rows.push(row(pick.folder === 'tree', () => { pick.folder = 'tree'; drawFolders(); drawTree(); }, icon('i-branch'), 'New worktree…'));
    keepFocus(folderCol, () => column(folderCol, 'Folder', rows));
  }

  function drawSessions() {
    const rows = [row(pick.session === null, () => { pick.session = null; drawSessions(); }, icon('i-plus'), 'New session', 'start fresh in this folder')];
    for (const s of sessions) rows.push(row(pick.session === s.id, () => { pick.session = s.id; drawSessions(); }, icon('i-clock'), s.title, s.age));
    keepFocus(sessionCol, () => column(sessionCol, 'Session', rows));
    const f = folders[pick.folder];
    note.textContent = f ? `${pick.account} · ${f.path} · ${pick.session ? 'resume' : 'new session'}` : '';
  }

  /** The folder typed under "Choose a folder…". */
  let typed = preset.dir || state.about.cwd;
  function drawChoose() {
    const list = h('div', {});
    const input = h('input', { value: typed, spellcheck: false, 'aria-label': 'Folder path' });
    let latest = 0;
    const suggest = async () => {
      const mine = ++latest;
      const found = await call('complete_dir', { input: input.value });
      if (mine !== latest || !found) return;
      list.replaceChildren(...found.map((path) => h('button', { class: 'row', onclick: () => { input.value = typed = path; input.focus(); suggest(); } }, icon('i-folder'), h('span', { class: 'grow' }, h('b', {}, folderName(path))))));
    };
    input.addEventListener('input', () => { typed = input.value; suggest(); });
    input.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); confirmPick(); } });
    column(sessionCol, 'Folder path', [h('div', { class: 'form' }, h('div', { class: 'field' }, input)), list]);
    note.textContent = `${pick.account} · new session in the folder you type`;
    suggest();
  }

  function drawTree() {
    const dir = h('input', { value: state.about.cwd, spellcheck: false });
    const name = h('input', { spellcheck: false });
    const base = h('select', {});
    const status = h('p', {});
    let latest = 0;
    const look = async () => {
      const mine = ++latest;
      pick.tree = null;
      const repo = await call('repo', { dir: dir.value });
      if (mine !== latest) return;
      if (!repo) { status.textContent = 'Not a git repository.'; base.replaceChildren(); return; }
      if (!name.value) name.value = repo.suggested;
      base.replaceChildren(...repo.bases.map((b) => h('option', { value: b }, b)));
      status.textContent = 'A new folder and branch are created when the pane opens.';
      pick.tree = { dir, name, base };
    };
    dir.addEventListener('change', look);
    column(sessionCol, 'New worktree', [h('div', { class: 'form' }, h('label', {}, 'Repository folder'), h('div', { class: 'field' }, dir),
      h('label', {}, 'Name'), h('div', { class: 'field' }, name), h('label', {}, 'Start from'), base, status)]);
    note.textContent = `${pick.account} · new worktree`;
    look();
  }

  async function loadFolders() {
    const mine = ++request;
    pick.folder = 0;
    pick.session = null;
    folders = [];
    sessions = [];
    drawAccounts();
    column(folderCol, 'Folder', [h('div', { class: 'ph' }, 'Loading…')]);
    column(sessionCol, 'Session', []);
    const found = await call('folders', { account: pick.account });
    if (mine !== request || !found) return;
    folders = found;
    if (preset.dir) {
      pick.folder = 'choose';
      drawFolders();
      drawChoose();
      return;
    }
    drawFolders();
    loadSessions();
  }

  async function loadSessions() {
    const mine = ++request;
    pick.session = null;
    sessions = [];
    drawFolders();
    drawSessions();
    const f = folders[pick.folder];
    if (!f?.sessions) return;
    const found = await call('folder_sessions', { account: pick.account, folder: f.path });
    if (mine !== request || !found) return;
    sessions = found;
    drawSessions();
  }

  async function confirmPick() {
    if (!account(pick.account)?.installed) return;
    const spec = { account: pick.account };
    if (pick.folder === 'choose') {
      spec.dir = typed;
    } else if (pick.folder === 'tree') {
      if (!pick.tree) return;
      spec.dir = pick.tree.dir.value;
      spec.newWorktree = { name: pick.tree.name.value.trim(), base: pick.tree.base.value };
    } else {
      const f = folders[pick.folder];
      if (!f) return;
      spec.dir = f.path;
      if (pick.session) {
        spec.resume = pick.session;
        // An agent finds a session by the folder it started in.
        const started = await call('session_dir', { account: pick.account, id: pick.session });
        if (started) spec.dir = started;
      }
    }
    stored.set('lastAccount', pick.account);
    closeLayer();
    openPane(spec);
  }

  const box = h('section', { class: 'navy wide', role: 'dialog', 'aria-label': 'New pane' },
    h('div', { class: 'sh' }, icon('brand', 'brand'), h('h3', {}, 'New pane'),
      h('button', { class: 'ghost', onclick: () => { closeLayer(); palette(); } }, icon('i-search'), 'Search all sessions')),
    h('div', { class: 'cols' }, accountsCol, folderCol, sessionCol),
    h('div', { class: 'sf' }, note,
      h('button', { class: 'ghost', onclick: () => { closeLayer(); openPane({ account: pick.account, shell: true, dir: folders[pick.folder]?.path }); } }, icon('i-term'), 'Shell here'),
      h('button', { class: 'ghost', onclick: () => closeLayer() }, 'Cancel'), openButton));
  // Arrows move within and between the columns.
  box.addEventListener('keydown', (e) => {
    const col = e.target.closest?.('.col');
    if (!col || e.target.tagName !== 'BUTTON') return;
    const buttons = [...col.querySelectorAll('button')];
    const at = buttons.indexOf(e.target);
    const columns = [accountsCol, folderCol, sessionCol];
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      const next = buttons[(at + (e.key === 'ArrowDown' ? 1 : buttons.length - 1)) % buttons.length];
      next.focus();
      next.click();
    } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
      const other = columns[columns.indexOf(col) + (e.key === 'ArrowRight' ? 1 : -1)];
      (other?.querySelector('.sel') || other?.querySelector('button, input'))?.focus();
    } else if (e.key === 'Enter') {
      confirmPick();
    } else return;
    e.preventDefault();
  });
  openLayer(box);
  await loadFolders();
  accountsCol.querySelector('.sel')?.focus();
}

// ------------------------------------------------------------- add account

async function addAccount() {
  const agents = await call('agents');
  if (!agents) return;
  let kind = agents[0];
  const name = h('input', { placeholder: 'work, personal…', spellcheck: false });
  const existing = h('input', { type: 'checkbox' });
  const existingRow = h('label', { class: 'checks' }, existing, h('span', {}));
  const hint = h('p', {});
  const seg = h('div', { class: 'seg' });
  const draw = () => {
    seg.replaceChildren(...agents.map((a) => h('button', { class: a === kind ? 'on' : '', onclick: () => { kind = a; existing.checked = false; draw(); } }, a.title)));
    existingRow.hidden = !kind.existing;
    existingRow.lastChild.textContent = `Use the login and sessions already in ${kind.existing}`;
    hint.textContent = !kind.installed ? `${kind.title} is not installed on this computer, so its panes cannot start yet.`
      : existing.checked ? 'umbr reads that folder where it is. Removing the account never deletes it.'
        : 'The account starts empty. Log in inside its first pane.';
  };
  existing.addEventListener('change', draw);
  const create = async () => {
    try {
      await invoke('add_account', { name: name.value, agent: kind.id, useExisting: existing.checked });
    } catch (error) {
      toast(error, { bad: true });
      return;
    }
    const made = name.value.trim();
    closeLayer();
    await refreshAccounts();
    if (kind.installed) toast(`Added ${made}`, { label: 'Open a pane', action: () => openPane({ account: made }) });
    else toast(`Added ${made}`);
  };
  name.addEventListener('keydown', (e) => { if (e.key === 'Enter') create(); });
  openLayer(h('section', { class: 'navy', role: 'dialog', 'aria-label': 'Add account' },
    h('div', { class: 'sh' }, h('h3', {}, 'Add account')),
    h('div', { class: 'form' }, h('label', {}, 'Agent'), seg, h('label', {}, 'Name'), h('div', { class: 'field' }, name), existingRow, hint),
    h('div', { class: 'sf' }, h('span', { class: 'note' }), h('button', { class: 'ghost', onclick: () => closeLayer() }, 'Cancel'), h('button', { class: 'go', onclick: create }, 'Add account'))));
  draw();
  name.focus();
}

// ---------------------------------------------------------------- sessions

async function resumeSession(s, accountName = s.account) {
  const dir = await call('session_dir', { account: accountName, id: s.id });
  openPane({ account: accountName, resume: s.id, dir: dir || undefined });
}

async function handOffSession(s) {
  const to = await pickTarget(s.account, `“${s.title}” is copied to the account you choose and resumed there.`, false);
  if (!to) return;
  const conflict = await chooseConflict(s.account, to, s.id);
  if (conflict === null) return;
  let id = s.id;
  if (conflict !== 'use') {
    const copied = await call('copy_session', { from: s.account, to, id: s.id, conflict });
    if (copied === undefined) return;
    id = copied[1];
  }
  await resumeSession({ ...s, id }, to);
}

const library = { sessions: null, filter: '', query: '', selected: null };

function drawLibrary() {
  const root = $('library');
  if (!root.firstChild) {
    const search = h('input', { placeholder: 'Filter by title, folder or account', spellcheck: false, 'aria-label': 'Filter sessions' });
    search.addEventListener('input', () => { library.query = search.value.toLowerCase(); drawList(); });
    root.append(
      h('article', { class: 'w light' }, h('div', { class: 'wt' }, icon('i-clock'), h('b', {}, 'Sessions'), h('small', { id: 'lib-count' })),
        h('div', { class: 'field' }, icon('i-search'), search), h('div', { class: 'filters', id: 'lib-filters' }), h('div', { class: 'list', id: 'lib-list' })),
      h('article', { class: 'w dark', id: 'lib-detail' }));
  }
  drawList();
  drawDetail();
}

function drawList() {
  const chips = [['', 'All'], ...state.accounts.map((a) => [a.name, a.name])];
  $('lib-filters').replaceChildren(...chips.map(([value, label]) => h('button', { class: library.filter === value ? 'on' : '', onclick: () => { library.filter = value; drawList(); } }, label)));
  if (!library.sessions) { $('lib-list').replaceChildren(h('div', { class: 'ph' }, 'Reading sessions…')); return; }
  const words = library.query.split(/\s+/).filter(Boolean);
  const shown = library.sessions.filter((s) => (!library.filter || s.account === library.filter) && words.every((w) => `${s.title} ${s.folder} ${s.account} ${s.agent}`.toLowerCase().includes(w)));
  $('lib-count').textContent = `${shown.length} shown · newest ${library.sessions.length} across accounts`;
  $('lib-list').replaceChildren(...(shown.length ? shown.map((s) => h('button', { class: 'row' + (library.selected === s ? ' sel' : ''), ondblclick: () => resumeSession(s), onclick: () => { library.selected = s; drawList(); drawDetail(); } },
    avatar(s.account), h('span', { class: 'grow' }, h('b', {}, s.title), h('small', {}, s.folder || 'unknown folder', agentBadge(s.agent))), h('time', {}, s.age))) : [h('div', { class: 'ph' }, 'No sessions match.')]));
}

async function drawDetail() {
  const root = $('lib-detail');
  const s = library.selected;
  if (!s) { root.replaceChildren(h('div', { class: 'wt' }, h('b', {}, 'Preview')), h('div', { class: 'talk' }, 'Choose a session to read it.')); return; }
  const talk = h('div', { class: 'talk' }, 'Loading…');
  root.replaceChildren(h('div', { class: 'wt' }, h('b', {}, 'Preview'), h('small', {}, s.title)), talk,
    h('div', { class: 'acts' }, h('button', { class: 'go', onclick: () => resumeSession(s) }, 'Resume'),
      account(s.account)?.canHandOff ? h('button', { class: 'ghost', onclick: () => handOffSession(s) }, icon('i-swap'), 'Hand off') : null,
      h('button', { class: 'ghost', onclick: () => showTree(s) }, icon('i-tree'), 'Prompt tree'), ...sessionActions(s)));
  const messages = await call('transcript', { account: s.account, id: s.id });
  if (library.selected !== s || !messages) return;
  talk.replaceChildren(...(messages.length ? messages.flatMap((m) => [h('h5', { class: m.role }, m.role === 'user' ? 'You' : 'Agent'), h('p', {}, m.text)]) : [h('p', {}, 'No readable messages in this session.')]));
  talk.scrollTop = talk.scrollHeight;
}

async function loadSessionList() {
  const found = await call('all_sessions');
  if (!found) return [];
  const keep = library.selected?.id;
  library.sessions = found;
  library.selected = found.find((s) => s.id === keep) || null;
  return found;
}

async function showSessions() {
  state.screen = 'sessions';
  render();
  drawLibrary();
  await loadSessionList();
  if (state.screen === 'sessions') drawLibrary();
}

// ------------------------------------------------------------------ search

async function palette() {
  const input = h('input', { placeholder: 'Search panes, sessions and actions', spellcheck: false, 'aria-label': 'Search' });
  const results = h('div', { class: 'results' });
  let items = [];
  let at = 0;
  const run = (item) => { closeLayer(); item.run(); };
  const draw = () => {
    const words = input.value.toLowerCase().split(/\s+/).filter(Boolean);
    const match = (text) => words.every((w) => text.toLowerCase().includes(w));
    const panes = [...state.panes.values()].filter((p) => match(`${p.title} ${p.info.account} ${p.info.dir}`)).map((p) => ({ group: 'Open panes', lead: avatar(p.info.account), title: p.title, sub: `${folderName(p.info.dir)} · ${p.info.account}`, run: () => reveal(p.key) }));
    const sessions = (library.sessions || []).filter((s) => match(`${s.title} ${s.folder} ${s.account} ${s.agent}`)).slice(0, 12).map((s) => ({ group: 'Sessions', lead: avatar(s.account), title: s.title, sub: `${s.folder} · ${s.account} · ${s.age}`, run: () => resumeSession(s) }));
    const focused = state.panes.get(state.focus);
    const actions = [
      ['i-plus', 'New pane', () => newPane()], ['i-clock', 'All sessions', showSessions], ['i-branch', 'Branches and diffs', showBranches], ['i-user', 'Add account', addAccount],
      ['i-map', 'Repository map', () => showMap()], ['i-doc', 'Architecture docs', showDocs], ['i-rule', 'Rules and tests', () => showRules()], ['i-flow', 'Processes: state and sequence diagrams', showFlows],
      ['i-tree', 'Prompt tree', () => showTree()], ['i-book', 'Memory and notes', showMemory], ['i-gear', 'Settings', showSettings],
      ['i-swap', 'Hand off the current pane', () => handOffPane(focused)], ['i-moon', 'Night mode: darker panels', toggleNight], ['i-moon', 'Next wallpaper', nextWallpaper], ['i-dock', 'Show or hide the dock', () => setDock(!document.body.classList.contains('no-dock'))],
    ].filter(([, title]) => match(title)).map(([name, title, action]) => ({ group: 'Actions', lead: icon(name), title, run: action }));
    items = [...panes, ...sessions, ...actions];
    at = Math.min(at, Math.max(0, items.length - 1));
    let group = '';
    results.replaceChildren(...items.flatMap((item, i) => {
      const head = item.group !== group ? h('div', { class: 'ph' }, (group = item.group)) : null;
      return [head, h('button', { class: 'row' + (i === at ? ' sel' : ''), onclick: () => run(item) }, item.lead, h('span', { class: 'grow' }, h('b', {}, item.title), item.sub ? h('small', {}, item.sub) : null))];
    }).filter(Boolean), ...(items.length ? [] : [h('div', { class: 'ph' }, library.sessions ? 'Nothing matches.' : 'Reading sessions…')]));
    results.querySelector('.sel')?.scrollIntoView({ block: 'nearest' });
  };
  input.addEventListener('input', () => { at = 0; draw(); });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown') at = Math.min(items.length - 1, at + 1);
    else if (e.key === 'ArrowUp') at = Math.max(0, at - 1);
    else if (e.key === 'Enter') { if (items[at]) run(items[at]); return; }
    else return;
    e.preventDefault();
    draw();
  });
  openLayer(h('section', { class: 'navy mid', role: 'dialog', 'aria-label': 'Search' }, h('div', { class: 'pin' }, icon('i-search'), input), results));
  draw();
  input.focus();
  await loadSessionList();
  if (input.isConnected) draw();
}

// --------------------------------------------------------------- rendering

const LOOKS = { working: ['working', '#6FB1FF'], blocked: ['asks you', 'var(--amber)'], done: ['done', 'var(--live)'], idle: ['idle', '#8A96B2'] };

function look(pane) {
  if (pane.dead) return ['ended', 'var(--warn)'];
  if (pane.ended) return ['ended at limit', '#FF8A8A'];
  if (pane.limited) return ['limit', '#FF8A8A'];
  if (pane.starting) return ['starting', '#8A96B2'];
  return LOOKS[pane.status] || ['', '#8A96B2'];
}

function drawHead(pane) {
  const [label, tone] = look(pane);
  const i = pane.info;
  // Rebuilt only when something shown changes, so a click is never lost to a redraw.
  const signature = [pane.title, i.account, i.kind, i.dir, i.worktree, label, pane.mode].join('|');
  if (pane.signature === signature) return;
  pane.signature = signature;
  const button = (name, title, action) => h('button', { class: 'wb', title, 'aria-label': title, onclick: (e) => { e.stopPropagation(); action(); } }, icon(name));
  pane.head.replaceChildren(...[icon('i-term'), h('b', {}, pane.title || 'starting…'),
    h('span', { class: 'chip' }, avatar(i.account, true), i.account, agentBadge(i.kind)),
    h('small', { title: i.dir }, i.worktree ? `wt:${i.worktree} · ${folderName(i.project)}` : folderName(i.dir)),
    h('span', { class: 'state' + (label === 'working' ? ' run' : ''), style: { '--c': tone }, title: label || undefined }, label ? h('i') : null, label),
    i.kind === 'claude' && !pane.dead ? button('i-swap', 'Hand off to another account', () => handOffPane(pane)) : null,
    button('i-max', pane.mode === 'full' ? 'Back to the grid' : 'Full size', () => toggleFull(pane)),
    button('i-min', 'Hide to the rail', () => hide(pane)),
    button('i-x', 'Close pane', () => closePane(pane))].filter(Boolean));
}

/** The last lines on a pane's screen, for its rail preview. */
function preview(pane) {
  const buffer = pane.term.buffer.active;
  const lines = [];
  for (let y = buffer.length - 1; y >= 0 && lines.length < 4; y--) {
    const text = buffer.getLine(y)?.translateToString(true).trimEnd();
    if (text) lines.unshift(text.slice(0, 40));
  }
  return lines.join('\n');
}

function drawRail() {
  const hidden = [...state.panes.values()].filter((p) => p.mode === 'hidden' || ([...state.panes.values()].some((f) => f.mode === 'full') && p.mode !== 'full'));
  const rail = $('rail');
  rail.hidden = !hidden.length || state.screen !== 'workspace';
  const signature = hidden.map((p) => `${p.key}${p.title}${look(p)[0]}${preview(p)}`).join('\u0001');
  if (rail.dataset.signature === signature) return;
  rail.dataset.signature = signature;
  rail.replaceChildren(...hidden.map((p) => h('button', { class: 'thumb', title: `${p.title} · ${p.info.account}`, onclick: () => reveal(p.key) },
    h('pre', {}, preview(p)), h('em', {}, h('i', { style: { '--c': look(p)[1] } }), h('span', {}, p.title)))));
}

function drawSide() {
  const side = $('side');
  const accounts = state.accounts.map((a) => {
    const used = a.usage ? Math.max(a.usage.five ?? 0, a.usage.seven ?? 0) : null;
    return h('button', { class: 'row', title: `${a.agentTitle} · ${a.sessions} sessions${a.usage ? '\n' + a.usage.text : a.reportsUsage ? '' : '\nusage is not available for this agent'}`, onclick: () => (a.installed ? openPane({ account: a.name }) : toast(`${a.agentTitle} is not installed`)) },
      avatar(a.name), h('span', { class: 'grow' }, h('b', {}, a.name, agentBadge(a.agent)),
        used === null ? h('small', {}, a.reportsUsage ? 'no usage reading yet' : 'usage not available') : h('div', { class: 'meter' }, h('i', { style: { width: Math.min(100, used) + '%', '--m': a.usage.limited ? 'var(--warn)' : '#fff' } }))),
      used === null ? null : h('span', { class: 'pct' + (a.usage.limited ? ' hot' : '') }, Math.round(used) + '%'));
  });
  const panes = [...state.panes.values()].map((p) => h('button', { class: 'row' + (p.key === state.focus && state.screen === 'workspace' ? ' sel' : '') + (p.mode === 'hidden' ? ' faded' : ''), onclick: () => reveal(p.key) },
    h('span', { class: 'dot', style: { '--c': look(p)[1] } }), h('span', { class: 'grow' }, h('b', {}, p.title || 'starting…'), h('small', {}, `${folderName(p.info.dir)} · ${p.info.account}`))));
  const link = (name, title, action, selected) => h('button', { class: 'row' + (selected ? ' sel' : ''), onclick: action }, icon(name), h('span', { class: 'grow' }, h('b', {}, title)));
  // (More screens add themselves to the library below.)
  const signature = JSON.stringify([state.accounts, state.focus, state.screen, [...state.panes.values()].map((p) => [p.key, p.title, p.mode, look(p), p.info.dir])]);
  if (side.dataset.signature === signature) return;
  side.dataset.signature = signature;
  side.replaceChildren(h('h4', {}, 'Accounts'), ...accounts, link('i-user', 'Add account', addAccount),
    ...(panes.length ? [h('h4', {}, 'Open panes'), ...panes] : []),
    h('h4', {}, 'Library'), link('i-term', 'Workspace', () => { state.screen = 'workspace'; render(); focusTerminal(); }, state.screen === 'workspace' && !panes.length), link('i-clock', 'Sessions', showSessions, state.screen === 'sessions' || state.screen === 'editor'),
    link('i-branch', 'Branches', showBranches, state.screen === 'branches'),
    link('i-tree', 'Prompt tree', () => showTree(), state.screen === 'tree'),
    link('i-map', 'Map', () => showMap(), state.screen === 'codemap'),
    link('i-doc', 'Docs', showDocs, state.screen === 'archdocs'),
    link('i-rule', 'Rules', () => showRules(), state.screen === 'rulescreen'),
    link('i-flow', 'Processes', showFlows, state.screen === 'flows'),
    link('i-book', side.dataset.dirty === 'true' ? 'Memory & notes •' : 'Memory & notes', showMemory, state.screen === 'memory'),
    link('i-gear', 'Settings', showSettings, state.screen === 'settings'));
}

function drawMenu() {
  const menu = $('menu');
  const closed = document.body.classList.contains('no-dock');
  const signature = [state.about.cwd, state.panes.size, closed, state.maximized].join('|');
  if (menu.dataset.signature === signature) return;
  const popped = menu.dataset.dock === 'open' && closed;
  menu.dataset.signature = signature;
  menu.dataset.dock = closed ? 'closed' : 'open';
  menu.replaceChildren(...[
    h('div', { class: 'hostp glass', title: state.about.cwd }, h('span', { class: 'dot', style: { '--c': 'var(--live)' } }), h('span', {}, folderName(state.about.cwd)), h('em', {}, `${state.panes.size} pane${state.panes.size === 1 ? '' : 's'}`)),
    h('button', { class: 'searchp glass', onclick: palette }, icon('i-search'), h('span', {}, 'Search sessions and actions'), h('kbd', {}, 'Ctrl Shift K')),
    closed ? h('button', { class: 'mb glass' + (popped ? ' pop' : ''), title: 'Show dock', 'aria-label': 'Show dock', onclick: () => setDock(false) }, icon('i-dock')) : null,
    h('button', { class: 'mb glass', title: 'Night mode', 'aria-label': 'Night mode', onclick: toggleNight }, icon('i-moon')),
    h('button', { class: 'newb', title: 'Ctrl+Shift+N', onclick: () => newPane() }, icon('i-plus'), 'New pane'),
    // The window's own buttons, as the app draws its title bar itself.
    h('div', { class: 'winb' },
      h('button', { title: 'Minimize', 'aria-label': 'Minimize', onclick: () => appWindow.minimize() }, icon('w-min', 'wi')),
      h('button', { title: state.maximized ? 'Restore' : 'Maximize', 'aria-label': state.maximized ? 'Restore' : 'Maximize', onclick: () => appWindow.toggleMaximize() }, icon(state.maximized ? 'w-restore' : 'w-max', 'wi')),
      h('button', { class: 'close', title: 'Close', 'aria-label': 'Close', onclick: () => appWindow.close() }, icon('w-close', 'wi')))].filter(Boolean));
}

/** Keeps the maximize button's look in step with the window. */
async function watchMaximized() {
  const check = async () => {
    const now = await appWindow.isMaximized().catch(() => false);
    if (now !== state.maximized) {
      state.maximized = now;
      document.body.classList.toggle('maximized', now);
      drawMenu();
    }
  };
  await check();
  await appWindow.onResized(check);
}

function drawDock() {
  const apps = [
    ['d-term', 'Workspace', ['#5A6683', '#1E2534'], () => { state.screen = 'workspace'; render(); focusTerminal(); }, state.screen === 'workspace'],
    ['d-new', 'New pane', ['#7DB8FF', '#2C5FE0'], () => newPane()],
    // The tools, after a divider.
    null,
    ['d-sessions', 'Sessions', ['#52E3B0', '#0F9468'], showSessions, state.screen === 'sessions'],
    ['d-branch', 'Branches', ['#FF9DC5', '#D63F7A'], showBranches, state.screen === 'branches'],
    ['d-search', 'Search', ['#AE9FFF', '#6450F0'], palette], ['d-swap', 'Hand off', ['#FFAC7C', '#E9572A'], () => handOffPane(state.panes.get(state.focus))],
    ['d-notes', 'Memory & notes', ['#FFDA6A', '#EC960E'], showMemory, state.screen === 'memory'],
    ['d-settings', 'Settings', ['#AEB6C8', '#56607A'], showSettings, state.screen === 'settings'],
  ];
  $('dock').replaceChildren(...apps.map((app) => {
    if (!app) return h('i', { class: 'dock-sep', 'aria-hidden': 'true' });
    const [name, title, [a, b], action, on] = app;
    return h('button', { class: 'app-i' + (on ? ' on' : ''), style: { '--a': a, '--b': b }, 'aria-label': title, onclick: action }, icon(name, 'dk'), h('span', {}, title));
  }),
    h('button', { class: 'dockx', title: 'Close dock', 'aria-label': 'Close dock', onclick: () => setDock(true) }, icon('i-x')));
}

function drawEmpty() {
  const empty = $('empty');
  const none = state.screen === 'workspace' && ![...state.panes.values()].some((p) => p.mode !== 'hidden');
  empty.hidden = !none;
  if (!none) return;
  const first = !state.accounts.length;
  const signature = `${first}|${state.panes.size}`;
  if (empty.dataset.signature === signature) return;
  empty.dataset.signature = signature;
  empty.replaceChildren(icon('brand-full', 'brand'), h('h2', {}, first ? 'Add your first account' : state.panes.size ? 'Every pane is in the rail' : 'No panes yet'),
    h('p', {}, first ? 'Each account is a separate login for Claude Code, Codex or Pi.' : state.panes.size ? 'Click a preview above to bring one back.' : `Open a pane to start an agent in ${state.about.cwd}.`),
    h('button', { class: 'go', onclick: () => (first ? addAccount() : newPane()) }, icon('i-plus'), first ? 'Add account' : 'New pane'));
}

function render() {
  const all = [...state.panes.values()];
  const full = all.find((p) => p.mode === 'full');
  const tiled = full ? [full] : all.filter((p) => p.mode !== 'hidden');
  const sessions = state.screen === 'sessions';
  const away = state.screen !== 'workspace';
  $('library').hidden = !sessions;
  $('branches').hidden = state.screen !== 'branches';
  $('tree').hidden = state.screen !== 'tree';
  $('editor').hidden = state.screen !== 'editor';
  $('codemap').hidden = state.screen !== 'codemap';
  $('archdocs').hidden = state.screen !== 'archdocs';
  $('rulescreen').hidden = state.screen !== 'rulescreen';
  $('flows').hidden = state.screen !== 'flows';
  $('memory').hidden = state.screen !== 'memory';
  $('settings').hidden = state.screen !== 'settings';
  $('tiles').hidden = away || !tiled.length;
  $('tiles').className = 'tiles n' + Math.max(1, tiled.length);
  for (const pane of all) {
    pane.el.hidden = !tiled.includes(pane);
    pane.el.classList.toggle('focus', pane.key === state.focus);
    pane.el.classList.toggle('first', pane === tiled[0]);
    drawHead(pane);
  }
  drawRail();
  drawSide();
  drawMenu();
  drawEmpty();
  const docked = { workspace: 0, sessions: 2, branches: 3, memory: 6, settings: 7 }[state.screen];
  for (const [i, el] of [...$('dock').querySelectorAll('.app-i')].entries()) el.classList.toggle('on', i === docked);
}

function setDock(closed) {
  document.body.classList.toggle('no-dock', closed);
  stored.set('dockClosed', closed ? '1' : '');
  render();
}

function toggleNight() {
  stored.set('night', document.body.classList.toggle('night') ? '1' : '');
}

/** Puts up wallpaper `id` and keeps the choice for next time. */
function chooseWallpaper(id) {
  setWallpaper(id);
  stored.set('wallpaper', wallpaperNow);
}

function nextWallpaper() {
  const at = WALLPAPERS.findIndex(([key]) => key === wallpaperNow);
  const [id, name] = WALLPAPERS[(at + 1) % WALLPAPERS.length];
  chooseWallpaper(id);
  toast(`Wallpaper: ${name}`);
}

// ------------------------------------------------------------------- start

async function refreshAccounts() {
  const found = await call('accounts');
  if (found) {
    state.accounts = found;
    for (const pane of state.panes.values()) pane.signature = '';
    render();
  }
}

/** How the panes are shown, for the backend: it also saves this as the layout. */
function view() {
  return {
    focus: state.focus,
    windowFocused: document.hasFocus(),
    panes: [...state.panes.values()].filter((p) => !p.dead && !p.starting).map((p) => [p.key, p.mode]),
  };
}

let ticking = false;
let restoring = false;
async function tick() {
  // A half-restored layout must not be saved over the one being restored.
  if (ticking || restoring) return;
  ticking = true;
  try {
    const result = await invoke('tick', { view: view() });
    for (const s of result.panes) {
      const pane = state.panes.get(s.key);
      if (!pane) continue;
      pane.status = s.status;
      pane.limited = s.limited;
      pane.info.sessionId = s.sessionId;
    }
    for (const news of result.news) {
      const pane = [...state.panes.values()].find((p) => p.info.account === news.account);
      toast(`${news.account} hit its usage limit`, news.canHandOff && pane ? { sticky: true, label: 'Hand off', action: () => handOffPane(pane) } : { sticky: true });
      refreshAccounts();
    }
    render();
  } catch { /* the next tick tries again */ } finally {
    ticking = false;
  }
}

async function offerRestore() {
  const saved = await call('saved_layout');
  if (!saved) return;
  const answer = await ask('Restore your panes?', `${saved.age} · ${saved.description}\n\nAgents restart and continue their sessions.`,
    [{ label: 'Discard', value: 'discard' }, { label: 'Not now', value: null }, { label: 'Restore', value: 'yes', primary: true }]);
  if (answer === 'discard') await call('discard_layout', { path: saved.path });
  if (answer !== 'yes') return;
  restoring = true;
  try {
    const plan = await call('restore_plan', { path: saved.path });
    if (!plan) return;
    const opened = [];
    for (const { mode, ...spec } of plan.panes) opened.push(await openPane(spec, { mode }));
    if (opened[plan.focus]) reveal(opened[plan.focus].key);
    if (plan.notes.length) toast(`Not restored: ${plan.notes.join('; ')}`, { bad: true });
  } finally {
    restoring = false;
  }
}

async function start() {
  if (stored.get('night')) document.body.classList.add('night');
  setWallpaper(stored.get('wallpaper') || 'aurora');
  if (stored.get('dockClosed')) document.body.classList.add('no-dock');
  watchMaximized().catch(() => {});
  // xterm measures the font when it opens, so it must be there.
  await Promise.all([document.fonts.load('13px "JetBrains Mono"'), document.fonts.load('bold 13px "JetBrains Mono"')]).catch(() => {});
  await listen('pane-output', ({ payload }) => state.panes.get(payload.key)?.term.write(bytesOf(payload.data)));
  await listen('pane-exit', ({ payload }) => {
    const pane = state.panes.get(payload.key);
    if (!pane) return;
    if (payload.limit) {
      // As on the main screen: the hand-off is offered at once. Declined, the
      // pane closes like any other that exited.
      pane.ended = true;
      pane.limited = true;
      pane.starting = false;
      render();
      handOffPane(pane).then((done) => { if (!done && state.panes.has(pane.key)) closePane(pane); });
      return;
    }
    if (payload.ok) { dropPane(pane); render(); focusTerminal(); return; }
    // Kept on screen, so what went wrong can be read.
    pane.dead = true;
    pane.starting = false;
    pane.screen.append(h('div', { class: 'dead' }, h('span', {}, 'The program ended with an error.'), h('button', { class: 'ghost', onclick: () => closePane(pane) }, 'Close pane')));
    render();
  });
  window.addEventListener('keydown', (e) => {
    const k = e.key.toLowerCase();
    // An option has the focus only while its list is open: Esc is the list's then.
    if (e.key === 'Escape' && e.target.tagName === 'OPTION') return;
    if (e.key === 'Escape' && state.layer) { e.preventDefault(); closeLayer(); }
    else if (e.ctrlKey && e.shiftKey && k === 'k') { e.preventDefault(); palette(); }
    else if (e.ctrlKey && e.shiftKey && k === 'n') { e.preventDefault(); newPane(); }
    else if (e.key === 'F5' && state.screen === 'branches') { e.preventDefault(); loadBranches(true); }
    else if (e.key === 'F5' && state.screen === 'tree') { e.preventDefault(); loadTree(false); }
    else if (e.key === 'F5' && state.screen === 'codemap') { e.preventDefault(); loadMap(); }
    else if (e.key === 'F5' && state.screen === 'archdocs') { e.preventDefault(); loadDocs(); }
    else if (e.key === 'F5' && state.screen === 'rulescreen') { e.preventDefault(); loadRules(); }
    else if (e.key === 'F5' && state.screen === 'flows') { e.preventDefault(); loadFlows(); }
    else if (e.ctrlKey && k === 's' && state.screen === 'editor' && !state.layer) { e.preventDefault(); saveTranscript(false); }
  }, true);
  await appWindow.onCloseRequested(async (event) => {
    event.preventDefault();
    if (!(await mayLeaveText()) || !(await mayLeaveEditor())) return;
    const running = [...state.panes.values()].filter((p) => !p.dead).length;
    if (running) {
      const answer = await ask('Quit Umbr?', `${running} pane${running === 1 ? '' : 's'} will stop. The layout is saved, so you can restore ${running === 1 ? 'it' : 'them'} next time.`,
        [{ label: 'Cancel', value: null }, { label: 'Quit', value: 'quit', primary: true }]);
      if (answer !== 'quit') return;
    }
    await invoke('shut_down', { view: view() }).catch(() => {});
    await appWindow.destroy();
  });
  state.about = (await call('about')) || state.about;
  drawDock();
  render();
  await refreshAccounts();
  await offerRestore();
  setInterval(tick, 1000);
  setInterval(refreshAccounts, 30000);
}

start().catch((error) => toast(`Could not start: ${error}`, { bad: true }));
