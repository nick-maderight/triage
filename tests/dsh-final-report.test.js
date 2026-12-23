const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

const root = path.join(__dirname, '..');
const plugin = import(path.join(root, 'deploy/dsh-final-report.mjs'));

const asked = (text, kind = 'user') => ({ type: 'user/message', data: { source: { kind }, content: [{ type: 'text', text }] } });
const replied = (text) => ({ type: 'assistant/message', data: { message: { content: [{ type: 'reasoning', text: 'thinking' }, { type: 'text', text }] } } });

const BRIEF = 'Fix the thing.\n\nThe first line is `ENVOY_STATUS: complete`.';
const GOAL = `Carry out the brief. End your reply with the line TRIAGE_GOAL_DONE on its own line once the whole brief is finished.\n\n${BRIEF}`;
const PLAN = `Plan this task. End the reply with the line TRIAGE_PLAN_READY on its own line.\n\n${BRIEF}`;
const REPORT = 'ENVOY_STATUS: complete\nR: Shipped.';
const BURIED = `Here is the outcome.\n\n${REPORT}`;

test('a report triage cannot read is asked for again', async () => {
  const { reportRequest } = await plugin;
  assert.match(reportRequest([asked(BRIEF), replied(BURIED)]), /first line is `ENVOY_STATUS: complete`/);
  assert.match(reportRequest([asked(BRIEF), replied('S: Asked.\nR: Shipped.')]), /send the whole final report again/);
  assert.ok(!reportRequest([asked(BRIEF), replied(BURIED)]).includes('TRIAGE_GOAL_DONE'));
  assert.match(reportRequest([asked(GOAL), replied(`${BURIED}\nTRIAGE_GOAL_DONE`)]), /TRIAGE_GOAL_DONE on its own line\.$/);
});

test('a readable report is left alone', async () => {
  const { reportRequest } = await plugin;
  for (const report of [REPORT, `\n${REPORT}`, '**ENVOY_STATUS: agent-done**\nPush open.', '`ENVOY_STATUS: incomplete`', '**ENVOY_STATUS:** complete']) {
    assert.equal(reportRequest([asked(BRIEF), replied(report)]), undefined, report);
  }
  assert.ok(reportRequest([asked(BRIEF), replied('ENVOY_STATUS: completed\nx')]));
});

test('a session is asked once for each prompt', async () => {
  const { reportRequest } = await plugin;
  const again = [asked(BRIEF), replied(BURIED), asked('Send it again.', 'triage-final-report'), replied(BURIED)];
  assert.equal(reportRequest(again), undefined);
  assert.ok(reportRequest([...again, asked(BRIEF), replied(BURIED)]));
});

test('replies that owe no report are left alone', async () => {
  const { reportRequest } = await plugin;
  assert.equal(reportRequest([asked(PLAN), replied('1. Fix it.\nTRIAGE_PLAN_READY')]), undefined);
  assert.equal(reportRequest([asked(GOAL), replied('Halfway there.')]), undefined);
  assert.equal(reportRequest([asked('What time is it?'), replied('Noon.')]), undefined);
  assert.equal(reportRequest([asked(BRIEF), replied(REPORT), asked('Which file was it?'), replied('main.rs')]), undefined);
});

test('the plugin steers the main session and leaves its subagents alone', async () => {
  const { apply } = await plugin;
  const stopping = {};
  apply({ on: (name, run) => { stopping[name] = run; } });
  const sent = (origin) => {
    const steered = [];
    stopping['agent/turn-stopping']({
      agent: { session: { header: { origin }, snapshotEvents: () => [asked(BRIEF), replied(BURIED)] }, steer: (message) => steered.push(message) },
    });
    return steered;
  };
  assert.equal(sent('subagent').length, 0);
  const [message] = sent('user');
  assert.equal(message.role, 'user');
  assert.equal(message.source.kind, 'triage-final-report');
});

test('the prompts the plugin reads still carry the wording it looks for', () => {
  const track = fs.readFileSync(path.join(root, 'src/cards/dsh_track.rs'), 'utf8');
  assert.ok(track.includes('End the reply with the line {PLAN_MARKER}') && track.includes('PLAN_MARKER: &str = "TRIAGE_PLAN_READY"'));
  assert.ok(track.includes('End your reply with the line {GOAL_MARKER}') && track.includes('GOAL_MARKER: &str = "TRIAGE_GOAL_DONE"'));
});

test('a planner row leaves dsh room to compact and sends its effort', () => {
  const overlay = JSON.parse(fs.readFileSync(path.join(root, 'deploy/dsh-models.patch.json'), 'utf8'));
  const { models } = overlay.find((entry) => entry.id === 'llm-pi-ai').config.providers['magpie-planner'];
  for (const id of ['group/planner-ok', 'group/planner-top']) {
    const row = models.find((model) => model.id === id);
    assert.ok(row.contextWindow > 3 * row.maxTokens, id);
    assert.equal(row.compat.forceAdaptiveThinking, true, id);
  }
});
