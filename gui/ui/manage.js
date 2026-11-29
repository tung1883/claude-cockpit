'use strict';
// Changes to what tayson keeps: session actions, the memory editor and settings.
// Anything that cannot be undone asks first.

// ---------------------------------------------------------- session actions

/** A question answered with a line of text: resolves to it, or null. */
function askText(title, text, initial, okLabel, danger) {
  return new Promise((resolve) => {
    const input = h('input', { value: initial, spellcheck: false, 'aria-label': title });
    const ok = h('button', { class: 'go' + (danger ? ' danger' : ''), onclick: () => closeLayer(input.value) }, okLabel);
    input.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); closeLayer(input.value); } });
    openLayer(h('section', { class: 'navy', role: 'dialog', 'aria-label': title },
      h('div', { class: 'sh' }, h('h3', {}, title)),
      h('div', { class: 'body' }, h('p', {}, text)),
      h('div', { class: 'form' }, h('div', { class: 'field' }, input)),
      h('div', { class: 'sf' }, h('span', { class: 'note' }), h('button', { class: 'ghost', onclick: () => closeLayer(null) }, 'Cancel'), ok)), (v) => resolve(v ?? null));
    input.focus();
    input.select();
  });
}

async function reloadSessions(selectId) {
  await loadSessionList();
  if (selectId) library.selected = library.sessions?.find((s) => s.id === selectId) || library.selected;
  if (state.screen === 'sessions') drawLibrary();
  refreshAccounts();
}

/** Rename, clone and delete: Claude Code sessions only. */
function sessionActions(s) {
  if (s.agent !== 'claude') return [];
  const rename = async () => {
    const title = await askText('Rename session', 'A new title for this session. Leave it empty for the automatic one.', s.title, 'Rename');
    if (title === null) return;
    if ((await call('rename_session', { account: s.account, id: s.id, title })) !== undefined) reloadSessions(s.id);
  };
  const clone = async () => {
    const id = await call('clone_session', { account: s.account, id: s.id });
    if (id === undefined) return;
    toast('Cloned into a new, separate session');
    reloadSessions(id);
  };
  const remove = async () => {
    const answer = await ask('Delete this session?', `“${s.title}” and its saved data are removed from ${s.account}. This cannot be undone.`,
      [{ label: 'Cancel', value: null }, { label: 'Delete session', value: 'yes', primary: true, danger: true }]);
    if (answer !== 'yes') return;
    try {
      await invoke('delete_session', { account: s.account, id: s.id });
    } catch (error) {
      toast(error, { bad: true });
      return;
    }
    library.selected = null;
    toast('Session deleted');
    reloadSessions();
  };
  return [h('button', { class: 'ghost', onclick: () => showEditor(s) }, 'Edit transcript'), h('button', { class: 'ghost', onclick: rename }, 'Rename'), h('button', { class: 'ghost', onclick: clone }, 'Clone'), h('button', { class: 'ghost', onclick: remove }, 'Delete')];
}

// ------------------------------------------------------------------- memory

const memory = { account: null, dir: null, files: [], id: null, saved: '', version: null, loaded: null, request: 0 };

const editorEl = () => $('mem-text');
const memoryDirty = () => !!memory.loaded && !!editorEl() && editorEl().value !== memory.saved;

function memoryStatus(note) {
  if (!$('mem-status')) return;
  const dirty = memoryDirty();
  $('mem-status').textContent = note || (dirty ? 'unsaved changes' : '');
  $('mem-save').disabled = !dirty;
  $('mem-reload').disabled = !memory.loaded;
  const side = $('side');
  if (side.dataset.dirty !== String(dirty)) {
    side.dataset.dirty = String(dirty);
    side.dataset.signature = '';
    drawSide();
  }
}

async function saveMemory() {
  if (!memoryDirty()) return true;
  const { account: name, dir, id, version } = memory.loaded;
  const body = editorEl().value;
  try {
    const next = await invoke('write_memory', { account: name, dir, id, body, version });
    memory.loaded.version = next;
    memory.saved = body;
  } catch (error) {
    toast(error, { bad: true });
    return false;
  }
  memoryStatus('saved');
  loadMemoryList();
  return true;
}

/** Before the text in the editor is replaced: true when it may be. */
async function mayLeaveText() {
  if (!memoryDirty()) return true;
  const answer = await ask('Save your changes?', 'The file open in the editor has unsaved changes.',
    [{ label: 'Cancel', value: null }, { label: 'Discard', value: 'discard' }, { label: 'Save', value: 'save', primary: true }]);
  if (answer === 'discard') {
    editorEl().value = memory.saved;
    memoryStatus();
    return true;
  }
  return answer === 'save' ? saveMemory() : false;
}

async function openMemoryFile(id) {
  const mine = ++memory.request;
  const file = memory.files.find((f) => f.id === id);
  memory.id = file ? id : null;
  memory.loaded = null;
  const editor = editorEl();
  editor.value = '';
  editor.disabled = true;
  drawMemoryList();
  $('mem-title').textContent = file ? file.label : 'No file';
  $('mem-path').textContent = file ? file.path : '';
  memoryStatus();
  if (!file) return;
  const target = { account: memory.account, dir: memory.dir, id };
  const opened = await call('read_memory', target);
  if (mine !== memory.request || !opened) return;
  memory.loaded = { ...target, version: opened.version };
  editor.value = opened.text;
  // What the editor holds, which is how changes are told apart (it turns
  // Windows line endings into plain ones).
  memory.saved = editor.value;
  editor.disabled = false;
  memoryStatus(opened.version === 'missing' ? 'not created yet' : '');
}

function drawMemoryList() {
  let group = '';
  const note = { Account: 'every project of this account', Project: 'this repository, all accounts', Memory: 'written by Claude for this project' };
  $('mem-list').replaceChildren(...memory.files.flatMap((f) => {
    const head = f.group !== group ? h('div', { class: 'ph' }, `${(group = f.group)} · ${note[f.group]}`) : null;
    return [head, h('button', { class: 'row' + (f.id === memory.id ? ' sel' : ''), title: f.path, onclick: async () => { if (f.id !== memory.id && (await mayLeaveText())) openMemoryFile(f.id); } },
      icon('i-book'), h('span', { class: 'grow' }, h('b', {}, f.label), h('small', {}, f.exists ? f.path : 'not created yet')))];
  }).filter(Boolean));
}

async function loadMemoryList() {
  if (!memory.account) return;
  const wanted = `${memory.account}|${memory.dir}`;
  const files = await call('memory_files', { account: memory.account, dir: memory.dir });
  if (wanted !== `${memory.account}|${memory.dir}`) return;
  memory.files = files || [];
  drawMemoryList();
}

function memoryChoosers() {
  const accounts = $('mem-account');
  accounts.replaceChildren(...state.accounts.map((a) => h('option', { value: a.name }, a.name)));
  accounts.value = memory.account;
  const dirs = repoChoices();
  if (!dirs.some((d) => samePath(d) === samePath(memory.dir))) dirs.push(memory.dir);
  $('mem-dir').replaceChildren(...dirs.map((d) => h('option', { value: d, title: d }, folderName(d))));
  $('mem-dir').value = dirs.find((d) => samePath(d) === samePath(memory.dir));
}

function buildMemoryScreen() {
  const root = $('memory');
  if (root.firstChild) return;
  const pickAccount = h('select', { id: 'mem-account', 'aria-label': 'Account' });
  const pickDir = h('select', { id: 'mem-dir', 'aria-label': 'Project folder' });
  const switched = async () => {
    if (!(await mayLeaveText())) { memoryChoosers(); return; }
    memory.account = pickAccount.value;
    memory.dir = pickDir.value;
    await loadMemoryList();
    openMemoryFile(memory.files[0]?.id);
  };
  pickAccount.addEventListener('change', switched);
  pickDir.addEventListener('change', switched);
  const editor = h('textarea', { id: 'mem-text', spellcheck: false, 'aria-label': 'File text', disabled: true });
  editor.addEventListener('input', () => memoryStatus());
  editor.addEventListener('keydown', (e) => {
    if (e.ctrlKey && e.key.toLowerCase() === 's') { e.preventDefault(); saveMemory(); }
    else if (e.key === 'Tab' && !e.ctrlKey && !e.shiftKey) { e.preventDefault(); document.execCommand('insertText', false, '  '); }
  });
  root.append(
    h('article', { class: 'w light' }, h('div', { class: 'wt' }, icon('i-book'), h('b', {}, 'Memory & notes')),
      h('div', { class: 'choosers' }, h('label', {}, 'Account', pickAccount), h('label', {}, 'Project', pickDir)),
      h('div', { class: 'list', id: 'mem-list' })),
    h('article', { class: 'w dark' }, h('div', { class: 'wt' }, h('b', { id: 'mem-title' }, 'No file'), h('small', { id: 'mem-path' })),
      editor,
      h('div', { class: 'acts' }, h('button', { class: 'go', id: 'mem-save', onclick: saveMemory, disabled: true }, 'Save'),
        h('button', { class: 'ghost', id: 'mem-reload', onclick: async () => { if (await mayLeaveText()) { await loadMemoryList(); openMemoryFile(memory.id); } } }, 'Reload'),
        h('span', { class: 'info', id: 'mem-status' }))));
}

async function showMemory() {
  if (!state.accounts.length) { addAccount(); return; }
  state.screen = 'memory';
  buildMemoryScreen();
  render();
  const focused = state.panes.get(state.focus);
  // With unsaved text, come back to exactly what was open.
  if (!memoryDirty()) {
    if (!account(memory.account)) memory.account = focused?.info.account && account(focused.info.account) ? focused.info.account : state.accounts[0].name;
    memory.dir = memory.dir || focused?.info.project || state.about.cwd;
  }
  memoryChoosers();
  await loadMemoryList();
  if (!memoryDirty()) openMemoryFile(memory.files.some((f) => f.id === memory.id) ? memory.id : memory.files[0]?.id);
}

// ----------------------------------------------------------------- settings

async function removeAccount(entry) {
  const typed = await askText(`Remove ${entry.name}?`,
    entry.external
      ? `tayson forgets this account. Its folder, ${entry.folder}, is not tayson's and is kept.`
      : `Its login, sessions and settings in ${entry.folder} are deleted. This cannot be undone.\n\nType the account's name to confirm.`,
    '', 'Remove account', true);
  if (typed === null) return;
  try {
    await invoke('remove_account', { name: entry.name, typed: typed.trim() });
  } catch (error) {
    toast(error, { bad: true });
    return;
  }
  toast(`Removed ${entry.name}`);
  if (memory.account === entry.name) { memory.account = null; memory.loaded = null; memory.id = null; }
  library.sessions = null;
  library.selected = null;
  await refreshAccounts();
  showSettings();
}

/** A grid of wallpapers to choose from, the one in use ticked. */
function wallPicks(list) {
  return h('div', { class: 'walls' }, ...list.map(([id, name, hint, , gloss]) => h('button', { class: 'wall-pick' + (id === wallpaperNow ? ' on' : ''), title: hint, 'aria-pressed': String(id === wallpaperNow), onclick: () => { chooseWallpaper(id); showSettings(); } },
    h('span', { class: 'thumb' }, id === 'aurora' ? null : wallpaperDrawing(id, 320, 200)), h('b', {}, name),
    // A Vietnamese name keeps its spelling; in English it gets a gloss.
    gloss && uiLanguage === 'en' ? h('small', {}, gloss) : null)));
}

async function showSettings() {
  state.screen = 'settings';
  render();
  const [mode, folders] = await Promise.all([call('notify_mode'), call('account_folders')]);
  if (state.screen !== 'settings' || !folders) return;
  const toggle = (on, label, hint, action) => h('button', { class: 'setting', role: 'switch', 'aria-checked': String(on), onclick: action },
    h('span', { class: 'grow' }, h('b', {}, label), h('small', {}, hint)), h('i', { class: 'switch' + (on ? ' on' : '') }));
  const notify = mode !== 'off';
  $('settings').replaceChildren(
    h('article', { class: 'w light' }, h('div', { class: 'wt' }, icon('i-gear'), h('b', {}, 'Settings')),
      h('div', { class: 'list' },
        h('div', { class: 'ph' }, 'Shared with tayson'),
        toggle(notify, 'Desktop notifications', 'When an agent finishes, asks you something or hits its limit', async () => { await call('set_notify_mode', { on: !notify }); showSettings(); }),
        h('div', { class: 'ph' }, 'This app'),
        h('div', { class: 'setting' }, h('span', { class: 'grow' }, h('b', {}, 'Language')),
          h('div', { class: 'seg lang' }, ...LANGUAGES.map(([key, label]) => h('button', { class: key === uiLanguage ? 'on' : '', 'aria-pressed': String(key === uiLanguage), 'data-keep': '', onclick: () => { chooseLanguage(key); showSettings(); } }, label)))),
        toggle(document.body.classList.contains('night'), 'Night mode', 'Darker panels, and a darker Aurora', () => { toggleNight(); showSettings(); }),
        h('div', { class: 'ph' }, 'Wallpaper'),
        wallPicks(WALLPAPERS.filter((w) => w[3] !== 'vn')),
        h('div', { class: 'ph' }, 'Việt Nam'),
        h('p', { class: 'walls-note' }, 'The bronze drums of Đông Sơn, the legend of Hồng Bàng, lotus ponds and the rice terraces of the north. These bring the Tây Sơn colours: vermilion and lacquer.'),
        wallPicks(WALLPAPERS.filter((w) => w[3] === 'vn')),
        toggle(!document.body.classList.contains('no-dock'), 'Dock', 'The bar of buttons along the bottom', () => { setDock(!document.body.classList.contains('no-dock')); showSettings(); }),
        h('div', { class: 'ph' }, 'Started in'),
        h('p', { class: 'plain' }, state.about.cwd))),
    h('article', { class: 'w light' }, h('div', { class: 'wt' }, icon('i-user'), h('b', {}, 'Accounts'), h('span', { style: { 'margin-left': 'auto' } }), h('button', { class: 'ghost', onclick: addAccount }, 'Add account')),
      h('div', { class: 'list' }, ...folders.map((entry) => h('div', { class: 'setting' }, avatar(entry.name),
        h('span', { class: 'grow' }, h('b', {}, `${entry.name} · ${entry.agent}`), h('small', { title: entry.folder }, entry.external ? `uses ${entry.folder}` : entry.folder)),
        account(entry.name)?.agent === 'claude' ? h('button', { class: 'ghost', title: 'Copy plugins, skills and MCP servers to another account', onclick: () => copyBetweenAccounts(entry.name) }, 'Copy to…') : null,
        h('button', { class: 'ghost', onclick: () => removeAccount(entry) }, 'Remove'))))));
}
