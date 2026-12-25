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

test('text can be read in both themes', () => {
  const css = read('settings.css');
  const tokens = block => Object.fromEntries([...block.matchAll(/--([\w-]+): hsl\(([\d.]+) ([\d.]+)% ([\d.]+)%\)/g)].map(m => [m[1], m.slice(2).map(Number)]));
  const dark = tokens(css.match(/^:root \{([^}]*)\}/m)[1]), light = { ...dark, ...tokens(css.match(/^:root\[data-theme="light"\] \{([^}]*)\}/m)[1]) };
  const luminance = ([h, s, l]) => {
    const part = n => { const k = (n + h / 30) % 12, c = l / 100 - s / 100 * Math.min(l, 100 - l) / 100 * Math.max(-1, Math.min(k - 3, 9 - k, 1)); return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * part(0) + 0.7152 * part(8) + 0.0722 * part(4);
  };
  for (const [name, theme] of Object.entries({ dark, light })) {
    for (const text of ['text', 'text-2', 'text-3', 'accent', 'ok', 'warn', 'crit']) {
      for (const ground of ['bg', 'bg-raised', 'surface', 'surface-2', 'surface-3']) {
        const [a, b] = [luminance(theme[text]), luminance(theme[ground])], ratio = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
        assert.ok(ratio >= 4.5, `${name}: ${text} on ${ground} is ${ratio.toFixed(2)}`);
      }
    }
  }
});
