// The rules of the page that need no browser.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import * as L from '../logic.js';

const shader = {
  id: 'lines', kind: 'shader', title: 'Lines', tags: ['calm', 'blue'], added: 3, can_adjust: true, display: { zoom: 1 }, adjust: {}, motion: {}, playback: {}, values: { speed: 2 }, errors: [],
  params: [
    { name: 'speed', kind: 'float', default: 1, min: 0, max: 4 },
    { name: 'tint', kind: 'color', default: '#112233' },
    { name: 'glow', kind: 'bool', default: true },
    { name: 'mode', kind: 'choice', default: 1, options: ['a', 'b'] },
  ],
};
const video = { id: 'city', kind: 'video', title: 'City 10', tags: [], added: 5, display: { fit: 'contain' }, playback: { speed: 1 }, params: [], values: {}, errors: [] };
const show = { id: 'trip', kind: 'image', title: 'City 9', tags: ['calm'], added: 1, favourite: true, slideshow: { folder: '.', interval_seconds: 60, order: 'shuffle', subfolders: false }, display: {}, params: [], values: {}, errors: [], can_adjust: true };
const text = e => ({ title: e.title, description: '' });

test('kinds and tabs', () => {
  assert.equal(L.kindOf(show), 'slideshow');
  assert.deepEqual(L.tabsOf(shader), ['params', 'colour', 'display', 'source']);
  assert.deepEqual(L.tabsOf({ ...shader, params: [] }), ['colour', 'display', 'source']);
  assert.deepEqual(L.tabsOf(video), ['playback', 'display']);
  assert.equal(L.tabsOf(show)[0], 'slides');
});

test('only what changed is sent, and defaults are sent as nothing', () => {
  const draft = L.draftOf(shader);
  assert.equal(draft.values.speed, 2);
  assert.equal(draft.values.mode, 1);
  assert.deepEqual(L.changesOf(shader, draft), {});
  const edited = { ...draft, values: { ...draft.values, speed: 1, glow: false }, display: { ...draft.display, zoom: 1.5 } };
  const change = L.changesOf(shader, edited);
  assert.deepEqual(Object.keys(change).sort(), ['display', 'values']);
  assert.equal(change.values.glow, false);
  assert.equal(change.values.speed, null, 'back to the default');
  assert.equal(change.display.zoom, 1.5);
});

test('reset leads to the defaults and counts as a change', () => {
  const clean = L.cleared(shader);
  assert.equal(clean.values.speed, 1);
  assert.deepEqual(Object.keys(L.changesOf(shader, clean)), ['values']);
});

test('bad saved values fall back to the default', () => {
  const [speed, tint, glow, mode] = shader.params;
  assert.equal(L.paramValue(speed, 99), 4);
  assert.equal(L.paramValue(speed, 'x'), 1);
  assert.equal(L.paramValue(tint, 'red'), '#112233');
  assert.equal(L.paramValue(glow, undefined), true);
  assert.equal(L.paramValue(mode, 7), 1);
});

test('search, filters and order', () => {
  const lib = [shader, video, show], ids = q => L.find(lib, q, text).map(e => e.id);
  assert.deepEqual(ids({ sort: 'added' }), ['city', 'lines', 'trip']);
  assert.deepEqual(ids({ sort: 'title' }), ['trip', 'city', 'lines'], 'City 9 comes before City 10');
  assert.deepEqual(ids({ sort: 'kind' }), ['lines', 'city', 'trip']);
  assert.deepEqual(ids({ text: 'CITY 1' }), ['city']);
  assert.deepEqual(ids({ tags: ['calm', 'blue'] }), ['lines']);
  assert.deepEqual(ids({ kind: 'image' }), [], 'a slideshow has its own type');
  assert.deepEqual(ids({ kind: 'slideshow', favourites: true }), ['trip']);
  assert.deepEqual(L.tagCounts(lib), [['calm', 2], ['blue', 1]]);
});

test('tags are cleaned like in the app', () => {
  assert.equal(L.cleanTag('  #Deep   Blue '), 'deep blue');
  assert.equal(L.cleanTag('a,b'), 'a b');
  assert.equal(L.cleanTag('x'.repeat(50)).length, 30);
});

test('trim keeps half a second between start and end', () => {
  const p = { speed: 1, start: 0, end: null };
  assert.equal(L.trimmed(p, 'start', 4, 10).start, 4);
  assert.ok(L.trimmed(p, 'start', 99, 10).start <= 9.5);
  assert.equal(L.trimmed(p, 'start', -3, 10).start, 0);
  assert.equal(L.trimmed(p, 'end', 10, 10).end, null, 'the whole rest is stored as nothing');
  assert.ok(L.trimmed({ ...p, start: 5 }, 'end', 1, 10).end > 5);
  assert.equal(L.mmss(75.25), '1:15.3');
});

test('the part of the source around an error', () => {
  const lines = L.excerpt('a\nb\nc\nd\ne\nf\ng\nh', 5, 2);
  assert.deepEqual(lines, [[3, 'c'], [4, 'd'], [5, 'e'], [6, 'f'], [7, 'g']]);
  assert.equal(L.excerpt('a', 9).length <= 1, true);
});

test('pictures are placed like on the desktop', () => {
  const d = L.DEFAULTS.display;
  const cover = L.place(d, 1000, 1000, 1920, 1080);
  assert.equal(Math.round(cover.w), 1920);
  assert.equal(Math.round(cover.h), 1920);
  const contain = L.place({ ...d, fit: 'contain' }, 1000, 1000, 1920, 1080);
  assert.equal(Math.round(contain.w), 1080);
  assert.deepEqual(L.renderSize({ ...d, resolution: 540 }, 1920, 1080), [960, 540]);
});
