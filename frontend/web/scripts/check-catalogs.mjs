// No running editor required. Run from frontend/web.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';

const load = (path) => JSON.parse(readFileSync(path, 'utf8'));
const codes = Object.keys(load('src/locales/languages.json')).sort();
const menus = load('../../desktop/menus.json');
assert.deepEqual(Object.keys(menus).sort(), codes);
const base = load('src/locales/en.json');
const fields = (text) => (text.match(/\{\d+\}|\$\d+/g) ?? []).sort();

function check(code, table, reference) {
  assert.deepEqual(Object.keys(table).sort(), Object.keys(reference).sort(), code + ' key mismatch');
  for (const [key, value] of Object.entries(table)) {
    const name = code + ' ' + key;
    assert(typeof value === 'string', name);
    // Japanese and Chinese counters are intentionally omitted in English.
    assert(value.trim() || (code === 'en' && key === 'ui.value'), name);
    if (code !== 'ja') assert(!/[ぁ-ゟァ-ヿ]/u.test(value), name + ' contains kana');
    if (code === 'en') assert(!/\p{Script=Han}/u.test(value), name + ' contains Han characters');
    // Some Japanese sentences take an extra noun or a different, inflected argument.
    if (code !== 'ja' || key.startsWith('diagnosis.')) {
      assert.deepEqual(fields(value), fields(reference[key]), name + ' placeholders');
    }
  }
}
for (const code of codes) {
  check(code, load('src/locales/' + code + '.json'), base);
  check(code, menus[code], menus.en);
}
function scan(dir) {
  for (const item of readdirSync(dir, { withFileTypes: true })) {
    const file = join(dir, item.name);
    if (item.isDirectory()) scan(file);
    else if (/\.tsx?$/.test(file) && !file.includes('.test.')) {
      const src = readFileSync(file, 'utf8');
      for (const [, key] of src.matchAll(
        /['"]((?:ui|library|shortcut|theme|via|analysis|manufacturing|folder|meander|simulation|silk)\.[a-zA-Z_0-9.-]+)['"]/g,
      )) {
        assert(Object.hasOwn(base, key), file + ' unknown UI key: ' + key);
      }
    }
  }
}
scan('src');
console.log(
  codes.join(', '),
  Object.keys(base).length,
  'editor keys and',
  Object.keys(menus.en).length,
  'menu keys per language',
);
