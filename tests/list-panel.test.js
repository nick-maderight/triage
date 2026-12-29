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

const node = (tag, props, ...children) => ({
  tag,
  props: typeof props === 'string' ? { class: props } : props || {},
  children: children.flat(Infinity).filter((child) => child != null && child !== false && child !== ''),
});
const findNodes = (value, predicate) =>
  value && typeof value === 'object'
    ? [...(predicate(value) ? [value] : []), ...value.children.flatMap((child) => findNodes(child, predicate))]
    : [];
const hasClass = (name) => (item) => item.props.class?.split(' ').includes(name);

// Loads the named app.js functions with the rest of the page stubbed.
function load(functions, stubs) {
  const context = vm.createContext({ h: node, el: node, ...stubs });
  vm.runInContext(`${functions.map(functionSource).join('\n')}\nObject.assign(globalThis, { ${functions.join(', ')} });`, context);
  return context;
}

test('a list row shows its card after a queue update replaced the card objects', () => {
  const queue = () => ['a', 'b', 'c'].map((id) => ({ id, priority: 5, title: `Card ${id}`, source: { label: 'jobs' } })),
    S = { cards: queue(), idx: 0, deferred: [] };
  let shown;
  const { listPanel } = load(['listPanel'], {
      S,
      $: () => null,
      listMembers: () => S.cards,
      acknowledgeAll() {},
      render: () => (shown = S.cards[S.idx]?.id),
    }),
    rows = findNodes(listPanel(S.cards[0]), hasClass('list-row'));

  S.cards = queue();
  rows[2].props.onclick();
  assert.equal(shown, 'c', 'the pressed row shows its card');
});

test('pending checks sit in the action block, which scrolls with the card', () => {
  const { cardView } = load(['cardView', 'remindRows'], {
      S: { pending: null, shakeId: null, direction: 1, deferred: [] },
      ident: (name, card) => `${name}-${card.id}`,
      block: (card, label, ...children) => (children.some(Boolean) ? node('section', 'action-block', ...children) : null),
      button: (card, name, cls, props, run, label) => node('button', { ...props, class: cls }, label),
      titleRow: () => [],
      prose: () => null,
      listPanel: () => null,
      queueLine: () => null,
      facts: () => null,
      optionsView: () => null,
      noteRow: () => null,
      report: () => null,
      dock: () => null,
      act() {},
    }),
    view = cardView({ id: 'x', kind: 'info', title: 'Done', checks: ['Read the log', 'Open the page'] }, false),
    [scroll] = findNodes(view, hasClass('card-scroll')),
    [action] = findNodes(scroll, hasClass('action-block'));

  assert.equal(findNodes(view, hasClass('remind')).length, 1, 'the card shows its pending checks once');
  assert.equal(findNodes(action, hasClass('remind')).length, 1, 'the pending checks are inside the action block');
});
