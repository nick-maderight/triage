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
const context = vm.createContext({});
vm.runInContext(
  `${functionSource('pickerOption')}\n${functionSource('pickerRows')}\nObject.assign(globalThis, { pickerOption, pickerRows });`,
  context,
);
const { pickerOption, pickerRows } = context;
const plain = (value) => JSON.parse(JSON.stringify(value));
const values = (result) => plain(result.rows).map((row) => row.value);

const models = {
    free: true,
    fallback: 'GLM-5.3 (Global)',
    options: [
      pickerOption(
        'amazon-bedrock/anthropic.claude-opus-5-5',
        'Claude Opus 5.5',
        'amazon-bedrock/anthropic.claude-opus-5-5',
      ),
      pickerOption(
        'amazon-bedrock/global.zai.glm-5.3',
        'GLM-5.3 (Global)',
        'amazon-bedrock/global.zai.glm-5.3',
      ),
      pickerOption(
        'bedrock-mantle/openai.gpt-6-luna',
        'GPT-6 Luna (272K)',
        'bedrock-mantle/openai.gpt-6-luna',
      ),
    ],
  },
  cwds = {
    free: true,
    fallback: 'Home directory',
    options: [pickerOption('/home/me/tmp/x'), pickerOption('/home/me/tmp')],
  },
  thinking = {
    free: false,
    fallback: 'max',
    options: ['low', 'high', 'xhigh', 'max'].map((level) => pickerOption(level)),
  };

test('an empty query lists Default first, then every option, with the current value active', () => {
  const result = pickerRows(thinking, '', 'xhigh');
  assert.deepEqual(values(result), ['', 'low', 'high', 'xhigh', 'max']);
  assert.equal(plain(result.rows)[0].hint, 'max');
  assert.equal(result.active, 3);
  assert.equal(pickerRows(thinking, '', '').active, 0);
});

test('every query word must appear in the name or the selector', () => {
  const opus = pickerRows(models, 'opus 5.5', '');
  assert.deepEqual(values(opus), ['opus 5.5', 'amazon-bedrock/anthropic.claude-opus-5-5']);
  assert.equal(opus.active, 1);
  const mantle = pickerRows(models, 'MANTLE luna', '');
  assert.deepEqual(values(mantle), ['MANTLE luna', 'bedrock-mantle/openai.gpt-6-luna']);
  assert.equal(mantle.active, 1);
});

test('a free field offers typed text, but Enter keeps a match first', () => {
  assert.deepEqual(plain(pickerRows(cwds, '/srv/new', '/home/me/tmp')), {
    rows: [{ value: '/srv/new', label: 'Use “/srv/new”', hint: null }],
    active: 0,
  });
  const existing = pickerRows(cwds, '/home/me/tmp', '');
  assert.deepEqual(values(existing), ['/home/me/tmp/x', '/home/me/tmp']);
  assert.equal(existing.active, 1);
});

test('a strict field never offers typed text', () => {
  assert.deepEqual(plain(pickerRows(thinking, 'turbo', '')), { rows: [], active: -1 });
  const high = pickerRows(thinking, 'HIGH', '');
  assert.deepEqual(values(high), ['high', 'xhigh']);
  assert.equal(high.active, 0);
});

test('a picker with its own blank choice names it in the list and on the field', () => {
  const labels = (blank) => {
    const cfg = { free: false, blank, fallback: '', options: [pickerOption('Reply')] },
      field = {
        toggleAttribute() {},
        replaceChildren: (content) => {
          field.text = content;
        },
      },
      picker = vm.createContext({
        PICKERS: { 'status-filter': cfg },
        el: (tag, name, content) => content,
        pickerContent: (row) => row.label,
        showQuick() {},
      });
    vm.runInContext(`${functionSource('setPickerValue')}\nglobalThis.setPickerValue = setPickerValue;`, picker);
    picker.setPickerValue('status-filter', '', field);
    return [plain(pickerRows(cfg, '', '').rows)[0].label, field.text];
  };
  assert.deepEqual(labels('All statuses'), ['All statuses', 'All statuses']);
  assert.deepEqual(labels(undefined), ['Default', 'Default']);
});

const effortContext = vm.createContext({});
vm.runInContext(
  `${functionSource('effortRow')}\n${functionSource('effortLevels')}\nObject.assign(globalThis, { effortRow, effortLevels });`,
  effortContext,
);

test('a model with its own efforts offers only those levels', () => {
  const catalog = {
    thinking: ['off', 'low', 'high', 'max'],
    models: [
      { selector: 'opencode-go/deepseek-v4.1-flash', efforts: ['off', 'low', 'high', 'max'] },
      { selector: 'opencode-go/beam-free', efforts: [] },
    ],
  };
  assert.deepEqual(
    [...effortContext.effortLevels(catalog, 'opencode-go/deepseek-v4.1-flash')],
    ['off', 'low', 'high', 'max'],
  );
  assert.deepEqual([...effortContext.effortLevels(catalog, 'opencode-go/beam-free')], []);
});

test('an engine without per-model efforts keeps its whole list', () => {
  const omp = { thinking: ['low', 'high', 'xhigh', 'max'], models: [{ selector: '@smol' }] };
  assert.deepEqual([...effortContext.effortLevels(omp, '@smol')], ['low', 'high', 'xhigh', 'max']);
  assert.deepEqual([...effortContext.effortLevels(omp, '')], ['low', 'high', 'xhigh', 'max']);
});

test('an unchosen model takes the default row efforts', () => {
  const catalog = {
    default: 'opencode-go/deepseek-v4.1-flash',
    thinking: ['off', 'low', 'high', 'max'],
    models: [
      { selector: 'opencode-go/deepseek-v4.1-flash', efforts: ['low', 'high', 'max'] },
      { selector: 'opencode-go/beam-free', efforts: ['low', 'medium', 'high', 'xhigh', 'max'] },
    ],
  };
  assert.deepEqual(
    [...effortContext.effortLevels(catalog, '', catalog.default)],
    ['low', 'high', 'max'],
  );
  assert.deepEqual(
    [...effortContext.effortLevels(catalog, 'opencode-go/beam-free', catalog.default)],
    ['low', 'medium', 'high', 'xhigh', 'max'],
  );
});

const dshEffortContext = vm.createContext({});
vm.runInContext(
  `${functionSource('effortRow')}\n${functionSource('effortLevels')}\n${functionSource('rowLabel')}\n${functionSource('executorEffortDefault')}\n` +
    `Object.assign(globalThis, { effortLevels, rowLabel, executorEffortDefault });`,
  dshEffortContext,
);
// A dsh catalog carries its own efforts per row, and Goal falls back to the execution rows.
const dsh = {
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
  goalRow = dsh.models[1];

test('a blank Goal model and executor offer the goal and execution rows efforts', () => {
  assert.deepEqual(
    [...dshEffortContext.effortLevels(dsh, '', goalRow.selector)],
    ['low', 'high', 'max'],
  );
  assert.deepEqual(
    [...dshEffortContext.effortLevels(dsh, '', dsh.default_executor)],
    ['low', 'high', 'max'],
  );
  assert.deepEqual(
    [...dshEffortContext.effortLevels(dsh, 'magpie-execution/group/hy4', dsh.default_executor)],
    ['high'],
  );
});

test('an execution effort the row does not list names the engine default', () => {
  assert.equal(
    dshEffortContext.executorEffortDefault(dsh, 'magpie-execution/group/hy4', 'dsh'),
    'high',
  );
  assert.equal(
    dshEffortContext.executorEffortDefault(dsh, 'magpie-execution/group/kimi-k3.1', 'dsh'),
    'dsh default',
  );
  assert.equal(
    dshEffortContext.executorEffortDefault(dsh, '', 'dsh'),
    'high',
    'a blank executor takes the execution row level',
  );
});
