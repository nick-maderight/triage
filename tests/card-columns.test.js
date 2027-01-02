const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const app = fs.readFileSync(path.join(__dirname, '..', 'ui', 'app.js'), 'utf8');
const markedSource = fs.readFileSync(path.join(__dirname, '..', 'ui', 'marked.js'), 'utf8');
const functionSource = (name) => {
  const source = app.match(new RegExp(`^  function ${name}\\([^\\n]*\\) \\{[\\s\\S]*?^  \\}`, 'm'))?.[0];
  assert.ok(source, `app.js defines ${name}`);
  return source;
};
const slice = (from, to) => {
  const start = app.indexOf(from);
  const end = app.indexOf(to, start);
  assert.ok(start >= 0 && end > start, `app.js holds ${from.trim()}`);
  return app.slice(start, end);
};

function classList() {
  const names = new Set();
  return {
    contains: (name) => names.has(name),
    toggle: (name, on) => (on ? names.add(name) : names.delete(name)),
    list: names,
  };
}

// Evidence and action columns inside a 500px card body. When both panes scroll, their content is owned by each
// pane's scrollTop. Otherwise one scroller owns the evidence's place.
function fixture(evidenceHeight, railHeight, position = 'sticky') {
  const scroll = { clientHeight: 500, scrollTop: 0, classList: classList() };
  const pane = (height) => ({
    scrollHeight: height,
    scrollTop: 0,
    classList: classList(),
    get lastElementChild() {
      return {
        getBoundingClientRect: () => ({
          bottom: height - (scroll.classList.contains('panes') ? this.scrollTop : scroll.scrollTop),
        }),
      };
    },
  });
  const evidence = pane(evidenceHeight);
  const rail = pane(railHeight);
  scroll.children = [evidence, rail];
  scroll.getBoundingClientRect = () => ({ bottom: 500 });
  const context = vm.createContext({
    $: (selector) => (selector === '.card-scroll' ? scroll : null),
    getComputedStyle: () => ({ position }),
  });
  vm.runInContext(`${functionSource('layoutColumns')}\nglobalThis.layoutColumns = layoutColumns;`, context);
  return { scroll, evidence, rail, layout: context.layoutColumns };
}

test('two long columns become panes and each shows its own More below cue', () => {
  const { scroll, evidence, rail, layout } = fixture(1500, 1500);
  layout();
  assert.ok(scroll.classList.contains('panes'), 'both long columns scroll on their own');
  assert.ok(evidence.classList.contains('runs-on'), 'the evidence cue shows');
  assert.ok(rail.classList.contains('runs-on'), 'the rail cue shows');

  rail.scrollTop = 1000;
  layout();
  assert.equal(rail.classList.contains('runs-on'), false, 'the rail cue ends at the bottom');
  assert.ok(evidence.classList.contains('runs-on'), 'the evidence cue stays');

  evidence.scrollTop = 1000;
  layout();
  assert.equal(evidence.classList.contains('runs-on'), false, 'the evidence cue ends at the bottom');
});

test('one long column leaves the card body as one scroller and shows one cue', () => {
  const shortEvidence = fixture(1500, 300);
  shortEvidence.layout();
  assert.equal(shortEvidence.scroll.classList.contains('panes'), false);
  assert.ok(shortEvidence.evidence.classList.contains('runs-on'));
  assert.equal(shortEvidence.rail.classList.contains('runs-on'), false);

  const shortRail = fixture(300, 1500);
  shortRail.layout();
  assert.equal(shortRail.scroll.classList.contains('panes'), false);
  assert.equal(shortRail.evidence.classList.contains('runs-on'), false);
  assert.ok(shortRail.rail.classList.contains('runs-on'));
});

test('stacked columns never switch to panes', () => {
  const { scroll, evidence, rail, layout } = fixture(1500, 1500, 'static');
  layout();
  assert.equal(scroll.classList.contains('panes'), false);
  assert.equal(evidence.classList.contains('runs-on'), false);
  assert.equal(rail.classList.contains('runs-on'), false);
});

test('switching panes carries the evidence place across scrollers', () => {
  const { scroll, evidence, rail, layout } = fixture(1500, 300);
  scroll.scrollTop = 200;
  layout();
  rail.scrollHeight = 900;
  layout();
  assert.ok(scroll.classList.contains('panes'));
  assert.equal(evidence.scrollTop, 200, 'the evidence keeps its place when panes start');
  rail.scrollHeight = 300;
  layout();
  assert.equal(scroll.classList.contains('panes'), false);
  assert.equal(scroll.scrollTop, 200, 'the body keeps the place when panes end');
});

function node(tag, props = {}, ...children) {
  return {
    tag,
    props: typeof props === 'string' ? { class: props } : props,
    children: children.flat(Infinity).filter((child) => child != null && child !== false && child !== ''),
  };
}

function findNodes(value, predicate, found = []) {
  if (Array.isArray(value)) for (const child of value) findNodes(child, predicate, found);
  else if (value && typeof value === 'object') {
    if (predicate(value)) found.push(value);
    for (const child of value.children || []) findNodes(child, predicate, found);
  }
  return found;
}

test('an info card puts every evidence block in the left column beside the note', () => {
  const card = {
      id: 'info',
      kind: 'info',
      title: 'Done: parser split',
      body: 'Shipped the parser split.',
      files: ['/tmp/report.md'],
      star: { situation: 'The parser was slow.', task: 'Split it.' },
    },
    context = vm.createContext({
      S: { pending: null, shakeId: null, direction: 1, openBlocks: new Set() },
      h: node,
      el: (tag, props, ...children) => node(tag, props || {}, ...children),
      ident: (name, item) => `${name}-${item.id}`,
      queueLine: () => null,
      titleRow: () => [node('h2', { id: 'card-title' }, card.title)],
      facts: () => null,
      listPanel: () => null,
      remindRows: () => null,
      optionsView: () => null,
      noteRow: () => null,
      dock: () => null,
      report: (item) => node('div', 'report-wrap', item.body),
      button: () => node('button'),
      toggleBlock() {},
      noteRow: () => node('div', 'note', 'Note'),
    });
  vm.runInContext(markedSource, context);
  vm.runInContext(
    `${slice('  const heading =', '  const recIndex =')}${slice('  const prose =', '  function titleRow')}` +
      `${functionSource('cardView')}\nglobalThis.cardView = cardView;`,
    context,
  );
  const [scroll] = findNodes(context.cardView(card, false), (item) => item.props?.class?.includes('card-scroll'));
  assert.equal(scroll.children.length, 2, 'the card body holds two columns');
  const [evidence, action] = scroll.children;
  assert.equal(evidence.props.class, 'evidence', 'all evidence sits in one left column');
  assert.equal(findNodes(evidence, (item) => item.tag === 'section').length, 4, 'Files, Situation, Task and Reply');
  assert.ok(action.props.class.includes('action-block'), 'the note sits in the action rail');
});
