'use strict';
// The transcript editor, one row per block of a Claude Code session, and the
// dialog that copies plugins, skills and MCP servers between accounts. The
// editing rules are cpit's own, in the backend. Changes stay in memory until
// Save. Everything shown comes from a transcript: shown as text.

const editing = {
  session: null, token: null, view: null,
  filter: '', shown: null, // places of the rows matching the filter, or all
  at: 0, // the current row's place in the view
  checked: new Set(), // places of the ticked rows
  block: null, // what is in the text box, as loaded
  whole: false, request: 0, filterRequest: 0,
};

const currentRow = () => editing.view?.rows[editing.at];
const textDirty = () => !!editing.block?.editable && !!$('ed-text') && $('ed-text').value !== editing.block.loaded;
const editorDirty = () => !!editing.view?.dirty || textDirty();
const plural = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;

/** A command on the open session; shows what went wrong and gives undefined. */
const editorCall = (command, args = {}) => call(command, { token: editing.token, ...args });

/** Before the text box is reloaded: true when it may be. */
async function mayLeaveBlock() {
  if (!textDirty()) return true;
  const answer = await ask('Keep this edit?', 'The block in the text box has changes that are not applied.',
    [{ label: 'Cancel', value: null }, { label: 'Drop it', value: 'drop' }, { label: 'Apply', value: 'apply', primary: true }]);
  if (answer === 'drop') { $('ed-text').value = editing.block.loaded; return true; }
  return answer === 'apply' ? applyEdit() : false;
}

/** Before the session in the editor is let go: true when it may be. */
async function mayLeaveEditor() {
  if (!editorDirty()) return true;
  const answer = await ask('Save the transcript?', `“${editing.session.title}” has changes in the editor that are not saved.`,
    [{ label: 'Cancel', value: null }, { label: 'Discard', value: 'discard' }, { label: 'Save', value: 'save', primary: true }]);
  if (answer === 'discard') {
    await editorCall('editor_close');
    editing.session = editing.view = editing.block = null;
    return true;
  }
  if (answer !== 'save') return false;
  if (textDirty() && !(await applyEdit())) return false;
  return saveTranscript(true);
}

// ----------------------------------------------------------------- drawing

function drawEditorHead() {
  const view = editing.view;
  $('ed-title').textContent = editing.session?.title || 'Transcript';
  $('ed-sub').textContent = view ? `${plural(view.turns, 'turn')} · ${plural(view.rows.length, 'block')}${view.dirty ? ' · not saved' : ''}` : '';
  $('ed-undo').disabled = !view?.canUndo;
  $('ed-save').disabled = !view?.dirty;
}

async function drawWarning() {
  const s = editing.session;
  const open = [...state.panes.values()].some((p) => !p.dead && p.info.account === s?.account && p.info.sessionId === s?.id);
  $('ed-warn').hidden = !open;
}

function rowsToShow() {
  return editing.shown || (editing.view?.rows.map((_, i) => i) ?? []);
}

function drawRows(reveal) {
  const list = $('ed-list');
  const view = editing.view;
  if (!view) return;
  const shown = rowsToShow();
  if (!shown.length) { list.replaceChildren(h('div', { class: 'ph' }, view.rows.length ? 'No blocks match.' : 'This session has no blocks left.')); return; }
  list.replaceChildren(...shown.map((i) => {
    const row = view.rows[i];
    const tick = h('input', { type: 'checkbox', checked: editing.checked.has(i), 'aria-label': `Select block ${row.label}` });
    tick.addEventListener('click', (e) => {
      e.stopPropagation();
      if (tick.checked) editing.checked.add(i); else editing.checked.delete(i);
      drawBlockActions();
    });
    return h('div', {
      class: `blk k-${row.kind}` + (i === editing.at ? ' sel' : ''), tabindex: 0, role: 'button', 'data-at': i,
      onclick: () => chooseRow(i),
    }, tick, h('em', {}, row.label), h('b', {}, row.who), h('i', {}, row.name || row.kind.replace('tool_', '')), h('span', {}, row.preview));
  }));
  if (reveal) list.querySelector('.blk.sel')?.scrollIntoView({ block: 'nearest' });
}

async function chooseRow(i, focus) {
  if (i === editing.at && editing.block) return;
  if (!(await mayLeaveBlock())) return;
  editing.at = i;
  editing.whole = false;
  const list = $('ed-list');
  list.querySelector('.blk.sel')?.classList.remove('sel');
  const el = list.querySelector(`.blk[data-at="${i}"]`);
  el?.classList.add('sel');
  el?.scrollIntoView({ block: 'nearest' });
  if (focus) el?.focus();
  loadBlock();
}

function drawBlockActions() {
  if (!$('ed-acts')) return;
  const row = currentRow();
  const ticked = editing.checked.size;
  $('ed-apply').disabled = !textDirty();
  $('ed-delete').disabled = !row;
  $('ed-delete').textContent = ticked ? `Delete ${ticked} ticked` : 'Delete block';
  $('ed-cut').disabled = !row;
  $('ed-whole').disabled = !row || row.kind === 'notice';
  $('ed-whole').classList.toggle('on', editing.whole);
}

async function loadBlock() {
  const mine = ++editing.request;
  const row = currentRow();
  editing.block = null;
  const box = $('ed-text');
  box.value = '';
  box.readOnly = true;
  $('ed-what').textContent = row ? `Turn ${row.label} · ${row.who}` : 'No block';
  $('ed-kind').textContent = row ? [row.kind, row.name].filter(Boolean).join(' · ') : '';
  drawBlockActions();
  if (!row) return;
  const block = await editorCall('editor_block', { key: row.key, whole: editing.whole });
  if (mine !== editing.request || !block) return;
  box.value = block.text;
  // As the box holds it, which is how changes are told apart.
  editing.block = { ...block, loaded: box.value };
  box.readOnly = !block.editable;
  box.scrollTop = 0;
  $('ed-kind').textContent += block.json ? ' · JSON' : '';
  drawBlockActions();
}

/** Takes in the session as it is after a change. */
async function showView(view) {
  editing.view = view;
  editing.checked.clear();
  editing.block = null;
  editing.at = Math.min(editing.at, Math.max(0, view.rows.length - 1));
  editing.shown = editing.filter ? (await editorCall('editor_match', { filter: editing.filter })) ?? null : null;
  if (editing.shown && !editing.shown.includes(editing.at)) editing.at = editing.shown.find((i) => i >= editing.at) ?? editing.shown.at(-1) ?? 0;
  drawEditorHead();
  drawRows(true);
  await loadBlock();
}

async function applyFilter(text) {
  const mine = ++editing.filterRequest;
  editing.filter = text.trim();
  const shown = editing.filter ? await editorCall('editor_match', { filter: editing.filter }) : null;
  if (mine !== editing.filterRequest) return;
  editing.shown = shown ?? null;
  // What is hidden is not silently deleted along with what is seen.
  if (editing.shown) for (const i of [...editing.checked]) if (!editing.shown.includes(i)) editing.checked.delete(i);
  drawRows();
  drawBlockActions();
}

// ----------------------------------------------------------------- changes

async function applyEdit() {
  if (!textDirty()) return true;
  const row = currentRow();
  const view = await editorCall('editor_edit', { key: row.key, body: $('ed-text').value, whole: editing.whole });
  if (!view) return false;
  await showView(view);
  return true;
}

async function deleteBlocks() {
  if (!(await mayLeaveBlock()) || !currentRow()) return;
  const places = editing.checked.size ? [...editing.checked] : [editing.at];
  const keys = places.map((i) => editing.view.rows[i].key);
  const info = await editorCall('editor_delete_info', { keys });
  if (!info) return;
  const also = [
    info.paired ? `${plural(info.paired, 'more block')} ${info.paired === 1 ? 'goes' : 'go'} with ${info.selected === 1 ? 'it' : 'them'}, so no tool call is left without its result.` : '',
    info.subagents ? `${plural(info.subagents, 'sub-agent transcript')} will be set aside when you save.` : '',
  ].filter(Boolean).join(' ');
  const answer = await ask(`Delete ${plural(info.selected, 'block')}?`, `${also ? also + '\n\n' : ''}Nothing is written until you save, and Undo brings it back.`,
    [{ label: 'Cancel', value: null }, { label: 'Delete', value: 'yes', primary: true, danger: true }]);
  if (answer !== 'yes') return;
  const view = await editorCall('editor_delete', { keys });
  if (view) showView(view);
}

async function cutAfter() {
  if (!(await mayLeaveBlock()) || !currentRow()) return;
  const turn = currentRow().turn;
  const info = await editorCall('editor_cut_info', { turn });
  if (!info) return;
  const later = info.droppedTurns
    ? `Keeps turns 1–${info.keep} and drops ${plural(info.droppedTurns, 'turn')} with ${plural(info.droppedCalls, 'tool call')}.`
    : 'Nothing comes after this turn.';
  const moved = info.keep !== turn ? ` Turn ${info.keep} is kept too: it holds the result of a tool called by turn ${turn}.` : '';
  const answer = await ask(`End after turn ${turn}`, `${later}${moved}\n\nFork makes a new session that ends here and leaves this one alone. Cut here changes this session, once you save. Files on disk are not touched either way.`,
    [{ label: 'Cancel', value: null }, { label: 'Cut here', value: 'cut', disabled: !info.droppedTurns }, { label: 'Fork', value: 'fork', primary: true }]);
  if (answer === 'cut') {
    const view = await editorCall('editor_cut', { turn });
    if (view) showView(view);
  } else if (answer === 'fork') {
    const id = await editorCall('editor_fork', { turn });
    if (!id) return;
    library.sessions = null;
    const forked = { agent: 'claude', account: editing.session.account, id, title: `Fork: ${editing.session.title}` };
    toast('Forked into a new session', { label: 'Resume it', action: () => resumeSession(forked), sticky: true });
  }
}

async function undoEdit() {
  if (!(await mayLeaveBlock())) return;
  const view = await editorCall('editor_undo');
  if (view) showView(view);
}

/** Saves over the session. `asked` is true when the person already chose to. */
async function saveTranscript(asked) {
  if (textDirty() && !(await applyEdit())) return false;
  const view = editing.view;
  if (!view?.dirty) return true;
  if (!asked) {
    const answer = await ask('Save over this session?',
      `Turns ${view.turnsBefore} → ${view.turns}. Blocks ${view.blocksBefore} → ${view.rows.length}.\n\nA backup of the file as it is now is kept beside it. Close this session anywhere else it is running first.`,
      [{ label: 'Cancel', value: null }, { label: 'Save', value: 'yes', primary: true }]);
    if (answer !== 'yes') return false;
  }
  const saved = await editorCall('editor_save');
  if (!saved) return false;
  toast(`Saved. The old file is kept as ${saved.backup}`);
  library.sessions = null;
  await showView(saved.view);
  return true;
}

// ----------------------------------------------------------------- opening

function buildEditorScreen() {
  const root = $('editor');
  if (root.firstChild) return;
  const filter = h('input', { id: 'ed-filter', spellcheck: false, placeholder: 'Search, or kind:tool_use  name:Bash', 'aria-label': 'Search blocks' });
  let wait = null;
  filter.addEventListener('input', () => { clearTimeout(wait); wait = setTimeout(() => applyFilter(filter.value), 180); });
  const list = h('div', { class: 'blocks', id: 'ed-list' });
  list.addEventListener('keydown', (e) => {
    const shown = rowsToShow();
    const place = shown.indexOf(editing.at);
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const next = shown[place + (e.key === 'ArrowDown' ? 1 : -1)];
      if (next !== undefined) chooseRow(next, true);
    } else if (e.key === ' ' && e.target.matches('.blk')) {
      e.preventDefault();
      e.target.querySelector('input').click();
    } else if (e.key === 'Delete') { e.preventDefault(); deleteBlocks(); }
  });
  const text = h('textarea', { id: 'ed-text', spellcheck: false, readOnly: true, 'aria-label': 'Block text' });
  text.addEventListener('input', drawBlockActions);
  root.append(
    h('article', { class: 'w light' },
      h('div', { class: 'wt' }, h('button', { class: 'ghost', title: 'Back to sessions', onclick: showSessions }, 'Back'), h('b', { id: 'ed-title' }, 'Transcript'), h('small', { id: 'ed-sub' }),
        h('span', { style: { 'margin-left': 'auto' } }), h('button', { class: 'ghost', id: 'ed-undo', onclick: undoEdit }, 'Undo'), h('button', { class: 'go', id: 'ed-save', title: 'Ctrl+S', onclick: () => saveTranscript(false) }, 'Save')),
      h('div', { class: 'ed-warn', id: 'ed-warn', hidden: true }, 'This session is open in a pane. You can fork it, but saving over it is refused until the pane is closed.'),
      h('div', { class: 'field' }, icon('i-search'), filter), list),
    h('article', { class: 'w dark' },
      h('div', { class: 'wt' }, h('b', { id: 'ed-what' }, 'No block'), h('small', { id: 'ed-kind' })),
      text,
      h('div', { class: 'acts', id: 'ed-acts' },
        h('button', { class: 'go', id: 'ed-apply', onclick: applyEdit }, 'Apply edit'),
        h('button', { class: 'ghost', id: 'ed-whole', title: 'Edit the block’s own JSON', onclick: async () => { if (await mayLeaveBlock()) { editing.whole = !editing.whole; loadBlock(); } } }, 'Raw JSON'),
        h('button', { class: 'ghost', id: 'ed-cut', onclick: cutAfter }, 'End here…'),
        h('button', { class: 'ghost', id: 'ed-delete', onclick: deleteBlocks }, 'Delete block'))));
}

/** Opens `session` in the editor. Coming back to the one already open keeps its
 *  unsaved changes. */
async function showEditor(session) {
  const same = editing.session && session.id === editing.session.id && session.account === editing.session.account;
  if (!same && !(await mayLeaveEditor())) return;
  state.screen = 'editor';
  buildEditorScreen();
  render();
  if (same && editorDirty()) { drawWarning(); return; }
  editing.session = session;
  editing.view = editing.block = null;
  editing.filter = '';
  editing.shown = null;
  editing.checked.clear();
  $('ed-filter').value = '';
  $('ed-list').replaceChildren(h('div', { class: 'ph' }, 'Reading the session…'));
  drawEditorHead();
  drawWarning();
  loadBlock();
  const opened = await call('editor_open', { account: session.account, id: session.id });
  if (editing.session !== session) return;
  if (!opened) { $('ed-list').replaceChildren(h('div', { class: 'ph' }, 'This session could not be opened.')); return; }
  editing.token = opened.token;
  // The latest blocks, where editing usually starts.
  editing.at = Math.max(0, opened.view.rows.length - 1);
  await showView(opened.view);
}

// ------------------------------------------------------------------ syncing

async function copyBetweenAccounts(from) {
  const targets = state.accounts.filter((a) => a.agent === 'claude' && a.name !== from);
  if (!targets.length) { toast('Add a second Claude Code account to copy to'); return; }
  const items = await call('sync_items', { account: from });
  if (!items) return;
  const kinds = [['plugins', 'Plugins'], ['skills', 'Skills'], ['mcp', 'MCP servers']];
  const chosen = Object.fromEntries(kinds.map(([key]) => [key, new Set()]));
  const target = h('select', { 'aria-label': 'Copy into' }, ...targets.map((a) => h('option', { value: a.name }, a.name)));
  const go = h('button', { class: 'go', disabled: true, onclick: () => closeLayer(true) }, 'Copy');
  const changed = () => { go.disabled = !kinds.some(([key]) => chosen[key].size); };
  const groups = kinds.map(([key, label]) => {
    const boxes = items[key].map((name) => {
      const box = h('input', { type: 'checkbox' });
      box.addEventListener('change', () => { if (box.checked) chosen[key].add(name); else chosen[key].delete(name); all.checked = chosen[key].size === items[key].length; changed(); });
      return { box, row: h('label', { class: 'checks' }, box, name) };
    });
    const all = h('input', { type: 'checkbox', disabled: !boxes.length });
    all.addEventListener('change', () => { for (const { box } of boxes) { box.checked = all.checked; box.dispatchEvent(new Event('change')); } });
    return h('div', { class: 'group' }, h('label', { class: 'checks head' }, all, `${label} · ${items[key].length || 'none'}`), ...boxes.map((b) => b.row));
  });
  const yes = await new Promise((resolve) => openLayer(h('section', { class: 'navy', role: 'dialog', 'aria-label': 'Copy to another account' },
    h('div', { class: 'sh' }, h('h3', {}, `Copy from ${from}`)),
    h('div', { class: 'form picks' }, h('label', {}, 'Into'), target, ...groups,
      h('p', {}, 'Files and settings with the same name in the other account are replaced. Ticking any plugin copies the whole plugins folder, including its list of installed plugins. MCP settings can hold keys, which are copied too.')),
    h('div', { class: 'sf' }, h('span', { class: 'note' }), h('button', { class: 'ghost', onclick: () => closeLayer(false) }, 'Cancel'), go)), (v) => resolve(v === true)));
  if (!yes) return;
  const to = target.value;
  try {
    await invoke('sync_accounts', { from, to, plugins: [...chosen.plugins], skills: [...chosen.skills], mcp: [...chosen.mcp] });
  } catch (error) {
    toast(error, { bad: true });
    return;
  }
  toast(`Copied into ${to}. Panes you open for it from now on will have it.`);
}
