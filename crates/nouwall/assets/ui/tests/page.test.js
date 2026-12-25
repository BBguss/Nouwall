// Checks that need no browser: every text, icon and element the page asks for exists.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { test } from 'node:test';
import { STRINGS } from '../strings.js';

const dir = new URL('../', import.meta.url);
const read = name => readFileSync(new URL(name, dir), 'utf8');
const html = read('settings.html');
const scripts = Object.fromEntries(readdirSync(dir).filter(f => f.endsWith('.js') && f !== 'strings.js').map(f => [f, read(f)]));
const code = Object.values(scripts).join('\n');
const all = (re, text) => [...text.matchAll(re)].map(m => m[1]);

test('both languages have the same texts', () => {
  assert.deepEqual(Object.keys(STRINGS.id).sort(), Object.keys(STRINGS.en).sort());
  for (const [lang, table] of Object.entries(STRINGS)) {
    for (const [key, text] of Object.entries(table)) {
      assert.ok(text.trim(), `${lang} ${key} is empty`);
      const vars = s => all(/\{(\w+)\}/g, s).sort();
      assert.deepEqual(vars(text), vars(STRINGS.en[key]), `${lang} ${key} has other placeholders`);
    }
  }
});

test('every text key in use exists', () => {
  const used = [
    ...all(/data-i18n(?:-html|-title|-placeholder|-aria)?="([^"$]+)"/g, html + code),
    ...all(/\btx?\('([^']+)'[,)]/g, code),
  ];
  assert.ok(used.length > 100);
  assert.deepEqual([...new Set(used)].filter(k => !(k in STRINGS.en)), []);
});

test('no text is left over', () => {
  // Keys put together in the code: t('sort.' + k), t(`fit.${k}.long`)
  const parts = [...all(/'([\w.]+\.)' \+/g, code), ...all(/`([\w.]+\.)\$\{/g, code)];
  const unused = Object.keys(STRINGS.en).filter(k => !code.includes(`'${k}'`) && !html.includes(`"${k}"`) && !parts.some(p => k.startsWith(p)));
  assert.deepEqual(unused, []);
});

test('every icon in use exists', () => {
  const have = new Set(all(/<symbol id="i-([\w-]+)"/g, html));
  const used = [...all(/href="#i-([\w-]+)"/g, html + code), ...all(/\bicon\('([\w-]+)'/g, code)];
  assert.deepEqual([...new Set(used)].filter(i => !have.has(i)), []);
});

test('every element a script looks up by id exists', () => {
  const have = new Set([...all(/\bid="([\w-]+)"/g, html + code), ...all(/\.id = '([\w-]+)'/g, code)]);
  const used = [...all(/\$\('#([\w-]+)/g, code), ...all(/getElementById\('([\w-]+)'/g, code)];
  assert.deepEqual([...new Set(used)].filter(i => !have.has(i) && !i.endsWith('-')), []);
});

test('no emoji in the page', () => {
  for (const [name, text] of Object.entries({ ...scripts, 'settings.html': html, 'strings.js': read('strings.js') })) {
    assert.ok(!/\p{Extended_Pictographic}/u.test(text), name);
  }
});
