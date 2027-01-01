// The Send next prompt sheet names the model its session runs on and can move the session to
// another one. These tests hold which button is checked, what the help line says and what a send carries.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const functionSource = (name) => {
  const source = app.match(new RegExp(`^  (?:async )?function ${name}\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}`, 'm'))?.[0];
  assert.ok(source, `app.js defines ${name}`);
  return source;
};
const load = (globals, ...names) => {
  const context = vm.createContext(globals);
  vm.runInContext(names.map((name) => `${functionSource(name)}\nglobalThis.${name} = ${name};`).join('\n'), context);
  return context;
};
const MODELS = [
  { selector: 'route/a', name: 'Alpha' },
  { selector: 'route/b', name: 'Beta' },
];

test("a blank pick checks the button of the session's own model", () => {
  const group = {
      children: [],
      replaceChildren(...kids) {
        this.children = kids;
      },
    },
    field = {
      toggleAttribute() {},
      replaceChildren(kid) {
        this.shown = kid.text;
      },
    },
    node = (attrs, kids) => ({ attrs, text: kids.map((kid) => kid.text ?? kid).join('') }),
    ui = load(
      {
        PICKERS: { 'prompt-model': { data: { default: 'route/a', top: ['@opus', 'route/a'] }, options: [] } },
        $: (selector) => (selector === '#prompt-model-quick' ? group : null),
        h: (_tag, attrs, ...kids) => node(attrs, kids),
        el: (_tag, cls, ...kids) => node({ class: cls }, kids),
      },
      'showQuick',
    );
  ui.showQuick('prompt-model', '', field);
  assert.deepEqual(group.children.map((b) => b.attrs['aria-checked']), ['false', 'true']);
  assert.equal(field.shown, 'Search');
});

test("a pick is kept in the card's draft, and the session's own model is the blank pick", () => {
  const shown = [],
    kept = { promptModel: 'route/old' },
    ui = load(
      {
        PICKERS: { 'prompt-model': { data: { default: 'route/a' } } },
        $: () => ({ open: false, value: '' }),
        setPickerValue: (id, value) => shown.push([id, value]),
        promptCard: () => ({ id: 'c1' }),
        draft: () => kept,
        showPromptModel() {},
        sheetOf() {},
        refreshEfforts() {},
      },
      'pickValue',
    );
  ui.pickValue('prompt-model', 'route/a');
  assert.equal(kept.promptModel, '');
  ui.pickValue('prompt-model', 'route/b');
  assert.equal(kept.promptModel, 'route/b');
  assert.deepEqual(shown, [
    ['prompt-model', ''],
    ['prompt-model', 'route/b'],
  ]);
});

test('a send carries the picked model, and none when nothing was picked', () => {
  const bodies = [],
    ui = load(
      {
        S: {},
        actionBlocked: () => false,
        draft: () => ({}),
        act: (_card, _verb, body) => bodies.push(JSON.stringify(body)),
      },
      'deliverPrompt',
    );
  ui.deliverPrompt({ id: 'c1' }, 'go', () => {}, 'route/b');
  ui.deliverPrompt({ id: 'c1' }, 'go', () => {});
  assert.deepEqual(bodies, ['{"text":"go","model":"route/b"}', '{"text":"go"}']);
});

test('the help line names the current model and the switch a pick makes', () => {
  const help = {},
    field = { value: '' },
    cfg = {},
    ui = load(
      { PICKERS: { 'prompt-model': cfg }, $: (selector) => (selector === '#prompt-model' ? field : help) },
      'rowLabel',
      'showPromptModel',
    ),
    line = (loaded, current, picked) => {
      Object.assign(cfg, { loaded, data: { default: current, models: MODELS } });
      field.value = picked;
      ui.showPromptModel();
      return help.textContent;
    };
  assert.equal(line(false, '', ''), 'Reading this session’s model…');
  assert.equal(line(true, 'route/a', ''), 'This session runs on Alpha.');
  assert.equal(line(true, 'route/a', 'route/b'), 'The session switches from Alpha to Beta before it takes this prompt.');
  assert.equal(line(true, '', ''), 'Triage cannot tell which model this session runs on.');
  assert.equal(line(true, '', 'route/b'), 'The session switches to Beta before it takes this prompt.');
});

test("the sheet loads the session's model with its engine's catalog, and drops an answer for a card it left", async () => {
  const cfg = {},
    field = {},
    asked = [],
    S = { promptCardId: 'c1' },
    ui = load(
      {
        S,
        PICKERS: { 'prompt-model': cfg },
        $: () => field,
        enc: encodeURIComponent,
        api: async (url) => {
          asked.push(url);
          return url.endsWith('/model') ? { model: 'route/a' } : { models: MODELS, default: 'route/b' };
        },
        draft: () => ({ promptModel: 'route/a' }),
        pickerOption: (value, label) => ({ value, label }),
        refreshPicker() {},
        showPromptModel() {},
      },
      'rowLabel',
      'modelOptions',
      'loadPromptModel',
    );
  await ui.loadPromptModel({ id: 'c2', engine: 'dsh' });
  assert.equal(cfg.loaded, undefined, 'the sheet shows another card now');
  await ui.loadPromptModel({ id: 'c1', engine: 'dsh' });
  assert.deepEqual(asked.slice(2), ['/v1/cards/c1/model', '/v1/models?engine=dsh']);
  assert.equal(cfg.data.default, 'route/a', "the session's model replaces the daemon default");
  assert.equal(cfg.fallback, 'Alpha');
  assert.deepEqual(cfg.options.map((option) => option.value), ['route/a', 'route/b']);
  assert.equal(field.value, '', "a kept pick of the session's own model is the blank pick");
});
