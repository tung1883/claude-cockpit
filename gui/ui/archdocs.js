'use strict';
// The Docs screen: the architecture pages in docs/architecture, which of them
// no longer match the code, what an update would change, and the diagrams drawn
// here. Pages are written only when asked, and only as they were shown.

const docScreen = { plan: null, map: null, selected: null, view: 'diagrams', request: 0 };

const PAGE_STATUS = {
  current: ['up to date', 'good'], outdated: ['out of date', 'warn'], missing: ['not written', 'dim'],
  orphan: ['no longer applies', 'warn'], broken: ['markers damaged', 'bad'],
};
const pageName = (page) => page.path.replace(/^docs\/architecture\//, '');
const writable = (page) => (page.status === 'missing' || page.status === 'outdated') && page.proposed !== null;
const docPage = () => docScreen.plan?.pages.find((p) => p.path === docScreen.selected);

async function loadDocs() {
  const mine = ++docScreen.request;
  const dir = viz.dir;
  $('ad-list').replaceChildren(h('div', { class: 'ph' }, 'Reading the code…'));
  $('ad-update').disabled = true;
  const [plan, mapped] = await Promise.all([call('docs_plan', { dir }), call('map_scan', { dir })]);
  if (mine !== docScreen.request) return;
  docScreen.plan = plan || null;
  docScreen.map = mapped?.map || null;
  if (mapped) viz.checkouts = mapped.changes.checkouts;
  fillPicker('ad-folder');
  if (!plan) {
    $('ad-list').replaceChildren(h('div', { class: 'ph' }, 'This folder has no pages to show. Choose a folder inside a git repository.'));
    $('ad-body').replaceChildren();
    return;
  }
  if (!docPage()) docScreen.selected = (plan.pages.find((p) => p.status !== 'current') || plan.pages[0])?.path;
  drawDocsScreen();
}

function drawDocsScreen() {
  const pages = docScreen.plan.pages;
  const stale = pages.filter(writable);
  $('ad-sub').textContent = stale.length ? `${plural1(stale.length, 'page')} to update` : pages.some((p) => p.status !== 'current') ? 'some pages need you' : 'all up to date';
  $('ad-update').disabled = !stale.length;
  $('ad-list').replaceChildren(...pages.map((page) => {
    const [text, tone] = PAGE_STATUS[page.status];
    return h('button', { class: 'row' + (page.path === docScreen.selected ? ' sel' : ''), onclick: () => { docScreen.selected = page.path; drawDocsScreen(); } },
      h('span', { class: 'grow' }, h('b', {}, pageName(page))), h('i', { class: 'ev ' + tone }, text));
  }));
  drawDocPage();
}

/** What changes from `before` to `after`, line by line: a longest common
 *  subsequence, which for pages of a few thousand lines is quick enough. */
function lineDiff(before, after) {
  const a = before.split('\n');
  const b = after.split('\n');
  if (a.length * b.length > 4000000) return b.map((text) => [' ', text]);
  const table = Array.from({ length: a.length + 1 }, () => new Uint16Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) table[i][j] = a[i] === b[j] ? table[i + 1][j + 1] + 1 : Math.max(table[i + 1][j], table[i][j + 1]);
  const out = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) { out.push([' ', a[i]]); i++; j++; }
    else if (j < b.length && (i >= a.length || table[i][j + 1] >= table[i + 1][j])) { out.push(['+', b[j]]); j++; }
    else { out.push(['-', a[i]]); i++; }
  }
  return out;
}

function drawDocPage() {
  const page = docPage();
  const body = $('ad-body');
  if (!page) { body.replaceChildren(); return; }
  $('ad-title').textContent = pageName(page);
  $('ad-view').replaceChildren(...[['diagrams', 'Diagrams'], ['markdown', 'Markdown']].map(([key, name]) => h('button', { class: docScreen.view === key ? 'on' : '', onclick: () => { docScreen.view = key; drawDocPage(); } }, name)));
  $('ad-one').disabled = !writable(page);
  $('ad-why').textContent = page.status === 'current' || page.status === 'missing' ? '' : page.why.join(' · ');
  if (docScreen.view === 'markdown') {
    const text = page.proposed ?? page.current ?? '';
    const lines = page.status === 'outdated' ? lineDiff(page.current || '', page.proposed || '') : text.split('\n').map((line) => [' ', line]);
    body.replaceChildren(h('div', { class: 'code vz-md' }, ...lines.slice(0, 4000).map(([mark, line]) => h('div', { class: mark === '+' ? 'add' : mark === '-' ? 'del' : '' }, `${mark} ${line}`))));
  } else {
    const drawn = pageDiagrams(page);
    body.replaceChildren(h('div', { class: 'vz-diagrams' }, ...(drawn.length ? drawn : [h('p', { class: 'muted' }, 'This page has no diagram. See its text under Markdown.')])));
  }
  body.scrollTop = 0;
}

/** The diagrams of the page as it would be, drawn from the same code data. */
function pageDiagrams(page) {
  const map = docScreen.map;
  if (!map) return [];
  const section = (title, drawing) => h('section', {}, h('h5', {}, title), h('div', { class: 'vz-scroll' }, drawing));
  return (page.diagrams || []).map((d) => {
    if (d.kind === 'packages') return section('Areas and the references between them', packageDrawing(map));
    const types = d.types.map(([module, name]) => map.modules.find((m) => m.id === module)?.types.find((t) => t.name === name)).filter(Boolean);
    return section(d.title, classDrawing(types));
  });
}

async function writePages(pages) {
  if (!pages.length) return;
  const names = pages.map((p) => p.path);
  const answer = await ask(`Write ${plural1(pages.length, 'page')}?`,
    `In ${docScreen.plan.root}\n\n${names.slice(0, 14).join('\n')}${names.length > 14 ? `\nand ${names.length - 14} more` : ''}\n\nOnly the parts between cockpit’s markers are replaced. Your own text is kept.`,
    [{ label: 'Cancel', value: null }, { label: 'Write', value: 'yes', primary: true }]);
  if (answer !== 'yes') return;
  const written = await call('docs_write', { dir: viz.dir, seen: pages.map((p) => ({ path: p.path, proposed: p.proposed })) });
  if (written) toast(`Wrote ${plural1(written.length, 'page')}. Look them over before committing.`);
  loadDocs();
}

// ----------------------------------------------------------------- diagrams

const dText = (x, y, value, cls, anchor) => { const el = svgEl('text', { x, y, ...(cls ? { class: cls } : {}), ...(anchor ? { 'text-anchor': anchor } : {}) }); el.textContent = value; return el; };
const dRect = (x, y, width, height, cls = 'box', rx = 8) => svgEl('rect', { x, y, width, height, rx, class: cls });
let drawingCount = 0;
function dSheet(width, height) {
  const id = `vzhead${++drawingCount}`;
  const board = svgEl('svg', { class: 'vz-uml', width, height, viewBox: `0 0 ${width} ${height}` });
  const marker = svgEl('marker', { id, viewBox: '0 0 10 10', refX: 9, refY: 5, markerWidth: 9, markerHeight: 9, orient: 'auto' });
  marker.append(svgEl('path', { d: 'M1 1L9 5L1 9', class: 'head' }));
  const defs = svgEl('defs', {});
  defs.append(marker);
  board.append(defs);
  return { board, arrow: `url(#${id})` };
}
const dLabel = (x, y, value) => { const g = svgEl('g', {}); const w = value.length * 6 + 8; g.append(dRect(x - w / 2, y - 8, w, 15, 'back', 4), dText(x, y + 3, value, 'lbl', 'middle')); return g; };

/** Where a line from the middle of a box towards a point leaves the box. */
function boxEdge([x, y, w, ht], tx, ty) {
  const cx = x + w / 2;
  const cy = y + ht / 2;
  const k = 1 / Math.max(Math.abs(tx - cx) / (w / 2), Math.abs(ty - cy) / (ht / 2), 1e-9);
  return [cx + (tx - cx) * k, cy + (ty - cy) * k];
}

/** The areas round an oval, where a straight arrow never crosses a third box. */
function packageDrawing(map) {
  const areaOf = new Map(map.modules.map((m) => [m.id, m.area]));
  const sums = new Map();
  for (const m of map.modules) for (const [to, n] of Object.entries(m.uses)) {
    const other = areaOf.get(to);
    if (other && other !== m.area) sums.set(`${m.area}\n${other}`, (sums.get(`${m.area}\n${other}`) || 0) + n);
  }
  const links = [...sums].map(([key, n]) => [...key.split('\n'), n]).sort((a, b) => b[2] - a[2]).slice(0, 20);
  const count = map.areas.length;
  const rx = Math.max(260, count * 44);
  const ry = Math.max(150, count * 28);
  const W = 180;
  const H = 52;
  const place = new Map(map.areas.map((area, i) => {
    const angle = (i / count) * 2 * Math.PI - Math.PI / 2;
    return [area, [rx + 10 + rx * Math.cos(angle), ry + 24 + ry * Math.sin(angle)]];
  }));
  const { board, arrow } = dSheet(rx * 2 + W + 20, ry * 2 + H + 48);
  board.classList.add('vz-packages');
  const box = (area) => [...place.get(area), W, H];
  const labels = [];
  for (const [from, to, n] of links) {
    const a = box(from);
    const b = box(to);
    const [x1, y1] = boxEdge(a, b[0] + W / 2, b[1] + H / 2);
    const [x2, y2] = boxEdge(b, a[0] + W / 2, a[1] + H / 2);
    const length = Math.hypot(x2 - x1, y2 - y1) || 1;
    // Both directions between a pair, side by side.
    const ox = (-(y2 - y1) / length) * 6;
    const oy = ((x2 - x1) / length) * 6;
    board.append(svgEl('path', { d: `M${x1 + ox} ${y1 + oy} L${x2 + ox} ${y2 + oy}`, class: 'edge dash', 'marker-end': arrow }));
    labels.push(dLabel(x1 + (x2 - x1) * 0.36 + ox, y1 + (y2 - y1) * 0.36 + oy, String(n)));
  }
  for (const area of map.areas) {
    const [x, y] = place.get(area);
    board.append(dRect(x, y - 11, 64, 13, 'box cap', 4), dRect(x, y, W, H), dText(x + W / 2, y + 23, area.length > 26 ? `${area.slice(0, 25)}…` : area, 'title', 'middle'),
      dText(x + W / 2, y + 40, plural1(map.modules.filter((m) => m.area === area).length, 'module'), 'stereo', 'middle'));
  }
  board.append(...labels);
  return board;
}

function classDrawing(types) {
  const links = [];
  for (const t of types) for (const field of t.fields) for (const other of types) {
    if (other !== t && field.mentions.includes(other.name) && !links.some((l) => l.from === t && l.to === other && l.field === field.name)) {
      links.push({ from: t, to: other, field: field.name, many: /\b(Vec|HashMap|BTreeMap|HashSet|BTreeSet|VecDeque|List|Map|Set|Collection|Iterable)<|\b(list|List|dict|Dict|set|Set|Sequence)\[|\[\]|^\[/.test(field.ty), maybe: /\bOption(al)?[<[]|\|\s*None|None\s*\|/.test(field.ty) });
    }
  }
  // A type sits one column right of whatever holds it.
  const depth = new Map(types.map((t) => [t, 0]));
  for (let round = 0; round < types.length; round++) for (const l of links) if (depth.get(l.to) <= depth.get(l.from)) depth.set(l.to, Math.min(3, depth.get(l.from) + 1));
  const W = 216;
  const GAP = 90;
  const columns = [];
  for (const t of types) (columns[depth.get(t)] ||= []).push(t);
  const used = columns.filter(Boolean);
  const placed = new Map();
  let height = 0;
  used.forEach((column, c) => {
    let y = 12;
    for (const t of column) {
      const all = t.kind === 'enum' ? t.variants : t.fields.map((f) => (/^\d+$/.test(f.name) ? f.ty : f.ty ? `${f.name}: ${f.ty}` : f.name));
      const members = all.length > 8 ? [...all.slice(0, 8), `+ ${all.length - 8} more`] : all;
      const methods = t.methods.slice(0, 5).map((m) => `${m}()`).concat(t.methods.length > 5 ? [`+ ${t.methods.length - 5} more`] : []);
      const tall = 34 + (members.length ? members.length * 15 + 8 : 0) + (methods.length ? methods.length * 15 + 8 : 0);
      placed.set(t, { x: 12 + c * (W + GAP), y, tall, members, methods });
      y += tall + 20;
    }
    height = Math.max(height, y);
  });
  const { board, arrow } = dSheet(24 + used.length * W + Math.max(0, used.length - 1) * GAP, height);
  const labels = [];
  for (const l of links) {
    const a = placed.get(l.from);
    const b = placed.get(l.to);
    const forward = b.x > a.x;
    const x1 = forward ? a.x + W : a.x;
    const x2 = forward ? b.x : b.x + W;
    const bend = forward ? 44 : -44;
    board.append(svgEl('path', { d: `M${x1} ${a.y + 18} C${x1 + bend} ${a.y + 18} ${x2 - bend} ${b.y + 18} ${x2} ${b.y + 18}`, class: 'edge', 'marker-end': arrow }));
    labels.push(dLabel(x2 - bend * 0.9, b.y + 9, `${l.field}${l.many ? ' *' : l.maybe ? ' 0..1' : ''}`));
  }
  const clip = (value) => (value.length > 32 ? `${value.slice(0, 31)}…` : value);
  for (const [t, { x, y, tall, members, methods }] of placed) {
    board.append(dRect(x, y, W, tall), dRect(x, y, W, 34, 'box cap'), dText(x + W / 2, y + 13, `«${t.kind === 'enum' ? 'enumeration' : t.kind}»`, 'stereo', 'middle'), dText(x + W / 2, y + 28, t.name, 'title', 'middle'),
      ...members.map((m, i) => dText(x + 9, y + 50 + i * 15, clip(m))));
    if (methods.length) {
      const top = y + 34 + (members.length ? members.length * 15 + 8 : 0);
      board.append(svgEl('path', { d: `M${x} ${top} H${x + W}`, class: 'edge' }), ...methods.map((m, i) => dText(x + 9, top + 16 + i * 15, m)));
    }
  }
  board.append(...labels);
  return board;
}

function buildDocsScreen() {
  const root = $('archdocs');
  if (root.firstChild) return;
  root.append(
    h('article', { class: 'w light' },
      h('div', { class: 'wt' }, icon('i-doc'), h('b', {}, 'Docs'), h('small', { id: 'ad-sub' }), h('span', { style: { 'margin-left': 'auto' } }), vizPicker('ad-folder', loadDocs)),
      h('div', { class: 'list', id: 'ad-list' }),
      h('p', { class: 'vz-foot' }, 'Pages live in docs/architecture. Diagrams are made from the code, without AI. Text outside cockpit’s markers is yours. “Up to date” says the diagrams match the code, not that the text still does.'),
      h('div', { class: 'acts' }, h('button', { class: 'go', id: 'ad-update', onclick: () => writePages(docScreen.plan.pages.filter(writable)) }, 'Update all'), h('button', { class: 'ghost', title: 'F5', onclick: loadDocs }, 'Check again'))),
    h('article', { class: 'w dark' },
      h('div', { class: 'wt' }, h('b', { id: 'ad-title' }, 'Page'), h('small', { id: 'ad-why' }), h('span', { style: { 'margin-left': 'auto' } }), h('div', { class: 'seg', id: 'ad-view' }),
        h('button', { class: 'ghost', id: 'ad-one', onclick: () => writePages([docPage()]) }, 'Update this page')),
      h('div', { class: 'vz-body', id: 'ad-body' })));
}

async function showDocs() {
  state.screen = 'archdocs';
  buildDocsScreen();
  vizStart();
  render();
  await loadDocs();
}
