'use strict';
// The Map screen: the repository's modules and what each refers to, what each
// checkout has changed, and for one module the panes, prompts and rules around
// it. It only reads. Names and paths come from the repository: shown as text.

const VZ_COLOURS = ['#8B7BFF', '#2FCB8E', '#FFB454', '#5AA9E6', '#FF8FB8', '#C9A26B'];
const VZ_LIVE_MS = 8000;

/** What the Map, Docs and Rules screens share: which checkout they look at. */
const viz = { dir: null, checkouts: [] };

const codeMap = { data: null, lens: 'structure', selected: null, checkout: null, stamp: '', request: 0, loading: false, prompts: new Map(), rules: null };

const slashes = (path) => String(path).replace(/[\\/]+/g, '/').replace(/\/$/, '');
const samePlace = (a, b) => slashes(a).toLowerCase() === slashes(b).toLowerCase();
const plural1 = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;

/** The checkout, of those known, that `dir` is inside: the deepest one. */
function checkoutOf(dir) {
  const at = slashes(dir).toLowerCase() + '/';
  return viz.checkouts.filter((c) => at.startsWith(slashes(c.path).toLowerCase() + '/')).sort((a, b) => b.path.length - a.path.length)[0];
}
/** The panes working in a checkout. */
const panesAt = (path) => [...state.panes.values()].filter((p) => !p.dead && checkoutOf(p.info.dir)?.path === path);

function vizFolders() {
  const seen = new Map();
  for (const dir of [...viz.checkouts.map((c) => c.path), ...repoChoices(), viz.dir]) {
    if (dir && !seen.has(slashes(dir).toLowerCase())) seen.set(slashes(dir).toLowerCase(), dir);
  }
  return [...seen.values()];
}

/** A menu of folders; choosing one moves the screen to that checkout. */
function vizPicker(id, reload) {
  const pick = h('select', { id, 'aria-label': 'Repository folder' });
  pick.addEventListener('change', () => { viz.dir = pick.value; reload(); });
  return pick;
}
function fillPicker(id) {
  const pick = $(id);
  const folders = vizFolders();
  pick.replaceChildren(...folders.map((d) => {
    const known = viz.checkouts.find((c) => samePlace(c.path, d));
    return h('option', { value: d, title: d }, known ? `${folderName(d)} · ${known.branch}` : folderName(d));
  }));
  pick.value = folders.find((d) => samePlace(d, viz.dir)) ?? '';
}
function vizStart() {
  viz.dir = viz.dir || state.panes.get(state.focus)?.info.dir || state.about.cwd;
}

// ----------------------------------------------------------------- reading

const mapModules = () => new Map((codeMap.data?.map.modules || []).map((m) => [m.id, m]));

function usedByIndex() {
  const out = new Map(codeMap.data.map.modules.map((m) => [m.id, []]));
  for (const m of codeMap.data.map.modules) for (const to of Object.keys(m.uses)) out.get(to)?.push(m.id);
  return out;
}
/** Every module that refers to `id`, directly or through others. */
function reachingModules(id, usedBy) {
  const seen = new Set();
  const todo = [id];
  while (todo.length) for (const up of usedBy.get(todo.pop()) || []) if (up !== id && !seen.has(up)) { seen.add(up); todo.push(up); }
  return seen;
}

/** The checkouts being shown that changed `id`. */
function changersOf(id) {
  return codeMap.data.changes.checkouts
    .map((c, i) => ({ checkout: c, colour: VZ_COLOURS[i % VZ_COLOURS.length], lines: c.files[id] }))
    .filter((x) => x.lines && (!codeMap.checkout || x.checkout.path === codeMap.checkout));
}

const qualified = (id) => {
  const mine = mapModules().get(id);
  const twins = codeMap.data.map.modules.filter((m) => m.name === mine?.name);
  return twins.length > 1 ? `${id.split('/').slice(-3, -1).join('/')}/${mine.name}` : mine?.name ?? id;
};

async function loadMap() {
  const mine = ++codeMap.request;
  codeMap.loading = true;
  const dir = viz.dir;
  if (!codeMap.data) $('cm-body').replaceChildren(h('div', { class: 'ph' }, 'Reading the code…'));
  $('cm-refresh').disabled = true;
  const data = await call('map_scan', { dir });
  if (mine !== codeMap.request) return;
  codeMap.loading = false;
  $('cm-refresh').disabled = false;
  if (!data) {
    codeMap.data = null;
    $('cm-body').replaceChildren(h('div', { class: 'ph' }, 'This folder could not be mapped. Choose a folder inside a git repository.'));
    $('cm-side').replaceChildren();
    fillPicker('cm-folder');
    return;
  }
  // Another repository drops what was chosen; the first reading keeps it.
  const otherRepo = !!codeMap.data && codeMap.data.map.root !== data.map.root;
  codeMap.data = data;
  codeMap.stamp = JSON.stringify(data.changes);
  viz.checkouts = data.changes.checkouts;
  if (otherRepo) { codeMap.selected = null; codeMap.checkout = null; codeMap.prompts.clear(); }
  if (codeMap.selected && !mapModules().has(codeMap.selected)) codeMap.selected = null;
  codeMap.rules = await invoke('rules_report', { dir }).catch(() => null);
  if (mine !== codeMap.request) return;
  fillPicker('cm-folder');
  buildModules();
  drawCodeMap();
}

/** Rereads the code when any checkout's changes differ. */
async function checkMap() {
  if (state.screen !== 'codemap' || !codeMap.data || codeMap.loading || state.layer || document.hidden) return;
  const changes = await invoke('map_changes', { dir: viz.dir }).catch(() => null);
  if (changes && JSON.stringify(changes) !== codeMap.stamp && !codeMap.loading) loadMap();
}

// ----------------------------------------------------------------- drawing

function buildModules() {
  const { map } = codeMap.data;
  const largest = Math.max(1, ...map.modules.map((m) => m.lines));
  const areas = map.areas.map((area) => {
    const here = map.modules.filter((m) => m.area === area).sort((a, b) => b.lines - a.lines);
    const head = h('h3', { draggable: 'true', title: 'Drag to put this area elsewhere' }, h('span', {}, area), h('span', {}, `${(here.reduce((n, m) => n + m.lines, 0) / 1000).toFixed(1)}k lines`));
    head.addEventListener('dragstart', (e) => { e.dataTransfer.setData('text/x-cockpit-area', area); e.dataTransfer.effectAllowed = 'move'; codeMap.dragged = area; });
    head.addEventListener('dragend', () => { codeMap.dragged = null; document.querySelectorAll('.vz-area.drop').forEach((a) => a.classList.remove('drop')); });
    const card = h('div', { class: 'vz-area', 'data-area': area }, head,
      h('div', { class: 'vz-mods' }, ...here.map((m) => h('button', {
        class: 'vz-mod', 'data-id': m.id, title: `${m.id} · ${m.lines} lines`,
        onclick: (e) => { e.stopPropagation(); selectModule(codeMap.selected === m.id ? null : m.id); },
      }, qualified(m.id), h('span', { class: 'size', style: { '--w': `${Math.max(6, Math.sqrt(m.lines / largest) * 100)}%` } })))));
    card.addEventListener('dragover', (e) => { if (codeMap.dragged && codeMap.dragged !== area) { e.preventDefault(); card.classList.add('drop'); } });
    card.addEventListener('dragleave', () => card.classList.remove('drop'));
    card.addEventListener('drop', (e) => {
      e.preventDefault();
      card.classList.remove('drop');
      const moved = codeMap.dragged;
      if (!moved || moved === area) return;
      const order = map.areas.filter((a) => a !== moved);
      order.splice(order.indexOf(area), 0, moved);
      saveAreaOrder(order);
    });
    return card;
  });
  const board = svgEl('svg', { id: 'cm-wires' });
  const holder = h('div', { class: 'vz-areas', id: 'cm-areas' }, ...areas);
  holder.append(board);
  $('cm-body').replaceChildren(holder);
}

/** Keeps the order of the areas in .cockpit/map.json; none goes back to the
 *  usual one. */
async function saveAreaOrder(order) {
  if ((await call('map_order', { dir: viz.dir, order })) === undefined) return;
  toast(order.length ? 'Order kept in .cockpit/map.json' : 'Areas back in their usual order');
  loadMap();
}

function selectModule(id) {
  codeMap.selected = id;
  drawCodeMap();
  if (id) document.querySelector(`.vz-mod[data-id="${CSS.escape(id)}"]`)?.scrollIntoView({ block: 'nearest' });
}

function drawWires() {
  const board = $('cm-wires');
  if (!board) return;
  board.replaceChildren();
  const holder = $('cm-areas');
  board.setAttribute('width', holder.scrollWidth);
  board.setAttribute('height', holder.scrollHeight);
  if (!codeMap.selected) return;
  const origin = holder.getBoundingClientRect();
  const middle = (id) => {
    const el = holder.querySelector(`.vz-mod[data-id="${CSS.escape(id)}"]`);
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return [r.left + r.width / 2 - origin.left, r.top + r.height / 2 - origin.top];
  };
  const wire = (from, to, kind) => {
    const a = middle(from);
    const b = middle(to);
    if (!a || !b) return;
    const bend = Math.max(30, Math.abs(b[0] - a[0]) / 2) * (b[0] >= a[0] ? 1 : -1);
    board.append(svgEl('path', { d: `M${a[0]} ${a[1]} C${a[0] + bend} ${a[1]} ${b[0] - bend} ${b[1]} ${b[0]} ${b[1]}`, class: kind }));
  };
  for (const to of Object.keys(mapModules().get(codeMap.selected).uses)) wire(codeMap.selected, to, 'out');
  for (const from of usedByIndex().get(codeMap.selected)) wire(from, codeMap.selected, 'in');
}

const LENSES = [['structure', 'Structure'], ['changes', 'Changes'], ['loops', 'Loops']];

function drawCodeMap() {
  const data = codeMap.data;
  if (!data) return;
  const { map } = data;
  $('cm-lens').replaceChildren(...LENSES.map(([key, name]) => h('button', { class: codeMap.lens === key ? 'on' : '', onclick: () => { codeMap.lens = key; drawCodeMap(); } }, name)));
  $('cm-sub').textContent = `${plural1(map.modules.length, 'module')}${map.skipped.length ? ` · ${map.skipped.length} left out` : ''}`;
  const usedBy = usedByIndex();
  const sel = codeMap.selected && mapModules().get(codeMap.selected);
  const reach = sel ? reachingModules(sel.id, usedBy) : new Set();
  const loopOf = new Map(map.loops.flatMap((group, i) => group.map((id) => [id, i])));
  let largest = 1;
  for (const m of map.modules) for (const x of changersOf(m.id)) largest = Math.max(largest, x.lines[0] + x.lines[1]);
  for (const el of $('cm-areas').querySelectorAll('.vz-mod')) {
    const id = el.dataset.id;
    el.className = 'vz-mod';
    el.querySelector('.dots')?.remove();
    el.style.removeProperty('--heat');
    let quiet = false;
    if (codeMap.lens === 'changes') {
      const changers = changersOf(id);
      if (changers.length) {
        el.classList.add('chg');
        const lines = Math.max(...changers.map((x) => x.lines[0] + x.lines[1]));
        el.style.setProperty('--heat', `${Math.round(16 + 50 * Math.sqrt(lines / largest))}%`);
        el.append(h('span', { class: 'dots' }, ...changers.map((x) => h('i', { style: { '--c': x.colour }, title: x.checkout.branch }))));
        if (changers.length > 1) el.classList.add('clash');
      } else quiet = true;
    } else if (codeMap.lens === 'loops') {
      if (loopOf.has(id)) el.classList.add(`loop${Math.min(loopOf.get(id), 1)}`);
      else quiet = true;
    }
    if (sel) {
      const out = id in sel.uses;
      const into = usedBy.get(sel.id).includes(id);
      el.classList.add(id === sel.id ? 'sel' : out && into ? 'both' : out ? 'out' : into ? 'in' : reach.has(id) ? 'reach' : 'faded');
    } else if (quiet) el.classList.add('faded');
  }
  $('cm-note').replaceChildren(...(sel
    ? [h('i', { style: { '--c': '#8B7BFF' } }), 'it refers to', h('i', { style: { '--c': '#ffb454' } }), 'refers to it', h('i', { style: { '--c': '#5aa9e6' } }), 'reaches it through others']
    : codeMap.lens === 'changes' ? [`A dot for each checkout that changed the module since leaving ${data.changes.base}, committed or not. Red ring: more than one.`]
      : codeMap.lens === 'loops' ? ['A loop: each module in it reaches every other through references.']
        : ['Read from the code without running it. Click a module to see its references.']));
  drawWires();
  drawMapDetail(usedBy, reach);
}

const chipFor = (id, extra) => h('button', { class: 'vz-chip', title: id, onclick: () => selectModule(id) }, qualified(id), extra !== undefined ? h('em', {}, String(extra)) : null);
const stat = (value, name) => h('div', {}, h('b', {}, String(value)), h('span', {}, name));
const paneButton = (p) => h('button', { class: 'vz-chip', onclick: () => reveal(p.key) }, `${p.title} · ${p.info.account}`);

// ------------------------------------------------- prompts that edited a file

/** Whether a path a transcript recorded is module `id` in one of the checkouts. */
function isModuleFile(recorded, id) {
  const path = slashes(recorded).toLowerCase();
  const tail = id.toLowerCase();
  if (path === tail) return true;
  return viz.checkouts.some((c) => path === `${slashes(c.path).toLowerCase()}/${tail}`);
}

/** Prompts, in the sessions given, whose edit tools changed module `id`. */
async function promptsFor(id, sessions) {
  const found = [];
  for (const s of sessions) {
    const tree = await invoke('prompt_tree', { account: s.account, id: s.id }).catch(() => null);
    for (const node of tree?.nodes || []) {
      if (node.files.some((f) => isModuleFile(f.path, id))) found.push({ session: s, label: node.label, time: node.time });
    }
  }
  return found.sort((a, b) => b.time.localeCompare(a.time)).slice(0, 12);
}

const paneSessions = () => [...state.panes.values()]
  .filter((p) => p.info.sessionId && checkoutOf(p.info.dir))
  .map((p) => ({ account: p.info.account, id: p.info.sessionId, title: p.title, agent: account(p.info.account)?.agent || 'claude' }));

async function recentSessions() {
  const all = (await call('all_sessions')) || [];
  const inRepo = [];
  for (const s of all) {
    if (inRepo.length >= 8) break;
    const dir = await invoke('session_dir', { account: s.account, id: s.id }).catch(() => null);
    if (dir && checkoutOf(dir)) inRepo.push(s);
  }
  return inRepo;
}

function promptSection(id) {
  const box = h('div', { class: 'vz-prompts' });
  const show = (found, where) => box.replaceChildren(
    ...(found.length ? found.map((p) => h('button', { class: 'vz-prompt', onclick: () => showTree(p.session) }, h('b', {}, p.label), h('small', {}, `${p.session.account} · ${p.session.title}`))) : [h('p', { class: 'muted' }, `No recorded edit to this file in ${where}.`)]),
    h('button', { class: 'ghost', onclick: () => look('recent') }, 'Look in recent sessions too'),
    h('p', { class: 'muted' }, 'Only edits made with an edit tool are recorded, not ones by shell commands or sub-agents.'));
  const look = async (which) => {
    box.replaceChildren(h('p', { class: 'muted' }, 'Reading sessions…'));
    const sessions = which === 'recent' ? await recentSessions() : paneSessions();
    const found = await promptsFor(id, sessions);
    codeMap.prompts.set(id, { found, which });
    if (codeMap.selected === id && box.isConnected) show(found, which === 'recent' ? 'the 8 newest sessions of this repository' : 'the open panes’ sessions');
  };
  const kept = codeMap.prompts.get(id);
  if (kept) show(kept.found, kept.which === 'recent' ? 'the 8 newest sessions of this repository' : 'the open panes’ sessions');
  else look('panes');
  return box;
}

// ----------------------------------------------------------------- the side

function drawMapDetail(usedBy, reach) {
  const side = $('cm-side');
  const { map, changes } = codeMap.data;
  const sel = codeMap.selected && mapModules().get(codeMap.selected);
  const put = (...kids) => side.replaceChildren(...kids.filter(Boolean));
  if (sel) {
    $('cm-side-title').textContent = 'Module';
    const uses = Object.entries(sel.uses).sort((a, b) => b[1] - a[1]);
    const by = usedBy.get(sel.id).map((id) => [id, mapModules().get(id).uses[sel.id]]).sort((a, b) => b[1] - a[1]);
    const changers = changersOf(sel.id);
    const rules = (codeMap.rules?.rules || []).filter((r) => r.links.some((l) => l.path === sel.id));
    put(h('h2', {}, qualified(sel.id)), h('p', { class: 'muted' }, `${sel.id} · ${sel.area}`),
      h('div', { class: 'vz-stats' }, stat(sel.lines.toLocaleString(), 'lines'), stat(uses.length, 'refers to'), stat(by.length, 'referred to by')),
      rules.length ? h('h4', {}, 'Rules about it') : null,
      ...rules.map((r) => h('button', { class: 'vz-prompt', onclick: () => showRules(r.id) }, h('b', {}, r.text), h('small', {}, r.attention ? 'needs attention' : 'nothing to review'))),
      changers.length ? h('h4', {}, 'Changed in') : null,
      ...changers.map((x) => h('div', { class: 'vz-line' }, h('i', { style: { '--c': x.colour } }), h('span', { class: 'grow' }, `${x.checkout.branch} · +${x.lines[0]} −${x.lines[1]}`), ...panesAt(x.checkout.path).map(paneButton))),
      h('h4', {}, 'Prompts that recorded edits to it'), promptSection(sel.id),
      uses.length ? h('h4', {}, 'Refers to') : null, h('div', { class: 'vz-chips' }, ...uses.map(([id, n]) => chipFor(id, n))),
      by.length ? h('h4', {}, 'Referred to by') : null, h('div', { class: 'vz-chips' }, ...by.map(([id, n]) => chipFor(id, n))),
      h('div', { class: 'vz-callout' }, `${reach.size} of ${map.modules.length - 1} other modules reach this one through references. That is where to look after changing it, not proof that they are affected.`),
      sel.types.length ? h('h4', {}, 'Types') : null,
      sel.types.length ? h('p', { class: 'muted' }, sel.types.map((t) => `${t.public ? '' : 'private '}${t.kind} ${t.name}`).join(' · ')) : null);
    return;
  }
  if (codeMap.lens === 'changes') {
    $('cm-side-title').textContent = 'Changes';
    const touched = new Map();
    for (const c of changes.checkouts) for (const file of Object.keys(c.files)) if (mapModules().has(file)) touched.set(file, [...(touched.get(file) || []), c.branch]);
    const clashes = [...touched].filter(([, branches]) => branches.length > 1);
    put(h('p', { class: 'muted' }, `Compared with ${changes.base}. Click a checkout to show only its changes.`),
      ...changes.checkouts.map((c, i) => {
        const inMap = Object.keys(c.files).filter((f) => mapModules().has(f));
        const panes = panesAt(c.path);
        return h('div', { class: 'vz-checkout' + (codeMap.checkout === c.path ? ' sel' : '') },
          h('button', { class: 'vz-line', title: c.path, onclick: () => { codeMap.checkout = codeMap.checkout === c.path ? null : c.path; drawCodeMap(); } },
            h('i', { style: { '--c': VZ_COLOURS[i % VZ_COLOURS.length] } }), h('span', { class: 'grow' }, h('b', {}, c.branch)), h('small', {}, `${plural1(inMap.length, 'module')} · ${plural1(Object.keys(c.files).length, 'file')}`)),
          panes.length ? h('div', { class: 'vz-chips' }, ...panes.map(paneButton)) : h('p', { class: 'muted' }, 'no pane here'));
      }),
      clashes.length ? h('div', { class: 'vz-callout red' }, `${plural1(clashes.length, 'module')} changed in more than one checkout.`) : null,
      clashes.length ? h('div', { class: 'vz-chips' }, ...clashes.map(([id]) => chipFor(id))) : null);
    return;
  }
  if (codeMap.lens === 'loops') {
    $('cm-side-title').textContent = 'Loops';
    put(...(map.loops.length ? map.loops.flatMap((group, i) => [
      h('div', { class: 'vz-callout' + (i ? '' : ' red') }, `${group.length} modules reach each other through references.`),
      h('div', { class: 'vz-chips' }, ...group.map((id) => chipFor(id))),
    ]) : [h('p', {}, 'No module reaches itself through others.')]),
      h('p', { class: 'muted' }, 'A loop is not a bug by itself. It does mean none of its modules can become a separate library without the others, unless a reference is removed.'));
    return;
  }
  $('cm-side-title').textContent = 'This repository';
  const edges = map.modules.reduce((n, m) => n + Object.keys(m.uses).length, 0);
  const most = [...usedBy].filter(([, list]) => list.length).sort((a, b) => b[1].length - a[1].length).slice(0, 8);
  put(h('p', { class: 'muted', title: map.root }, map.root),
    h('div', { class: 'vz-stats' }, stat(map.modules.length, 'modules'), stat(edges, 'references'), stat(`${(map.modules.reduce((n, m) => n + m.lines, 0) / 1000).toFixed(1)}k`, 'lines')),
    most.length ? h('h4', {}, 'Most referred to') : null, h('div', { class: 'vz-chips' }, ...most.map(([id, list]) => chipFor(id, list.length))),
    h('h4', {}, 'Largest'), h('div', { class: 'vz-chips' }, ...[...map.modules].sort((a, b) => b.lines - a.lines).slice(0, 6).map((m) => chipFor(m.id, `${m.lines} lines`))),
    h('p', { class: 'muted' }, 'Drag an area by its name to put it elsewhere; the order is kept in .cockpit/map.json.'),
    map.areas_ordered ? h('button', { class: 'ghost', onclick: () => saveAreaOrder([]) }, 'Usual order of areas') : null,
    h('p', { class: 'muted' }, map.areas_chosen ? 'Areas come from .cockpit/map.json in the repository.' : 'Areas are folders. To group modules your way, add .cockpit/map.json: {"areas":[{"name":"…","paths":["src/x/"]}]}'),
    h('p', { class: 'muted' }, 'Rust, Python, Java, Go, C, C++ and Zig are parsed; their tests are left out. JavaScript and TypeScript are matched by text, which is rougher. Other languages are not shown. Calls through traits, interfaces or values, and what is decided while the code runs, are not seen.'),
    map.skipped.length ? h('div', { class: 'vz-callout red' }, `Left out:\n${map.skipped.slice(0, 12).join('\n')}`) : null);
}

function buildMapScreen() {
  const root = $('codemap');
  if (root.firstChild) return;
  const body = h('div', { class: 'vz-body', id: 'cm-body' });
  body.addEventListener('click', () => { if (codeMap.selected) selectModule(null); });
  root.append(
    h('article', { class: 'w dark' },
      h('div', { class: 'wt' }, icon('i-map'), h('b', {}, 'Map'), h('small', { id: 'cm-sub' }), h('span', { style: { 'margin-left': 'auto' } }),
        h('div', { class: 'seg', id: 'cm-lens' }), vizPicker('cm-folder', loadMap), h('button', { class: 'ghost', id: 'cm-refresh', title: 'F5', onclick: loadMap }, 'Refresh')),
      body, h('div', { class: 'vz-note', id: 'cm-note' })),
    h('article', { class: 'w light' }, h('div', { class: 'wt' }, h('b', { id: 'cm-side-title' }, 'This repository')), h('div', { class: 'vz-side', id: 'cm-side' })));
  setInterval(checkMap, VZ_LIVE_MS);
  new ResizeObserver(() => { if (state.screen === 'codemap') drawWires(); }).observe(body);
}

async function showMap(moduleId) {
  state.screen = 'codemap';
  buildMapScreen();
  vizStart();
  render();
  if (typeof moduleId === 'string') codeMap.selected = moduleId;
  await loadMap();
}
