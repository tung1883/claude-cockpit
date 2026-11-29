'use strict';
// The Rules screen: what must hold, the code it is about, whether that code
// changed since a person reviewed it, which other checkouts changed it, and
// what running the rule's test showed. A test runs only after its exact command
// has been approved here. Rules and test output are shown as text.

const ruleScreen = { report: null, map: null, selected: null, request: 0, running: null };

const OUTCOME = { passed: ['test passed', 'good'], failed: ['test failed', 'bad'], timeout: ['test timed out', 'bad'], cancelled: ['test cancelled', 'warn'] };
const FRESH = {
  'this-code': 'It ran on exactly the code in this checkout now.',
  'same-links': 'Other code changed since. The linked code is the same, but a test can depend on more than what is linked.',
  stale: 'The linked code changed since, so this result is about older code.',
  unsure: 'The code changed while it ran, so it cannot be tied to either version.',
  'other-command': 'The rule’s command has changed since: this ran the old one.',
};
// A pass that does not speak for the code as it is, said for what it is.
const NOT_CURRENT = {
  'same-links': ['passed, other code changed', 'dim'],
  stale: ['passed on older code', 'warn'],
  unsure: ['code changed during run', 'warn'],
  'other-command': ['command changed', 'warn'],
};
const LINK_STATE = { reviewed: ['as reviewed', 'good'], changed: ['changed since review', 'warn'], missing: ['not found', 'bad'], unreviewed: ['not reviewed', 'dim'], unreadable: ['cannot be read', 'bad'] };

const theRule = () => ruleScreen.report?.rules.find((r) => r.id === ruleScreen.selected);

/** The one chip that says how a rule stands. */
function ruleChip(rule) {
  const say = (text, tone) => h('i', { class: 'ev ' + tone }, text);
  if (rule.links.some((l) => l.state === 'missing' || l.state === 'unreadable')) return say('link broken', 'bad');
  if (rule.links.some((l) => l.state !== 'reviewed')) return say('code changed', 'warn');
  if (rule.touched.length) return say('changed elsewhere', 'warn');
  if (!rule.test) return say('no test', 'dim');
  if (!rule.latest) return say('not run here', 'dim');
  if (rule.latest.outcome !== 'passed') return say(...OUTCOME[rule.latest.outcome]);
  if (rule.latest.no_tests) return say('no tests ran', 'warn');
  if (rule.freshness !== 'this-code') return say(...NOT_CURRENT[rule.freshness]);
  return say('passed on this code', 'good');
}

async function loadRules(quiet) {
  const mine = ++ruleScreen.request;
  const dir = viz.dir;
  if (!quiet) $('rl-list').replaceChildren(h('div', { class: 'ph' }, 'Checking the rules…'));
  const [report, running, mapped] = await Promise.all([
    invoke('rules_report', { dir }).catch((error) => ({ error: String(error) })),
    invoke('rules_running').catch(() => null),
    ruleScreen.map && quiet ? null : invoke('map_scan', { dir }).catch(() => null),
  ]);
  if (mine !== ruleScreen.request) return;
  if (mapped) { ruleScreen.map = mapped.map; viz.checkouts = mapped.changes.checkouts; }
  ruleScreen.running = running;
  fillPicker('rl-folder');
  $('rl-new').disabled = !!report.error;
  if (report.error) {
    ruleScreen.report = null;
    $('rl-list').replaceChildren(h('div', { class: 'ph' }, report.error));
    $('rl-detail').replaceChildren();
    return;
  }
  ruleScreen.report = report;
  if (!theRule()) ruleScreen.selected = (report.rules.find((r) => r.attention) || report.rules[0])?.id ?? null;
  drawRulesScreen();
}

function drawRulesScreen() {
  const { rules } = ruleScreen.report;
  const need = rules.filter((r) => r.attention).length;
  $('rl-sub').textContent = rules.length ? (need ? `${need} of ${rules.length} need you` : `${plural1(rules.length, 'rule')}, nothing to review`) : '';
  $('rl-list').replaceChildren(...(rules.length ? rules.map((r) => h('button', { class: 'row vz-rule' + (r.id === ruleScreen.selected ? ' sel' : ''), onclick: () => { ruleScreen.selected = r.id; drawRulesScreen(); } },
    h('span', { class: 'grow' }, h('b', {}, r.text), h('small', {}, r.id)), ruleChip(r)))
    : [h('div', { class: 'ph' }, 'No rules yet. A rule says what must always hold, such as “a failed handoff leaves nothing behind”, and names the code it is about.')]));
  drawRule();
}

function changedElsewhere(rule) {
  return rule.touched.map((t) => {
    const panes = panesAt(viz.checkouts.find((c) => samePlace(c.path, t.path))?.path);
    return h('div', { class: 'vz-callout red' },
      h('p', {}, h('b', {}, t.branch), ` changed ${t.links.join(', ')}`),
      h('p', { class: 'muted', title: t.path }, t.path),
      panes.length ? h('div', { class: 'vz-chips' }, ...panes.map(paneButton)) : h('p', { class: 'muted' }, 'No open pane works there.'),
      ...rule.links.filter((l) => t.links.includes(l.name)).slice(0, 3).map((l) => h('button', { class: 'ghost', onclick: () => showMap(l.path) }, `Prompts that edited ${l.path.split('/').pop()}`)));
  });
}

function drawRule() {
  const root = $('rl-detail');
  const rule = theRule();
  const put = (...kids) => root.replaceChildren(...kids.filter(Boolean));
  if (!rule) { put(h('div', { class: 'wt' }, h('b', {}, 'Rule')), h('div', { class: 'talk' }, 'Add a rule to see how it stands.')); return; }
  const dir = viz.dir;
  const run = rule.latest;
  const busy = ruleScreen.running;
  const runningThis = busy && busy.id === rule.id && samePlace(busy.root, ruleScreen.report.root);
  const unreviewed = rule.links.some((l) => l.state !== 'reviewed');
  const canReview = unreviewed && rule.links.every((l) => l.now);
  const when = (seconds) => new Date(seconds * 1000).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
  const body = h('div', { class: 'talk' },
    h('h2', {}, rule.text),
    h('h5', {}, 'Code it is about'),
    ...(rule.links.length ? rule.links.map((l) => h('div', { class: 'vz-line' },
      h('button', { class: 'vz-chip', title: l.why || 'Open in the map', onclick: () => showMap(l.path) }, l.name), h('i', { class: 'ev ' + LINK_STATE[l.state][1] }, LINK_STATE[l.state][0]),
      l.why ? h('small', {}, l.why) : null)) : [h('p', { class: 'muted' }, 'None. Without a link, nothing flags this rule when code changes.')]),
    unreviewed ? h('p', { class: 'vz-callout' }, canReview ? 'Read the changed code. Then either fix it, change the rule, or mark the rule reviewed to say it still describes this code. Reviewing does not test anything.' : 'A link no longer leads to code. Edit the rule’s links.') : null,
    rule.touched.length ? h('h5', {}, 'Changed in another checkout') : null, ...changedElsewhere(rule),
    h('h5', {}, 'Test'),
    rule.test ? h('pre', {}, rule.test) : h('p', { class: 'muted' }, 'No test command. Edit the rule to add one.'),
    rule.test && !rule.approved ? h('p', { class: 'muted' }, 'This command has not been approved on this computer. You will be asked before it runs.') : null,
    runningThis ? h('p', { class: 'vz-callout' }, 'Running…') : null,
    run ? h('div', { class: 'vz-evidence' },
      h('p', {}, h('i', { class: 'ev ' + (run.no_tests ? 'warn' : OUTCOME[run.outcome][1]) }, run.no_tests ? 'succeeded, but no test seems to have run' : OUTCOME[run.outcome][0]),
        ` ${when(run.started)} · ${run.seconds.toFixed(1)}s${run.exit === null ? '' : ` · exit ${run.exit}`}`),
      h('p', {}, FRESH[rule.freshness] || ''),
      h('p', { class: 'muted' }, `Commit ${run.code.commit.slice(0, 9)}${run.code.dirty ? ' with uncommitted changes' : ''} · code ${run.code.tree.slice(0, 9)}. A pass covers what the command checks, and no more.`),
      run.command !== rule.test ? h('p', { class: 'muted' }, `Ran: ${run.command}`) : null,
      h('pre', { class: 'vz-output' }, run.output || '(no output)')) : null);
  const testButton = runningThis
    ? h('button', { class: 'go', onclick: () => invoke('rules_cancel') }, 'Cancel test')
    : h('button', { class: 'go', disabled: !rule.test || !!busy, title: busy ? 'Another test is running' : '', onclick: () => runRule(rule, dir) }, 'Run test');
  put(h('div', { class: 'wt' }, h('b', {}, rule.id), h('span', { style: { 'margin-left': 'auto' } }), ruleChip(rule)), body,
    h('div', { class: 'acts' }, testButton,
      h('button', { class: 'ghost', disabled: !canReview, onclick: () => reviewRule(rule) }, 'Mark reviewed'),
      h('button', { class: 'ghost', onclick: () => editRule(rule) }, 'Edit'),
      h('button', { class: 'ghost', onclick: () => removeRule(rule) }, 'Delete')));
  const out = root.querySelector('.vz-output');
  if (out) out.scrollTop = out.scrollHeight;
}

async function runRule(rule, dir) {
  if (!rule.approved) {
    const answer = await ask('Run this command?',
      `It comes from ${ruleScreen.report.root}\\.cockpit\\rules.json, which is part of the repository, and it runs on this computer with your permissions:\n\n${rule.test}\n\nApprove it only if you know what it does. A changed command is asked about again.`,
      [{ label: 'Cancel', value: null }, { label: 'Approve and run', value: 'yes', primary: true }]);
    if (answer !== 'yes') return;
    if ((await call('rules_approve', { dir, id: rule.id, command: rule.test })) === undefined) { loadRules(true); return; }
  }
  const finished = invoke('rules_run', { dir, id: rule.id });
  ruleScreen.running = { id: rule.id, root: ruleScreen.report.root };
  drawRulesScreen();
  try {
    const evidence = await finished;
    toast(`${rule.id}: ${evidence.no_tests ? 'succeeded, but no test seems to have run' : OUTCOME[evidence.outcome][0]}`, { bad: evidence.outcome !== 'passed' || evidence.no_tests });
  } catch (error) {
    toast(error, { bad: true });
  }
  ruleScreen.running = null;
  if (state.screen === 'rulescreen') loadRules(true);
}

async function reviewRule(rule) {
  const seen = Object.fromEntries(rule.links.map((l) => [l.name, l.now]));
  if ((await call('rules_review', { dir: viz.dir, id: rule.id, seen })) !== undefined) toast('Marked reviewed against the code as it is now');
  loadRules(true);
}

async function removeRule(rule) {
  const answer = await ask('Delete this rule?', `“${rule.text}” is removed from .cockpit/rules.json. Git can bring it back if it was committed.`, [{ label: 'Cancel', value: null }, { label: 'Delete rule', value: 'yes', primary: true, danger: true }]);
  if (answer !== 'yes') return;
  await call('rules_delete', { dir: viz.dir, id: rule.id });
  loadRules(true);
}

const idFrom = (text) => text.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 48).replace(/-+$/, '') || 'rule';

/** The dialog for a new rule, or for changing `rule`. */
function editRule(rule) {
  const text = h('textarea', { rows: 3, spellcheck: true, 'aria-label': 'What must hold', placeholder: 'A failed handoff leaves nothing behind in the other account' });
  text.value = rule?.text || '';
  let links = (rule?.links || []).map((l) => ({ path: l.path, item: l.item || null }));
  const modules = ruleScreen.map?.modules || [];
  const file = h('input', { list: 'rl-files', spellcheck: false, placeholder: 'file, such as rust/src/handoff.rs', 'aria-label': 'File' });
  const files = h('datalist', { id: 'rl-files' }, ...modules.map((m) => h('option', { value: m.id })));
  const item = h('input', { list: 'rl-items', spellcheck: false, placeholder: 'item, or empty for the whole file', 'aria-label': 'Function or type' });
  const items = h('datalist', { id: 'rl-items' });
  file.addEventListener('input', () => items.replaceChildren(...(modules.find((m) => m.id === file.value)?.types || []).flatMap((t) => [t.name, ...t.methods.map((m) => `${t.name}::${m}`)]).map((v) => h('option', { value: v }))));
  const chosen = h('div', { class: 'vz-chips' });
  const drawLinks = () => chosen.replaceChildren(...links.map((l, i) => h('button', { class: 'vz-chip', title: 'Remove', onclick: () => { links.splice(i, 1); drawLinks(); } }, l.item ? `${l.path}#${l.item}` : l.path, h('em', {}, '×'))));
  const addLink = () => {
    const path = file.value.trim().replace(/\\/g, '/');
    if (!path) return false;
    const name = item.value.trim() || null;
    if (!links.some((l) => l.path === path && l.item === name)) links.push({ path, item: name });
    file.value = item.value = '';
    drawLinks();
    return true;
  };
  for (const box of [file, item]) box.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); addLink(); } });
  const test = h('input', { spellcheck: false, placeholder: 'optional, such as cargo test --lib handoff', 'aria-label': 'Test command' });
  test.value = rule?.test || '';
  const problem = h('p', { class: 'vz-problem' });
  const save = async () => {
    // A link typed but not added is meant too.
    addLink();
    let id = rule?.id;
    if (!id) {
      const base = idFrom(text.value);
      id = base;
      for (let n = 2; ruleScreen.report.rules.some((r) => r.id === id); n++) id = `${base}-${n}`;
    }
    try {
      await invoke('rules_put', { dir: viz.dir, rule: { id, text: text.value, links, test: test.value.trim() || null } });
    } catch (error) {
      problem.textContent = String(error);
      return;
    }
    ruleScreen.selected = id;
    closeLayer(true);
  };
  drawLinks();
  openLayer(h('section', { class: 'navy vz-dialog', role: 'dialog', 'aria-label': rule ? 'Edit rule' : 'New rule' },
    h('div', { class: 'sh' }, h('h3', {}, rule ? 'Edit rule' : 'New rule')),
    h('div', { class: 'form' },
      h('label', {}, 'What must hold'), text,
      h('label', {}, 'Code it is about'), chosen, h('div', { class: 'vz-add' }, file, item, h('button', { class: 'ghost', onclick: addLink }, 'Add link')), files, items,
      h('label', {}, 'Test command'), h('div', { class: 'field' }, test),
      h('p', {}, 'Saving writes .cockpit/rules.json. A new link is taken as reviewed against the code as it is now. In Rust, Python, Java, Go, C, C++ and Zig, an item can be a function, a type or class, or Type::method.'), problem),
    h('div', { class: 'sf' }, h('span', { class: 'note' }), h('button', { class: 'ghost', onclick: () => closeLayer() }, 'Cancel'), h('button', { class: 'go', onclick: save }, 'Save rule'))), () => loadRules(true));
  text.focus();
}

function buildRulesScreen() {
  const root = $('rulescreen');
  if (root.firstChild) return;
  root.append(
    h('article', { class: 'w light' },
      h('div', { class: 'wt' }, icon('i-rule'), h('b', {}, 'Rules'), h('small', { id: 'rl-sub' }), h('span', { style: { 'margin-left': 'auto' } }), vizPicker('rl-folder', () => { ruleScreen.map = null; loadRules(); })),
      h('div', { class: 'list', id: 'rl-list' }),
      h('p', { class: 'vz-foot' }, 'A flag means linked code changed, not that the rule is broken. A passing test is evidence about what it checks, not proof of the rule.'),
      h('div', { class: 'acts' }, h('button', { class: 'go', id: 'rl-new', onclick: () => editRule(null) }, 'New rule'), h('button', { class: 'ghost', title: 'F5', onclick: () => loadRules() }, 'Check again'))),
    h('article', { class: 'w dark', id: 'rl-detail' }));
  setInterval(() => { if (state.screen === 'rulescreen' && !state.layer && !document.hidden && ruleScreen.report && !ruleScreen.running && !String(window.getSelection())) loadRules(true); }, VZ_LIVE_MS);
}

async function showRules(id) {
  state.screen = 'rulescreen';
  buildRulesScreen();
  vizStart();
  render();
  if (typeof id === 'string') ruleScreen.selected = id;
  await loadRules();
}
