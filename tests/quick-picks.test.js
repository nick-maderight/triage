// The session sheet keeps Engine and Model choices on buttons. These tests hold which buttons
// it draws, which one it checks and what the search field shows beside them.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const functionSource = (name) => {
  const source = app.match(new RegExp(`^  function ${name}\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}`, 'm'))?.[0];
  assert.ok(source, `app.js defines ${name}`);
  return source;
};

function quick(pickers) {
  const node = (attrs, kids) => ({ attrs, text: kids.map((kid) => kid.text ?? kid).join('') }),
    button = (value) => ({
      dataset: { value },
      attrs: {},
      tabIndex: -1,
      setAttribute(name, next) {
        this.attrs[name] = next;
      },
    }),
    engine = { children: ['omp', 'ompsdk', 'dsh'].map(button) },
    model = {
      children: [],
      replaceChildren(...kids) {
        this.children = kids;
      },
    },
    field = {
      attrs: {},
      shown: null,
      toggleAttribute(name, on) {
        this.attrs[name] = on;
      },
      replaceChildren(kid) {
        this.shown = kid.text;
      },
    },
    context = vm.createContext({
      PICKERS: pickers,
      $: (selector) => ({ '#compose-engine-quick': engine, '#compose-model-quick': model })[selector] || null,
      h: (_tag, attrs, ...kids) => node(attrs, kids),
      el: (_tag, cls, ...kids) => node({ class: cls }, kids),
    });
  vm.runInContext(
    `${functionSource('selectSegment')}\n${functionSource('showQuick')}\nglobalThis.showQuick = showQuick;`,
    context,
  );
  return { context, engine, model, field };
}

test('a blank Engine checks the daemon engine and a picked engine checks its own button', () => {
  const ui = quick({ 'compose-engine': { fallback: 'ompsdk' } }),
    checked = () =>
      ui.engine.children.filter((b) => b.attrs['aria-checked'] === 'true').map((b) => b.dataset.value);
  ui.context.showQuick('compose-engine', '', ui.field);
  assert.deepEqual(checked(), ['ompsdk']);
  ui.context.showQuick('compose-engine', 'dsh', ui.field);
  assert.deepEqual(checked(), ['dsh']);
});

test('Model draws the most used models, each under its shorter name', () => {
  const ui = quick({
    'compose-model': {
      fallback: 'plan role',
      data: { default: 'route/planner-long', top: ['@opus', 'route/planner-long', 'magpie/group/planner-top'] },
      options: [
        { value: '@opus', label: 'opus role (provider/opus)' },
        { value: 'route/planner-long', label: 'Planner' },
        { value: 'magpie/group/planner-top', label: 'Planner top (magpie)' },
      ],
    },
  });
  ui.context.showQuick('compose-model', '', ui.field);
  assert.deepEqual(
    ui.model.children.map((b) => b.text),
    ['@opus', 'Planner', 'Planner top'],
    'a name drops its provider, which the tooltip keeps',
  );
  assert.equal(ui.model.children[2].attrs.title, 'Planner top (magpie)');
  assert.deepEqual(
    ui.model.children.map((b) => b.attrs['aria-checked']),
    ['false', 'true', 'false'],
    'a blank value checks the daemon default',
  );
  assert.equal(ui.field.shown, 'Search', 'a model on a button leaves the field to the search');
  assert.equal(ui.field.attrs['data-quick'], true);
});

test('buttons that would read alike keep their providers', () => {
  const ui = quick({
    'compose-model': {
      fallback: 'plan role',
      data: {
        default: 'magpie/group/claude-fable-5-2',
        top: ['magpie/group/planner-top', 'magpie/group/claude-fable-5-2', 'amazon-bedrock/global.anthropic.claude-fable-5-2'],
      },
      options: [
        { value: 'magpie/group/planner-top', label: 'Planner top (magpie)' },
        { value: 'magpie/group/claude-fable-5-2', label: 'Claude Fable 5.2 (magpie)' },
        { value: 'amazon-bedrock/global.anthropic.claude-fable-5-2', label: 'Claude Fable 5.2 (Global)' },
      ],
    },
  });
  ui.context.showQuick('compose-model', '', ui.field);
  assert.deepEqual(ui.model.children.map((b) => b.text), [
    'Planner top',
    'Claude Fable 5.2 (magpie)',
    'Claude Fable 5.2 (Global)',
  ]);
});

test('a picked model checks its own button', () => {
  const ui = quick({
    'compose-model': {
      fallback: 'plan role',
      data: { default: 'route/a', top: ['@opus', 'route/a'] },
      options: [],
    },
  });
  ui.context.showQuick('compose-model', '@opus', ui.field);
  assert.deepEqual(ui.model.children.map((b) => b.attrs['aria-checked']), ['true', 'false']);
});

test('a searched model that has no button stays in the field', () => {
  const ui = quick({ 'compose-model': { fallback: 'plan role', data: { top: ['@opus'] }, options: [] } });
  ui.field.shown = 'Beta Two';
  ui.context.showQuick('compose-model', 'fixture/beta-2', ui.field);
  assert.ok(ui.model.children.every((b) => b.attrs['aria-checked'] === 'false'));
  assert.equal(ui.field.shown, 'Beta Two');
  assert.equal(ui.field.attrs['data-quick'], false);
});

test('a blank value names Default in the field when the daemon default has no button', () => {
  const ui = quick({
    'compose-model': { fallback: 'plan role', data: { default: 'route/a', top: ['@opus'] }, options: [] },
  });
  ui.field.shown = 'Default (plan role)';
  ui.context.showQuick('compose-model', '', ui.field);
  assert.ok(ui.model.children.every((b) => b.attrs['aria-checked'] === 'false'));
  assert.equal(ui.field.shown, 'Default (plan role)');
});

test('a catalog that names no most used models draws no button and keeps the field', () => {
  const ui = quick({ 'compose-model': { fallback: 'plan role', data: null, options: [] } });
  ui.field.shown = 'Default (plan role)';
  ui.context.showQuick('compose-model', '', ui.field);
  assert.deepEqual(ui.model.children, []);
  assert.equal(ui.field.shown, 'Default (plan role)');
  assert.equal(ui.field.attrs['data-quick'], false);
});

test("the daemon default's button leaves the field blank", () => {
  const picked = [],
    pickers = { 'compose-model': { data: { default: 'route/a' } } },
    context = vm.createContext({ PICKERS: pickers, pickValue: (id, value) => picked.push([id, value]) });
  vm.runInContext(
    `${functionSource('pickModelQuick')}\nglobalThis.pickModelQuick = pickModelQuick;`,
    context,
  );
  context.pickModelQuick('route/a');
  context.pickModelQuick('@opus');
  assert.deepEqual(picked, [
    ['compose-model', ''],
    ['compose-model', '@opus'],
  ]);
});

test('the plan card Default names the daemon executor, else the omp smol role', () => {
  const pickers = { 'plan-executor': { options: [], fallback: '' } },
    context = vm.createContext({ PICKERS: pickers });
  vm.runInContext(
    `${functionSource('rowLabel')}\n${functionSource('planExecutorLabels')}\nglobalThis.planExecutorLabels = planExecutorLabels;`,
    context,
  );
  context.planExecutorLabels('omp');
  assert.equal(pickers['plan-executor'].fallback, 'omp smol role');
  pickers['plan-executor'].data = {
    default_executor: '@execution',
    models: [{ selector: '@execution', name: 'execution role' }],
  };
  context.planExecutorLabels('omp');
  assert.equal(pickers['plan-executor'].fallback, 'execution role');
  context.planExecutorLabels('ompsdk');
  assert.equal(pickers['plan-executor'].fallback, 'omp smol role', 'another engine drops the old catalog');
});

test('a shown plan card reads its engine catalog before its picker opens', () => {
  const pickers = { 'plan-executor': { options: [], fallback: '' } },
    loads = [],
    context = vm.createContext({
      PICKERS: pickers,
      draft: () => ({ executor: '' }),
      h: () => ({}),
      el: () => ({}),
      ident: () => '',
      setPickerValue() {},
      bindPicker() {},
      loadModels: () => loads.push(pickers['plan-executor'].engine),
    });
  vm.runInContext(
    `${functionSource('rowLabel')}\n${functionSource('planExecutorLabels')}\n${functionSource('planExecutorView')}\nglobalThis.planExecutorView = planExecutorView;`,
    context,
  );
  context.planExecutorView({ kind: 'plan', engine: 'dsh' });
  assert.deepEqual(loads, ['dsh']);
  pickers['plan-executor'].data = {
    default_executor: 'magpie/group/deepseek-v4.1-flash',
    models: [{ selector: 'magpie/group/deepseek-v4.1-flash', name: 'DeepSeek V4.1 Flash' }],
  };
  context.planExecutorView({ kind: 'plan', engine: 'dsh' });
  assert.deepEqual(loads, ['dsh'], 'a loaded catalog is not read again');
  assert.equal(pickers['plan-executor'].fallback, 'DeepSeek V4.1 Flash');
});
