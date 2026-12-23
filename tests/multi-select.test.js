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

function node(tag, props, ...children) {
  return {
    tag,
    props: typeof props === 'string' ? { class: props } : props || {},
    children: children.flat(Infinity).filter((child) => child != null && child !== false && child !== ''),
  };
}

function find(value, id) {
  if (Array.isArray(value)) return value.map((child) => find(child, id)).find(Boolean);
  if (!value || typeof value !== 'object') return undefined;
  return value.props?.id === id ? value : find(value.children || [], id);
}

// Runs the real question and review steps over one card and records what Send posts.
function open(card) {
  const sent = [],
    state = { drafts: new Map(), pending: null, shownId: card.id },
    helpers = app.slice(app.indexOf('  const heading ='), app.indexOf('  const recIndex =')),
    functions = [
      'otherAllowed',
      'draft',
      'optionsView',
      'questionView',
      'reviewView',
      'checkedRows',
      'toggleRow',
      'answerChecked',
      'pickStep',
      'answerStep',
      'goStep',
      'sendAnswers',
      'primaryStep',
      'otherRow',
      'toggleOther',
      'sendOther',
    ].map(functionSource),
    context = vm.createContext({
      S: state,
      snapshot: () => ({}),
      announce() {},
      toast(message) {
        throw new Error(message);
      },
      act: (_card, action, body) => sent.push({ action, body }),
      render() {},
      micButton: () => null,
      $: () => null,
      ident: (name) => name,
      mdInline: (text) => text,
      h: node,
      el: node,
      button: (_card, _action, className, props, onClick, ...children) =>
        node('button', { ...props, class: className, onClick }, ...children),
      focusPrimary() {},
      noteValue: () => null,
    });
  vm.runInContext(`${helpers}\n${functions.join('\n')}\nObject.assign(globalThis, { optionsView, primaryStep });`, context);
  const view = (id) => find(context.optionsView(card), id);
  return {
    view,
    click: (id) => view(id).props.onClick(),
    pressed: () => card.questions[state.drafts.get(card.id).step].options.map((_, i) => view(`opt-${i}`).props['aria-pressed']),
    enter: () => context.primaryStep(card),
    type(text) {
      this.click('other-btn');
      view('other-text').props.oninput({ target: { value: text } });
    },
    answers: () => JSON.parse(JSON.stringify(sent.map(({ action, body }) => [action, body.answers]))),
  };
}

const extras = () => ({
  id: 'ask-1',
  kind: 'ask',
  allow_other: true,
  options: [],
  questions: [
    {
      label: 'Extras',
      question: 'Which extras?',
      multi: true,
      options: [{ label: 'Renata', recommended: true }, { label: 'Megan' }, { label: 'Prints' }],
    },
  ],
});

test('a multi-select question sends the rows left ticked', () => {
  const ui = open(extras());
  ui.view('opt-0');
  assert.deepEqual(ui.pressed(), ['true', 'false', 'false'], 'the preselected row opens ticked');
  ui.click('opt-2');
  ui.click('opt-1');
  ui.click('opt-1');
  assert.deepEqual(ui.pressed(), ['true', 'false', 'true']);
  ui.click('next-question');
  assert.equal(find(ui.view('answer-0'), 'answer-0').children[1].children[0].children[0], 'Renata, Prints');
  ui.click('send-answers');
  assert.deepEqual(ui.answers(), [['answer', [{ options: [0, 2] }]]]);
});

test('a multi-select question goes out with nothing ticked, by the keyboard', () => {
  const ui = open(extras());
  ui.click('opt-0');
  ui.enter();
  assert.equal(ui.view('answer-0').children[1].children[0].children[0], 'Nothing checked');
  ui.enter();
  assert.deepEqual(ui.answers(), [['answer', [{ options: [] }]]]);
});

test('custom text joins the ticked rows of a multi-select question', () => {
  const ui = open(extras());
  ui.view('opt-0');
  ui.type('Frames');
  ui.click('next-question');
  ui.click('send-answers');
  assert.deepEqual(ui.answers(), [['answer', [{ options: [0], text: 'Frames' }]]]);
});
