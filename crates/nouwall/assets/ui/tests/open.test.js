// `nouwallctl settings` with the name of a screen, and maybe a wallpaper.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { pass, state, tell } from './stub.js';

const { ui } = await import('../page.js');
const place = () => [ui.tab, ui.selected];

test('a new window opens where it was told to', async () => {
  localStorage.setItem('nouwall.tab', 'about');
  localStorage.setItem('nouwall.sel', 'picture');
  state.open = { screen: 'library', wallpaper: 'video' };
  await import('../settings.js');
  await pass(100);
  assert.deepEqual(place(), ['library', 'video']);
});

test('later states do not move it again', async () => {
  delete state.open;
  tell('open', { screen: 'settings', wallpaper: null });
  tell('state', { ...state });
  assert.deepEqual(place(), ['settings', 'video']);
});

test('an open window goes there too', () => {
  tell('open', { screen: 'library', wallpaper: 'shader' });
  assert.deepEqual(place(), ['library', 'shader']);
  // Removed in the meantime.
  tell('open', { screen: 'library', wallpaper: 'gone' });
  assert.deepEqual(place(), ['library', 'shader']);
});
