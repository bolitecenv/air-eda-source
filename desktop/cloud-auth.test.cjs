const test = require('node:test');
const assert = require('node:assert/strict');
const { renderCallbackPage } = require('./cloud-auth.cjs');

test('renderCallbackPage produces branded self-contained HTML for success, cancel, and invalid states', () => {
  const success = renderCallbackPage('success');
  assert.match(success, /^<!doctype html>/i);
  assert.match(success, /AIR-eda へのログインが完了しました/);
  assert.match(success, /prefers-color-scheme: dark/);
  assert.doesNotMatch(success, /<script/i);

  const cancel = renderCallbackPage('cancel');
  assert.match(cancel, /ログインをキャンセルしました/);
  assert.doesNotMatch(cancel, /<script/i);

  const invalid = renderCallbackPage('invalid');
  assert.match(invalid, /この認証リクエストは無効です/);
  assert.doesNotMatch(invalid, /<script/i);
});
