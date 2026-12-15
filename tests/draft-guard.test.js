const { test } = require('node:test');
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');

test('drafts can submit the plan without handing the executor a filesystem or a shell', async () => {
  const source = readFileSync(join(__dirname, '../src/draft_guard.js'), 'utf8');
  const { default: install } = await import('data:text/javascript,' + encodeURIComponent(source));
  const hooks = {};
  install({ on(event, callback) { hooks[event] = callback; } });
  const guard = hooks.tool_call;
  assert.equal(guard({ toolName: 'write', input: { path: 'local://PLAN.md' } }), undefined);
  for (const [toolName, path] of [['write', '/tmp/output'], ['write', 'local://../output'], ['write', 'xd://other'], ['bash', ''], ['edit', 'local://PLAN.md']]) {
    assert.equal(guard({ toolName, input: { path } }).block, true);
  }
});
