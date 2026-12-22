const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const functionSource = (name, async = false) => {
  const declaration = async ? 'async function' : 'function',
    source = app.match(new RegExp(`^  ${declaration} ${name}\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}`, 'm'))?.[0];
  assert.ok(source, `app.js defines ${name}`);
  return source;
};

const keydownStart = app.indexOf("  document.addEventListener('keydown', (e) => {"),
  keydownEnd = app.indexOf('\n  });', keydownStart);
assert.ok(keydownStart >= 0 && keydownEnd > keydownStart, 'app.js defines the global key handler');
const keydownSource = app.slice(keydownStart, keydownEnd + '\n  });'.length);
// The handler routes every card key through the action table, which runs beside it here.
const tableStart = app.indexOf('  const answerable ='),
  tableEnd = app.indexOf('  const current =', tableStart);
assert.ok(tableStart >= 0 && tableEnd > tableStart, 'app.js defines the action table');
const tableSources = app.slice(tableStart, tableEnd);

const modes = (list) =>
  list.map((value) => ({
    dataset: { value },
    hidden: false,
    attrs: { 'aria-checked': String(value === list[0]) },
    tabIndex: value === list[0] ? 0 : -1,
    setAttribute(name, next) {
      this.attrs[name] = next;
    },
    getAttribute(name) {
      return this.attrs[name];
    },
  }));
const checked = (group) => group.find((button) => button.getAttribute('aria-checked') === 'true').dataset.value;

test('d, A, p, P and c open the session sheet with matching modes and tasks while g refreshes, S opens Settings and v keeps Peek', () => {
  const card = { id: 'card-1', kind: 'plan', title: 'Plan ready: Update tests', source: { pane: '%7' } },
    modeButtons = modes(['goal', 'plan', 'plan-into']),
    taskButtons = modes(['investigate', 'fix', 'act']),
    dialog = { open: false },
    elements = {
      '#peek': { open: false },
      '#compose-mode': { children: modeButtons },
      '#compose-mode-help': { textContent: '' },
      '#compose-task': { children: taskButtons },
      '#compose-task-help': { textContent: '' },
      '#compose-hint': { textContent: '' },
      '#compose-prompt': { value: '', focus() {} },
      '#compose-prompt-label': { textContent: '' },
      '#compose-form': { focus() {} },
      '#compose-context': { hidden: true },
      '#compose-context-title': { textContent: '' },
      '#compose-context-source': { textContent: '' },
      '#compose-cwd-pair': { hidden: false },
      '#compose-session-pair': { hidden: false },
      '#compose-executor-pair': { hidden: true },
      '#compose-executor-effort-pair': { hidden: true },
      '#compose-engine': { value: '' },
      '#compose-executor-effort': { value: 'max' },
      '#compose-start': { disabled: false },
      '#compose': dialog,
    },
    listeners = {},
    actions = [],
    state = {
      cards: [card],
      idx: 0,
      pending: null,
      remoteSwapUntil: 0,
      countsExpanded: false,
      sheetCardId: null,
      sheetEngine: '',
      composeMode: 'goal',
      composeTask: 'fix',
      composeNote: '',
      drafts: new Map([[card.id, { dispatchMode: 'goal', dispatchTask: 'investigate', note: 'Review the plan', dispatchAnswers: null }]]),
    },
    context = vm.createContext({
      S: state,
      PICKERS: {
        'compose-engine': { fallback: 'omp', options: [] },
        'compose-model': { options: [], fallback: '', data: null },
        'compose-thinking': { options: [], fallback: '' },
        'compose-executor': { options: [], fallback: '' },
        'compose-executor-effort': { options: [], fallback: '' },
      },
      pickerOption: (value, label = value, hint = null) => ({ value, label, hint }),
      refreshPicker() {},
      loadModels() {},
      loadComposeSessions() {},
      clearModels() {},
      setPickerValue: (id, value) => {
        elements[`#${id}`].value = value;
      },
      titleOf: (current) => current.title,
      sourceName: () => 'unknown',
      enc: encodeURIComponent,
      Date: { now: () => 1000 },
      matchMedia: () => ({ matches: false }),
      document: {
        addEventListener(type, listener) {
          listeners[type] = listener;
        },
        querySelector(selector) {
          return selector === 'dialog[open]' && dialog.open ? dialog : null;
        },
      },
      $: (selector) => elements[selector] || null,
      textField: () => false,
      current: () => card,
      draft: (current) => state.drafts.get(current.id),
      showDialog: (current) => {
        current.open = true;
      },
      openPeek: (current) => actions.push(['peek', current.id]),
      pick: (current, index) => actions.push(['pick', current.id, index]),
      primary: (current) => actions.push(['primary', current.id]),
      retryNow: () => actions.push(['refresh']),
      openSettings: () => actions.push(['settings']),
    });
  vm.runInContext(
    `${tableSources}\n${functionSource('actionBlocked')}\n${functionSource('sheetMode')}\n${functionSource('selectSegment')}\n${functionSource('sheetCard')}\n${functionSource('shownSheetMode')}\n${functionSource('showSheetTarget')}\n${functionSource('sheetTasks')}\n${functionSource('setSheetMode')}\n${functionSource('setSheetTask')}\n${functionSource('openSheet')}\n${functionSource('focusSheet')}\n${functionSource('openCompose')}\n${functionSource('refreshEfforts')}\n${functionSource('effortRow')}\n${functionSource('effortLevels')}\n${functionSource('rowLabel')}\n${functionSource('executorEffortDefault')}\n${keydownSource}`,
    context,
  );

  const press = (key) => {
    const event = {
      key,
      metaKey: false,
      ctrlKey: false,
      altKey: false,
      isComposing: false,
      target: { closest: () => null },
      preventDefault() {
        this.defaultPrevented = true;
      },
    };
    listeners.keydown(event);
    return event;
  };
  const selected = () => checked(modeButtons);
  const task = () => checked(taskButtons);

  press('d');
  assert.equal(dialog.open, true);
  assert.equal(state.sheetCardId, card.id);
  assert.equal(selected(), 'plan-into', 'd opens on Plan into, the default mode');
  assert.equal(task(), 'investigate');
  dialog.open = false;
  press('A');
  assert.equal(selected(), 'plan-into');
  assert.equal(task(), 'act');
  assert.equal(elements['#compose-executor-effort-pair'].hidden, false);
  dialog.open = false;
  press('p');
  assert.equal(selected(), 'plan');
  assert.equal(task(), 'act', 'Plan opens on Act');
  assert.equal(state.drafts.get(card.id).dispatchMode, 'plan');
  assert.equal(state.drafts.get(card.id).dispatchTask, 'act');
  assert.match(elements['#compose-mode-help'].textContent, /plan/i);
  dialog.open = false;
  press('P');
  assert.equal(selected(), 'plan-into');
  assert.equal(task(), 'act', 'Plan into opens on Act');
  assert.equal(state.drafts.get(card.id).dispatchMode, 'plan-into');
  assert.equal(elements['#compose-executor-effort-pair'].hidden, false);
  assert.match(elements['#compose-mode-help'].textContent, /without review/);
  dialog.open = false;
  press('A');
  assert.equal(selected(), 'plan-into', 'Act returns to the default mode');
  assert.equal(task(), 'act');
  assert.equal(elements['#compose-executor-effort-pair'].hidden, false);
  dialog.open = false;
  // c opens a plain session on the remembered mode and task.
  press('c');
  assert.equal(dialog.open, true);
  assert.equal(state.sheetCardId, null);
  assert.equal(elements['#compose-prompt-label'].textContent, 'What should the session do?');
  assert.equal(elements['#compose-cwd-pair'].hidden, false);
  assert.equal(selected(), 'goal');
  assert.equal(task(), 'fix');
  dialog.open = false;
  press('g');
  press('S');
  press('v');
  press('2');
  press('Enter');
  assert.deepEqual(actions, [
    ['refresh'],
    ['settings'],
    ['peek', card.id],
    ['pick', card.id, 1],
    ['primary', card.id],
  ]);
});

test('a acknowledges the shown card even when a button holds focus', () => {
  const actions = [],
    listeners = {},
    state = {
      cards: [],
      idx: 0,
      pending: null,
      remoteSwapUntil: 0,
      countsExpanded: false,
      sheetCardId: null,
      composeMode: 'goal',
      drafts: new Map(),
    };
  let card = { id: 'info-card', kind: 'info', title: 'Report' };
  const context = vm.createContext({
      S: state,
      $: (selector) => (selector === '#peek' ? { open: false } : null),
      document: {
        addEventListener(type, listener) {
          listeners[type] = listener;
        },
        querySelector: () => null,
      },
      textField: () => false,
      current: () => card,
      Date: { now: () => 1000 },
      primary: (current) => actions.push(['primary', current.id]),
      enc: encodeURIComponent,
      noteValue: () => null,
      act: (current, _verb, _body, control) => actions.push([control, current.id]),
      openSheet: (current, mode, task) => actions.push(['dispatch', current.id, mode, task]),
    });
  vm.runInContext(`${tableSources}\n${keydownSource}`, context);

  const press = (key, onButton) => {
    const event = {
      key,
      metaKey: false,
      ctrlKey: false,
      altKey: false,
      isComposing: false,
      defaultPrevented: false,
      target: { closest: (selector) => (onButton && selector === 'button,a,select' ? {} : null) },
      preventDefault() {
        this.defaultPrevented = true;
      },
    };
    listeners.keydown(event);
    return event;
  };

  const focusedA = press('a', true);
  assert.deepEqual(actions, [['ack', 'info-card']], 'a acknowledges rather than running the primary');
  assert.equal(focusedA.defaultPrevented, true, 'a works while a button holds focus');
  const focusedEnter = press('Enter', true);
  assert.deepEqual(actions, [['ack', 'info-card']], 'Enter on a button belongs to that button');
  assert.equal(focusedEnter.defaultPrevented, false);
  press('Enter', false);
  press('a', false);
  assert.deepEqual(actions, [
    ['ack', 'info-card'],
    ['primary', 'info-card'],
    ['ack', 'info-card'],
  ]);
  // A card with no Acknowledge action never answers because `a` was pressed.
  card = { id: 'ask-card', kind: 'ask', title: 'Pick one', options: [{ label: 'Red' }] };
  press('a', false);
  assert.deepEqual(actions.at(-1), ['ack', 'info-card'], 'a does nothing on an ask card');
  // The same `p` plans a report's open step and opens the sheet with Plan on any other card.
  // Every sheet dispatch starts a fresh session and passes no window flag.
  card = { id: 'report-card', kind: 'info', star: { action: 'Fix it' } };
  press('p');
  assert.deepEqual(actions.at(-1), ['dispatch', 'report-card', 'plan', 'act']);
  card = { id: 'plan-card', kind: 'plan', title: 'Plan' };
  press('p');
  assert.deepEqual(actions.at(-1), ['dispatch', 'plan-card', 'plan', 'act']);
});

test('the session sheet posts model and thinking for every card mode', async () => {
  const card = { id: 'launch-card', kind: 'finding', title: 'Launch work' },
    planInto = { id: 'plan-into-card', kind: 'finding', title: 'Launch work' },
    state = {
      cards: [card, planInto],
      counts: { finding: 2 },
      drafts: new Map([
        [card.id, { dispatchMode: 'plan', dispatchTask: 'act', note: '' }],
        [planInto.id, { dispatchMode: 'plan-into', dispatchTask: 'act', note: '' }],
      ]),
      sheetCardId: card.id,
      pending: null,
      remoteSwapUntil: 0,
      inflight: new Set(),
      actionRevision: 0,
      dirty: false,
      idx: 0,
      history: { loaded: true, error: null },
    },
    requests = [],
    start = { disabled: false },
    hint = { textContent: '' },
    dialog = { close() {} },
    elements = {
      '#compose-start': start,
      '#compose-hint': hint,
      '#compose-prompt': { value: 'Make a plan' },
      '#compose-model': { value: 'provider/planner' },
      '#compose-engine': { value: 'ompsdk' },
      '#compose-thinking': { value: 'high' },
      '#compose-executor': { value: '' },
      '#compose-executor-effort': { value: '' },
      '#compose': dialog,
    },
    context = vm.createContext({
      S: state,
      $: (selector) => elements[selector] || null,
      draft: (current) => state.drafts.get(current.id),
      noteValue: (current) => state.drafts.get(current.id).note.trim() || null,
      sheetImageBody: async () => null,
      act: async (current, verb, body) => {
        requests.push({ url: `/v1/cards/${current.id}/${verb}`, body });
        return true;
      },
    });
  vm.runInContext(
    `${functionSource('sheetMode')}\n${functionSource('sheetCard')}\n${functionSource('showSheetTarget')}\n${functionSource('dispatchCard', true)}\n${functionSource('submitSheet', true)}\nglobalThis.submitSheet = submitSheet;`,
    context,
  );

  await context.submitSheet({ preventDefault() {} });
  assert.equal(requests.length, 1);
  assert.equal(requests[0].url, '/v1/cards/launch-card/dispatch-new');
  assert.deepEqual(JSON.parse(JSON.stringify(requests[0].body)), {
    mode: 'plan',
    task: 'act',
    note: 'Make a plan',
    engine: 'ompsdk',
    model: 'provider/planner',
    thinking: 'high',
  });

  requests.length = 0;
  state.sheetCardId = planInto.id;
  elements['#compose-executor-effort'].value = 'max';
  await context.submitSheet({ preventDefault() {} });
  assert.equal(requests.length, 1);
  assert.deepEqual(JSON.parse(JSON.stringify(requests[0].body)), {
    mode: 'plan-into',
    task: 'act',
    engine: 'ompsdk',
    note: 'Make a plan',
    model: 'provider/planner',
    thinking: 'high',
    executor: null,
    executor_thinking: 'max',
  });
});

test('finding options open the session sheet and answer with its choices', async () => {
  const card = {
      id: 'finding-card', kind: 'finding', options: [
        { label: 'Do as recommended', recommended: true },
        { label: 'Investigate first' },
      ],
    },
    modeButtons = modes(['goal', 'plan', 'plan-into']),
    taskButtons = modes(['investigate', 'fix', 'act']),
    dialog = { open: false, close() { this.open = false; } },
    start = { disabled: false },
    hint = { textContent: '' },
    elements = {
      '#compose-mode': { children: modeButtons },
      '#compose-mode-help': { textContent: '' },
      '#compose-task': { children: taskButtons },
      '#compose-task-help': { textContent: '' },
      '#compose-executor-pair': { hidden: true },
      '#compose-executor-effort-pair': { hidden: true },
      '#compose-prompt': { value: '', focus() {} },
      '#compose-prompt-label': { textContent: '' },
      '#compose-form': { focus() {} },
      '#compose-context': { hidden: true },
      '#compose-context-title': { textContent: '' },
      '#compose-context-source': { textContent: '' },
      '#compose-cwd-pair': { hidden: false },
      '#compose-session-pair': { hidden: false },
      '#compose-model': { value: 'provider/chosen' },
      '#compose-engine': { value: '' },
      '#compose-thinking': { value: 'xhigh' },
      '#compose-executor': { value: 'provider/executor' },
      '#compose-executor-effort': { value: 'max' },
      '#compose-hint': hint,
      '#compose-start': start,
      '#compose': dialog,
    },
    state = {
      cards: [card], counts: { finding: 1 }, drafts: new Map(), sheetCardId: null, sheetEngine: '',
      pending: null, remoteSwapUntil: 0, inflight: new Set(), actionRevision: 0,
      dirty: false, idx: 0, history: { loaded: true, error: null },
    },
    requests = [],
    context = vm.createContext({
      MODES: { goal: 'goal help', plan: 'plan help', 'plan-into': 'plan into help' },
      TASKS: {
        investigate: { help: 'Investigate help', doing: 'Investigating' },
        fix: { help: 'Fix help', doing: 'Fixing' },
        act: { help: 'Act help', doing: 'Acting' },
      },
      S: state,
      PICKERS: {
        'compose-engine': { fallback: 'omp', options: [] },
        'compose-model': { options: [{ value: 'provider/chosen' }], fallback: '', data: null },
        'compose-thinking': { options: [], fallback: '' },
        'compose-executor': { options: [], fallback: '' },
        'compose-executor-effort': { options: [], fallback: '' },
      },
      pickerOption: (value, label = value, hint = null) => ({ value, label, hint }),
      refreshPicker() {},
      Date: { now: () => 1000 },
      window: { matchMedia: () => ({ matches: true }) },
      document: { activeElement: null },
      $: (selector) => elements[selector] || null,
      draft: (current) => {
        if (!state.drafts.has(current.id)) state.drafts.set(current.id, {
          note: 'Do the safe thing', dispatchMode: 'goal', dispatchTask: 'investigate', dispatchOption: null, dispatchAnswers: null,
        });
        return state.drafts.get(current.id);
      },
      answerable: () => true,
      showDialog: (current) => { current.open = true; },
      loadModels() {},
      loadComposeSessions() {},
      titleOf: (current) => current.title,
      sourceName: () => 'unknown',
      ompsdkOf: () => null,
      dshOf: () => null,
      jcodeOf: () => null,
      setPickerValue() {},
      clearModels() {},
      noteValue: (current) => state.drafts.get(current.id).note.trim() || null,
      snapshot: () => ({}),
      render() {},
      enc: encodeURIComponent,
      sheetImageBody: async () => null,
      resultMessage: () => 'Launched Do as recommended · Launch work',
      toast() {},
      refresh() {},
      act: async (current, verb, body) => {
        requests.push({ url: `/v1/cards/${current.id}/${verb}`, body });
        return true;
      },
    });
  const dshRoutes = app.slice(app.indexOf('  const DSH_MODES'), app.indexOf('  // What a session is asked'));
  vm.runInContext(
    `${dshRoutes}\n${functionSource('actionBlocked')}\n${functionSource('sheetMode')}\n${functionSource('optionTask')}\n${functionSource('selectSegment')}\n${functionSource('sheetCard')}\n${functionSource('shownSheetMode')}\n${functionSource('showSheetTarget')}\n${functionSource('sheetTasks')}\n${functionSource('setSheetMode')}\n${functionSource('setSheetTask')}\n${functionSource('openSheet')}\n${functionSource('focusSheet')}\n${functionSource('refreshEfforts')}\n${functionSource('effortRow')}\n${functionSource('effortLevels')}\n${functionSource('rowLabel')}\n${functionSource('executorEffortDefault')}\n${functionSource('pick')}\n${functionSource('dispatchCard', true)}\n${functionSource('submitSheet', true)}\nglobalThis.pick = pick; globalThis.submitSheet = submitSheet;`,
    context,
  );
  context.pick(card, 0);
  assert.equal(dialog.open, true);
  assert.equal(checked(modeButtons), 'plan-into', 'a finding option opens on the default mode');
  assert.equal(checked(taskButtons), 'act');
  assert.equal(elements['#compose-prompt'].value, 'Do the safe thing');
  await context.submitSheet({ preventDefault() {} });
  assert.equal(requests[0].url, '/v1/cards/finding-card/answer');
  assert.deepEqual(JSON.parse(JSON.stringify(requests[0].body)), {
    option: 0, text: null, note: 'Do the safe thing', mode: 'plan-into', task: 'act',
    engine: null, model: 'provider/chosen', thinking: 'xhigh', executor: 'provider/executor', executor_thinking: 'max',
  });

  requests.length = 0;
  state.cards = [card];
  state.counts.finding = 1;
  context.pick(card, 1);
  assert.equal(checked(taskButtons), 'investigate');
  // Picking another Mode in the sheet changes what Start sends.
  context.setSheetMode('plan');
  await context.submitSheet({ preventDefault() {} });
  assert.equal(requests[0].url, '/v1/cards/finding-card/answer');
  assert.equal(requests[0].body.mode, 'plan');
  assert.equal('executor' in requests[0].body, false);
});

test('a plain session posts its mode and the execution model only for Plan into', async () => {
  const requests = [],
    prompt = { value: 'Start a session' },
    start = { disabled: false },
    elements = {
      '#compose-prompt': prompt,
      '#compose-cwd': { value: '' },
      '#compose-start': start,
      '#compose-hint': { textContent: '' },
      '#compose-session': { value: '' },
      '#compose-engine': { value: 'ompsdk' },
      '#compose-model': { value: '' },
      '#compose-thinking': { value: '' },
      '#compose-executor': { value: 'provider/executor' },
      '#compose-executor-effort': { value: '' },
      '#compose': { close() {} },
    },
    context = vm.createContext({
      S: { composeMode: 'goal', composeTask: 'fix', sheetCardId: null, cards: [] },
      $: (selector) => elements[selector] || null,
      fetch: async (url, init) => {
        requests.push({ url, init });
        return { ok: true, json: async () => ({ pane: '%51' }) };
      },
      announce() {},
      toast() {},
      sheetImageBody: async () => null,
    });
  vm.runInContext(
    `${functionSource('api', true)}\n${functionSource('sheetMode')}\n${functionSource('sheetCard')}\n${functionSource('showSheetTarget')}\n${functionSource('startSession', true)}\n${functionSource('submitSheet', true)}\nglobalThis.submitSheet = submitSheet;`,
    context,
  );

  await context.submitSheet({ preventDefault() {} });
  context.S.composeMode = 'plan';
  prompt.value = 'Start in plan mode';
  await context.submitSheet({ preventDefault() {} });
  context.S.composeMode = 'plan-into';
  prompt.value = 'Start in plan into mode';
  elements['#compose-executor-effort'].value = 'max';
  await context.submitSheet({ preventDefault() {} });

  const bodies = requests.map(({ init }) => JSON.parse(init.body));
  assert.equal(bodies.length, 3);
  assert.ok(bodies.every((body) => body.engine === 'ompsdk'));
  assert.equal(bodies[0].prompt, 'Start a session');
  assert.equal(bodies[1].prompt, 'Start in plan mode');
  assert.equal(bodies[2].prompt, 'Start in plan into mode');
  assert.equal(bodies[0].mode, 'goal');
  assert.equal(bodies[1].mode, 'plan');
  assert.equal(bodies[2].mode, 'plan-into');
  assert.ok(bodies.every((body) => body.task === 'fix'));
  assert.equal(bodies[2].executor, 'provider/executor');
  assert.equal(bodies[2].executor_thinking, 'max');
  assert.ok(!('executor' in bodies[0]) && !('executor' in bodies[1]));
  assert.ok(!('executor_thinking' in bodies[0]) && !('executor_thinking' in bodies[1]));
});

test('plan picker loads cycle roles without replacing the general model catalog', async () => {
  const pickers = {
      'compose-engine': { options: [], fallback: 'Daemon default' },
      'compose-model': { options: [], fallback: 'Daemon default' },
      'compose-thinking': { options: [], fallback: 'Daemon default' },
      'compose-executor': { options: [], fallback: 'omp smol role' },
      'compose-executor-effort': { options: [], fallback: 'high' },
      'plan-executor': { options: [], fallback: 'omp smol role' },
      'plan-executor-effort': { options: [], fallback: 'high' },
    },
    data = {
      engine: 'omp',
      models: [{ selector: 'provider/model', name: 'Concrete model' }, { selector: '@smol', name: 'smol role' }],
      execution_models: [{ selector: '@default', name: 'default role' }, { selector: '@smol', name: 'smol role' }],
      default: '@kimi',
      thinking: ['low', 'high'],
      default_thinking: 'high',
    },
    context = vm.createContext({
      PICKERS: pickers,
      modelLoad: 0,
      S: { cards: [], sheetCardId: null },
      $: (selector) => (selector === '#compose-mode' ? { children: [] } : { value: '' }),
      pickerOption: (value, label, hint) => ({ value, label, hint }),
      api: async () => data,
      refreshPicker() {},
      setPickerValue() {},
      current: () => null,
    });
  vm.runInContext(
    `${functionSource('planExecutorLabels')}\n${functionSource('loadModels', true)}\n${functionSource('refreshEfforts')}\n${functionSource('sheetMode')}\n${functionSource('shownSheetMode')}\n${functionSource('effortRow')}\n${functionSource('effortLevels')}\n${functionSource('rowLabel')}\n${functionSource('executorEffortDefault')}\n${functionSource('sheetCard')}\n${functionSource('showSheetTarget')}\nglobalThis.loadModels = loadModels;`,
    context,
  );
  await context.loadModels();
  assert.deepEqual(pickers['plan-executor'].options.map((option) => option.value), ['@default', '@smol']);
  assert.deepEqual(pickers['compose-executor'].options.map((option) => option.value), ['provider/model', '@smol']);
  assert.deepEqual(pickers['compose-executor-effort'].options.map((option) => option.value), ['low', 'high']);
  assert.deepEqual(pickers['plan-executor-effort'].options.map((option) => option.value), ['low', 'high']);
  assert.equal(
    pickers['compose-executor'].fallback,
    'omp smol role',
    'a catalog without a default executor keeps the smol role',
  );
});

test('the session sheet lists the models of the engine its Engine field picks', async () => {
  const pickers = Object.fromEntries(
      ['compose'].flatMap((sheet) =>
        ['engine', 'model', 'thinking', 'executor', 'executor-effort'].map((id) => [
          `${sheet}-${id}`,
          { options: [], fallback: '' },
        ]),
      ).concat([
        ['plan-executor', { options: [], fallback: '' }],
        ['plan-executor-effort', { options: [], fallback: '' }],
      ]),
    ),
    catalogs = {
      omp: { engine: 'omp', models: [{ selector: '@kimi', name: '@kimi' }], execution_models: [], default: '@kimi', thinking: ['high'] },
      ompsdk: { engine: 'ompsdk', models: [{ selector: 'p/m', name: 'P M' }], execution_models: [], default: null, default_executor: 'p/m', thinking: ['high'] },
    },
    requested = [],
    context = vm.createContext({
      PICKERS: pickers,
      modelLoad: 0,
      S: { cards: [], sheetCardId: null },
      $: (selector) =>
        selector === '#compose-mode'
          ? { children: [] }
          : { value: selector === '#compose-engine' ? 'ompsdk' : '' },
      pickerOption: (value, label, hint) => ({ value, label, hint }),
      api: async (path) => {
        requested.push(path);
        return catalogs[path.endsWith('ompsdk') ? 'ompsdk' : 'omp'];
      },
      refreshPicker() {},
      setPickerValue() {},
      current: () => null,
    });
  vm.runInContext(
    `${functionSource('planExecutorLabels')}\n${functionSource('loadModels', true)}\n${functionSource('refreshEfforts')}\n${functionSource('sheetMode')}\n${functionSource('shownSheetMode')}\n${functionSource('effortRow')}\n${functionSource('effortLevels')}\n${functionSource('rowLabel')}\n${functionSource('executorEffortDefault')}\n${functionSource('sheetCard')}\n${functionSource('showSheetTarget')}\nglobalThis.loadModels = loadModels;`,
    context,
  );
  await context.loadModels();
  assert.deepEqual(requested, ['/v1/models', '/v1/models?engine=ompsdk']);
  assert.deepEqual(pickers['compose-model'].options.map((option) => option.value), ['p/m']);
  assert.equal(pickers['compose-model'].fallback, 'ompsdk default');
  assert.equal(pickers['compose-executor'].fallback, 'P M');
  assert.equal(pickers['compose-engine'].fallback, 'omp');
  // The ompsdk sheet's executor effort lists the levels of its catalog.
  const values = (id) => Array.from(pickers[id].options, (option) => option.value);
  assert.deepEqual(values('compose-executor-effort'), ['high']);
  assert.equal(pickers['compose-executor-effort'].fallback, 'high', 'an unset effort on a plain model runs at high');
  // The plan card lists the levels of the model it runs on, and names the leftover omp level.
  assert.deepEqual(values('plan-executor-effort'), ['high']);
  assert.equal(pickers['plan-executor-effort'].fallback, 'high', 'an unset effort on a role without a level runs at high');
});


test('an unset execution effort names the role level, a named level, or high', () => {
  const context = vm.createContext({});
  vm.runInContext(`${functionSource('executorEffortDefault')}\nglobalThis.executorEffortDefault = executorEffortDefault;`, context);
  const data = {
    thinking: ['low', 'medium', 'high', 'max'],
    models: [{ selector: '@smol', name: 'smol role', level: 'medium' }, { selector: '@task', name: 'task role' }],
  };
  const effort = (selector, catalog = data) => context.executorEffortDefault(catalog, selector);
  assert.equal(effort(''), 'medium', 'an unset executor runs at the smol role level');
  assert.equal(effort('@task'), 'high', 'a role without a level runs at high');
  assert.equal(effort('provider/x'), 'high', 'a plain model runs at high');
  assert.equal(effort('provider/x:max'), 'max', 'a selector that names a level keeps it');
  assert.equal(effort('', { ...data, default_executor: '@task' }), 'high', "the daemon's executor names the default");
});

test('a catalog that answers late never fills the model field of another engine', async () => {
  const pickers = Object.fromEntries(
      ['compose'].flatMap((sheet) =>
        ['engine', 'model', 'thinking', 'executor', 'executor-effort'].map((id) => [
          `${sheet}-${id}`,
          { options: [], fallback: '' },
        ]),
      ).concat([
        ['plan-executor', { options: [], fallback: '' }],
        ['plan-executor-effort', { options: [], fallback: '' }],
      ]),
    ),
    fields = { '#compose-engine': { value: '' } },
    omp = {
      engine: 'omp',
      models: [{ selector: '@kimi', name: '@kimi' }],
      execution_models: [],
      default: '@kimi',
      thinking: ['high'],
    },
    ompsdk = {
      engine: 'ompsdk',
      models: [{ selector: 'p/slow', name: 'Slow' }],
      execution_models: [],
      default: 'p/slow',
      thinking: ['low'],
    },
    held = {},
    context = vm.createContext({
      PICKERS: pickers,
      modelLoad: 0,
      S: { cards: [], sheetCardId: null },
      $: (selector) => (selector === '#compose-mode' ? { children: [] } : (fields[selector] ??= { value: '' })),
      pickerOption: (value, label, hint) => ({ value, label, hint }),
      // The ompsdk catalog answers only when the test says so, the way a timing-out bridge holds
      // one while the sheet moves on.
      api: async (path) => {
        if (path.endsWith('engine=ompsdk'))
          return new Promise((resolve) => {
            held.answer = () => resolve(ompsdk);
          });
        return omp;
      },
      refreshPicker() {},
      setPickerValue() {},
      current: () => null,
    }),
    values = (id) => Array.from(pickers[id].options, (option) => option.value);
  vm.runInContext(
    `${functionSource('planExecutorLabels')}\n${functionSource('loadModels', true)}\n${functionSource('refreshEfforts')}\n${functionSource('sheetMode')}\n${functionSource('shownSheetMode')}\n${functionSource('effortRow')}\n${functionSource('effortLevels')}\n${functionSource('rowLabel')}\n${functionSource('executorEffortDefault')}\n${functionSource('sheetCard')}\n${functionSource('showSheetTarget')}\nglobalThis.loadModels = loadModels;`,
    context,
  );

  // The sheet opens on ompsdk and its catalog read hangs.
  fields['#compose-engine'].value = 'ompsdk';
  const slow = context.loadModels();
  for (let i = 0; i < 100 && !held.answer; i += 1) await new Promise((resolve) => setTimeout(resolve, 5));
  assert.equal(typeof held.answer, 'function', 'the ompsdk catalog read starts');

  // The engine goes back to omp, whose catalog is already in hand.
  fields['#compose-engine'].value = 'omp';
  await context.loadModels();
  assert.deepEqual(values('compose-model'), ['@kimi'], 'the omp field lists the omp catalog');

  // The ompsdk read answers now, long after the field moved to omp.
  held.answer();
  await slow;
  assert.deepEqual(values('compose-model'), ['@kimi'], 'a late ompsdk catalog leaves the omp field alone');
  assert.equal(pickers['compose-model'].fallback, '@kimi');

  // A read made for ompsdk itself still fills the field.
  held.answer = null;
  fields['#compose-engine'].value = 'ompsdk';
  const fresh = context.loadModels();
  for (let i = 0; i < 100 && !held.answer; i += 1) await new Promise((resolve) => setTimeout(resolve, 5));
  held.answer();
  await fresh;
  assert.deepEqual(values('compose-model'), ['p/slow'], 'the ompsdk field lists the ompsdk catalog');
  assert.equal(pickers['compose-model'].fallback, 'Slow');
});

test('plan approval sends chosen role while Default and Refine keep their request contracts', () => {
  const approve = { id: 'plan-picked', kind: 'plan', options: [{ label: 'Approve' }, { label: 'Refine' }] },
    defaultApprove = { id: 'plan-default', kind: 'plan', options: [{ label: 'Approve' }] },
    refine = { id: 'plan-refine', kind: 'plan', options: [{ label: 'Approve' }, { label: 'Refine' }] },
    ask = { id: 'ask', kind: 'ask', options: [{ label: 'Yes' }] },
    drafts = new Map([
      [approve.id, { executor: '@slow', executorThinking: 'max', other: '' }],
      [defaultApprove.id, { executor: '', other: '' }],
      [refine.id, { executor: '@smol', other: 'Add a rollback step' }],
      [ask.id, { executor: '@smol', other: '' }],
    ]),
    actions = [],
    context = vm.createContext({
      S: { remoteSwapUntil: 0 },
      Date: { now: () => 1000 },
      answerable: () => true,
      draft: (card) => drafts.get(card.id),
      noteValue: () => null,
      act: (...args) => actions.push(args),
      toast() {},
      announce() {},
      toggleOther() {},
      $: () => null,
    });
  vm.runInContext(`${functionSource('actionBlocked')}\n${functionSource('pick')}\nglobalThis.pick = pick;`, context);
  context.pick(approve, 0);
  context.pick(defaultApprove, 0);
  context.pick(refine, 1);
  context.pick(ask, 0);
  assert.deepEqual(JSON.parse(JSON.stringify(actions.map(([, , body]) => body))), [
    { option: 0, text: null, note: null, executor: '@slow', executor_thinking: 'max' },
    { option: 0, text: null, note: null, executor: null, executor_thinking: null },
    { option: 1, text: 'Add a rollback step', note: null },
    { option: 0, text: null, note: null },
  ]);
});

test('a dsh catalog labels and levels follow the mode the sheet shows', () => {
  const pickers = {
      'compose-engine': { options: [], fallback: 'dsh' },
      'compose-model': { options: [], fallback: '', data: null },
      'compose-thinking': { options: [], fallback: '' },
      'compose-executor': { options: [], fallback: '' },
      'compose-executor-effort': { options: [], fallback: '' },
      'plan-executor': { options: [], fallback: '', data: null, engine: 'dsh' },
      'plan-executor-effort': { options: [], fallback: '' },
    },
    fields = {
      '#compose-engine': { value: '' },
      '#compose-model': { value: '' },
      '#compose-thinking': { value: '' },
      '#compose-executor': { value: '' },
      '#compose-executor-effort': { value: '' },
      '#compose-mode-help': { textContent: '' },
      '#compose-executor-pair': { hidden: true },
      '#compose-executor-effort-pair': { hidden: true },
    },
    modes = ['goal', 'plan', 'plan-into'].map((value) => ({
        dataset: { value },
        attrs: {},
        setAttribute(name, next) {
          this.attrs[name] = next;
        },
      })),
    catalog = {
      engine: 'dsh',
      thinking: ['low', 'medium', 'high', 'xhigh', 'max'],
      models: [
        { selector: 'magpie-planner/group/planner', name: 'Planner (magpie)', efforts: ['low', 'medium', 'high', 'xhigh', 'max'] },
        { selector: 'magpie-execution/group/execution', name: 'Execution (magpie)', efforts: ['low', 'high', 'max'] },
        { selector: 'magpie-execution/group/hy4', name: 'Hy4 (magpie)', efforts: ['high'] },
        { selector: 'magpie-execution/group/kimi-k3.1', name: 'Kimi K3.1 (magpie)', efforts: ['low', 'max'] },
      ],
      default: 'magpie-planner/group/planner',
      default_thinking: 'xhigh',
      default_executor: 'magpie-execution/group/execution',
      default_executor_thinking: 'high',
      goal_default: 'magpie-execution/group/execution',
      goal_default_thinking: 'high',
    },
    state = { cards: [], sheetCardId: null, composeMode: 'goal' },
    context = vm.createContext({
      MODES: { goal: 'goal help', plan: 'plan help', 'plan-into': 'plan into help' },
      S: state,
      PICKERS: pickers,
      $: (selector) => (selector === '#compose-mode' ? { children: modes } : fields[selector] || null),
      draft: () => ({}),
      pickerOption: (value, label = value, hint = null) => ({ value, label, hint }),
      setPickerValue: (id, value) => {
        fields[`#${id}`].value = value;
      },
      refreshPicker() {},
    });
  vm.runInContext(
    `${['selectSegment', 'sheetMode', 'sheetCard', 'shownSheetMode', 'refreshEfforts', 'effortRow', 'effortLevels', 'rowLabel', 'executorEffortDefault', 'setSheetMode'].map((name) => functionSource(name)).join('\n')}\nObject.assign(globalThis, { refreshEfforts, setSheetMode });`,
    context,
  );
  pickers['compose-model'].data = catalog;
  const values = (id) => pickers[id].options.map((option) => option.value);

  // Goal runs the executor row. A blank sheet names it in every Default label.
  context.setSheetMode('goal');
  assert.deepEqual(values('compose-thinking'), ['low', 'high', 'max']);
  assert.deepEqual(values('compose-executor-effort'), ['low', 'high', 'max']);
  assert.equal(pickers['compose-model'].fallback, 'Execution (magpie)');
  assert.equal(pickers['compose-thinking'].fallback, 'high');
  assert.equal(pickers['compose-executor'].fallback, 'Execution (magpie)');
  assert.equal(pickers['compose-executor-effort'].fallback, 'high');

  // Plan into runs the planner row first.
  context.setSheetMode('plan-into');
  assert.deepEqual(values('compose-thinking'), ['low', 'medium', 'high', 'xhigh', 'max']);
  assert.equal(pickers['compose-model'].fallback, 'Planner (magpie)');
  assert.equal(pickers['compose-thinking'].fallback, 'xhigh');

  // A chosen model keeps its own levels, and its effort default only where it lists high.
  fields['#compose-model'].value = 'magpie-execution/group/hy4';
  context.refreshEfforts('compose');
  assert.deepEqual(values('compose-thinking'), ['high']);
  assert.equal(pickers['compose-thinking'].fallback, 'dsh default', 'hy4 lists no xhigh');
  fields['#compose-executor'].value = 'magpie-execution/group/kimi-k3.1';
  context.refreshEfforts('compose');
  assert.deepEqual(values('compose-executor-effort'), ['low', 'max']);
  assert.equal(pickers['compose-executor-effort'].fallback, 'dsh default');
});

test('a jcode sheet offers Goal and Plan into and keeps a picked Plan into', () => {
  const engine = { value: 'jcode' },
    modeButtons = ['goal', 'plan', 'plan-into'].map((value) => ({ dataset: { value }, hidden: false })),
    context = vm.createContext({
      $: (selector) =>
        ({
          '#compose-engine': engine,
          '#compose-mode': { children: modeButtons },
          '#compose-cwd-pair': {},
          '#compose-session-pair': {},
        })[selector] || null,
      PICKERS: { 'compose-engine': { fallback: 'ompsdk' }, 'compose-model': { data: { default_mode: 'goal' } } },
    });
  vm.runInContext(
    `${app.slice(app.indexOf('  const DSH_MODES'), app.indexOf('  // What a session is asked'))}\n${functionSource('sheetMode')}\n${functionSource('showSheetTarget')}\nObject.assign(globalThis, { sheetMode, showSheetTarget });`,
    context,
  );
  context.showSheetTarget(null, 'jcode');
  assert.deepEqual(modeButtons.filter((b) => !b.hidden).map((b) => b.dataset.value), ['goal', 'plan-into']);
  assert.equal(context.sheetMode('plan-into'), 'plan-into');
  assert.equal(context.sheetMode('plan'), 'plan-into', 'a standalone plan maps to plan into, the jcode default');
  assert.equal(context.sheetMode(null), 'plan-into');
});
