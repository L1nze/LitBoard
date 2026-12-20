'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const { buildBaseline, baselinePath } = require('../scripts/rust-migration-baseline.js');

test('Rust migration protocol baseline stays equal to current Electron contract', () => {
  const expected = JSON.parse(fs.readFileSync(baselinePath, 'utf8'));
  const actual = buildBaseline();
  assert.deepEqual(actual, expected);
  assert.equal(actual.protocolVersion, 1);
  assert.equal(actual.counts.invoke, 139);
  assert.equal(actual.counts.handlers, 139);
  assert.deepEqual(actual.parity.invokeWithoutHandler, []);
  assert.deepEqual(actual.parity.handlerWithoutInvoke, []);
  assert.deepEqual(actual.parity.duplicateHandlers, []);
});
