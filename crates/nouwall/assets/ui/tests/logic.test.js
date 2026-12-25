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
  assert.deepEqual(L.tabsOf(video), ['playback', 'display'], 'an engine that cannot do it says so');
  assert.deepEqual(L.tabsOf({ ...video, can_adjust: true }), ['playback', 'colour', 'display']);
  assert.equal(L.tabsOf(show)[0], 'slides');
});

test('a blur that is not drawn does not show in the preview', () => {
  const a = { ...L.DEFAULTS.adjust, dim: 0.5, blur: 2 };
  assert.equal(L.cssFilter(L.shownAdjust({ can_blur: true }, a), 1000), 'brightness(0.5) blur(20px)');
  assert.equal(L.cssFilter(L.shownAdjust({ can_blur: false }, a), 1000), 'brightness(0.5)');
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

test('unsaved edits follow a shader that was edited', () => {
  const draft = L.draftOf(shader), edited = { ...draft, values: { ...draft.values, speed: 3, mode: 0 }, display: { ...draft.display, zoom: 1.5 } };
  assert.equal(L.fitted(shader, edited), edited, 'the same object, so nothing is drawn again');
  const [speed, tint] = shader.params, width = { name: 'width', kind: 'float', default: 0.5, min: 0, max: 1 };
  const now = L.fitted({ ...shader, params: [{ ...speed, max: 2 }, tint, width] }, edited);
  assert.deepEqual(now.values, { speed: 2, tint: '#112233', width: 0.5 });
  assert.equal(now.display.zoom, 1.5);
  assert.equal(L.fitted({ ...shader, params: null }, edited), edited, 'a file that cannot be read right now takes nothing away');
});

test('a wallpaper that was removed is told apart from a new one with its id', () => {
  const before = [{ id: 'a', added: 1 }, { id: 'b', added: 1 }, { id: 'c', added: 1 }];
  assert.deepEqual(L.replaced(before, [{ id: 'a', added: 1 }, { id: 'c', added: 7 }, { id: 'd', added: 7 }]), ['b', 'c']);
  assert.deepEqual(L.replaced([], before), []);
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
  const used = { city: 5, trip: 9 }, names = L.find(lib.map(e => ({ ...e, used: used[e.id] })), { sort: 'used' }, text).map(e => e.id);
  assert.deepEqual(names, ['trip', 'city', 'lines'], 'one that was never used comes last');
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

const plan = { mode: 'off', items: ['a', 'b', 'c'], order: 'sequence', interval_minutes: 30, slots: [], light: null, dark: null };

test('a plan that is off remembers how it changes', () => {
  assert.equal(L.editable(plan).kind, 'interval');
  assert.equal(L.editable({ ...plan, items: [], slots: [{ from: '08:00', wallpaper: 'a' }] }).kind, 'time');
  assert.deepEqual(L.planOf(L.editable(plan)), plan);
  assert.equal(L.planOf({ ...L.editable(plan), on: true, kind: 'theme' }).mode, 'theme');
});

test('another way to change starts with the wallpapers at hand', () => {
  const p = L.editable(plan), time = L.withKind(p, 'time');
  assert.deepEqual(time.slots.map(s => s.from), ['00:00', '08:00', '16:00']);
  assert.deepEqual([L.withKind(p, 'theme').light, L.withKind(p, 'theme').dark], ['a', 'b']);
  assert.deepEqual(L.withKind({ ...time, items: [] }, 'interval').items, ['a', 'b', 'c']);
  assert.equal(new Set(L.withKind({ ...p, items: Array.from({ length: 40 }, (_, i) => 'w' + i) }, 'time').slots.map(s => s.from)).size, 24);
});

test('the day from midnight to midnight', () => {
  const slots = [{ from: '20:00', wallpaper: 'night' }, { from: '06:30', wallpaper: 'day' }];
  assert.deepEqual(L.dayParts(slots), [[0, 390, 'night'], [390, 1200, 'day'], [1200, 1440, 'night']]);
  assert.deepEqual(L.dayParts([{ from: '00:00', wallpaper: 'x' }]), [[0, 1440, 'x']]);
  assert.deepEqual(L.dayParts([]), []);
});

test('a new slot gets a time of its own', () => {
  const slots = [];
  for (let i = 0; i < 60; i++) slots.push({ from: L.freeTime(slots), wallpaper: 'x' });
  assert.equal(new Set(slots.map(s => s.from)).size, 60);
  assert.equal(L.freeTime([]), '08:00');
  assert.equal(L.freeTime([{ from: '08:00' }]), '20:00');
  assert.equal(L.freeTime([{ from: '08:00' }, { from: '21:15' }]), '14:30');
});

test('a wallpaper is put into a plan or taken out', () => {
  assert.deepEqual(L.withItem(plan, 'd', true).items, ['a', 'b', 'c', 'd']);
  assert.deepEqual(L.withItem(plan, 'b', true).items, ['a', 'b', 'c'], 'once is enough');
  assert.deepEqual(L.withItem(plan, 'b', false).items, ['a', 'c']);
  assert.equal(L.withItem({ ...plan, mode: 'interval', items: ['a'] }, 'a', false).mode, 'off', 'nothing left to show');
  const draft = { ...L.editable({ ...plan, mode: 'interval', items: ['a'] }), interval_minutes: 60 };
  assert.deepEqual([L.withItem(draft, 'd', true).items, L.withItem(draft, 'd', true).interval_minutes], [['a', 'd'], 60]);
  assert.equal(L.withItem(draft, 'a', false).on, false);
  assert.equal(L.withItem({ ...draft, kind: 'time' }, 'a', false).on, true, 'the times do not need the list');
});

test('moving an item', () => {
  assert.deepEqual(L.moveItem(['a', 'b', 'c'], 0, 2), ['b', 'c', 'a']);
  assert.deepEqual(L.moveItem(['a', 'b', 'c'], 2, 0), ['c', 'a', 'b']);
});

test('program names as the engine compares them', () => {
  for (const [text, name] of [['"C:\\Games\\Foo.EXE"', 'foo.exe'], ['  Bar ', 'bar.exe'], ['a/b.com', 'b.com'], ['', ''], [undefined, '']]) assert.equal(L.programName(text), name);
});

test('which app rules decide something now', () => {
  const pause = { enabled: true, program: 'Game', action: 'pause' }, mute = { enabled: true, program: 'call.exe', action: 'mute' };
  const swap = { enabled: true, program: 'cad.exe', action: 'switch', wallpaper: 'x' };
  const monitors = showing => [{ showing: null }, { showing: { source: { kind: 'none' }, muted: false, ...showing } }];
  const active = (r, showing, rules = [r]) => L.ruleActive(r, rules, monitors(showing));
  assert.equal(active(pause, { paused_by: 'game.exe' }), true);
  assert.equal(active({ ...pause, enabled: false }, { paused_by: 'game.exe' }), false);
  assert.equal(active(pause, { paused_by: 'other.exe' }), false);
  assert.equal(active(swap, { wallpaper: 'x', source: { kind: 'app', program: 'cad.exe' } }), true);
  assert.equal(active(swap, { wallpaper: 'y', source: { kind: 'app', program: 'cad.exe' } }), false);
  assert.equal(active(mute, { muted: true }), true);
  assert.equal(active(mute, { muted: true }, [mute, { ...mute, program: 'b' }]), false, 'nobody knows which one it is');
});

test('pressed keys become a hotkey the engine understands', () => {
  const press = (code, key, mods = '') => L.hotkeyOf({ code, key, ctrlKey: mods.includes('c'), altKey: mods.includes('a'), shiftKey: mods.includes('s'), metaKey: mods.includes('w') });
  assert.deepEqual(press('ControlLeft', 'Control', 'c'), {});
  assert.deepEqual(press('ArrowRight', 'ArrowRight', 'cas'), { keys: 'Ctrl+Alt+Shift+Right' });
  assert.deepEqual(press('KeyQ', 'a', 'c'), { keys: 'Ctrl+A' }, 'a French keyboard');
  assert.deepEqual(press('KeyE', '€', 'ca'), { keys: 'Ctrl+Alt+E' });
  assert.deepEqual(press('Digit1', '!', 'cs'), { keys: 'Ctrl+Shift+1' });
  assert.deepEqual(press('Numpad5', '5', 'w'), { keys: 'Win+Numpad5' });
  assert.deepEqual(press('F9', 'F9'), { keys: 'F9' });
  assert.deepEqual(press('KeyA', 'A', 's'), { why: 'modifier' });
  assert.deepEqual(press('Slash', '/', 'c'), { why: 'key' });
});

test('hotkeys are shown in one way', () => {
  assert.equal(L.hotkeyText('Ctrl+Alt+Shift+Right'), 'Ctrl + Alt + Shift + Right');
  assert.equal(L.hotkeyText(' alt+ control +pageup'), 'Ctrl + Alt + PageUp');
  assert.equal(L.hotkeyText('win+p'), 'Win + P');
  assert.equal(L.hotkeyText(''), '');
});

test('the monitors as one area', () => {
  const ms = [{ x: 0, y: 0, width: 2560, height: 1440, refresh_hz: 144 }, { x: -1080, y: -240, width: 1080, height: 1920, refresh_hz: 60 }];
  assert.deepEqual(L.totalArea(ms), { x: -1080, y: -240, width: 3640, height: 1920 });
  assert.equal(L.hzRange(ms), '60 - 144 Hz');
  assert.equal(L.hzRange([ms[0]]), '144 Hz');
});

test('the same on all monitors', () => {
  const state = (a, b, mode = 'off') => ({ monitors: [{ wallpaper: a }, { wallpaper: b }], page: { monitors: [{ plan: { mode: 'off' } }, { plan: { mode } }] } });
  assert.equal(L.sameEverywhere(state('x', 'x')), true);
  assert.equal(L.sameEverywhere(state('x', 'y')), false);
  assert.equal(L.sameEverywhere(state(null, null)), false);
  assert.equal(L.sameEverywhere(state('x', 'x', 'time')), false, 'it changes later');
});

test('a new state waits while something is held or typed', () => {
  let busy = false, asked = 0;
  const used = [], g = L.gate(() => busy, s => used.push(s), () => asked++);
  g.offer('a'); g.check();
  assert.deepEqual([used, asked], [['a'], 0]);
  busy = true; g.offer('b'); g.offer('c'); g.check();
  assert.deepEqual([used, asked], [['a'], 0], 'nothing is drawn now');
  busy = false; g.check(); g.check();
  assert.deepEqual([used, asked], [['a'], 1], 'asked for once, because what was held is old by now');
  busy = true; g.offer('d'); busy = false; g.offer('e'); g.check();
  assert.deepEqual([used, asked], [['a', 'e'], 1], 'a newer one came anyway');
});

test('two readings give frames and frame time', () => {
  const f = (monitor, frames, late) => ({ monitor, frames, late });
  const a = { at: 1000, frames: [f(0, 100, 2), f(1, 900, 9), f(2, 40, 0)] }, b = { at: 2000, frames: [f(0, 150, 3), f(1, 5, 0), f(2, 40, 0), f(3, 7, 0)] };
  assert.deepEqual(L.measured(a, b), { 0: { frames: 50, late: 1, fps: 50, ms: 20 }, 2: { frames: 0, late: 0, fps: 0, ms: null } }, 'a new wallpaper has nothing to compare with');
  assert.equal(L.measured(a, a), null);
});

test('the chart fits the frame limit and the values', () => {
  const s = L.chartScale([16, 17], 60);
  assert.deepEqual(s.lines.map(Math.round), [0, 17]);
  assert.ok(s.max > 17 && s.limit > 16 && s.limit < 17);
  for (const [values, fps] of [[[200, 16], 60], [[40], 0], [[33.4], 30], [[1000], 144]]) {
    const { max, lines } = L.chartScale(values, fps);
    assert.ok(max >= Math.max(...values) && lines.length >= 2 && lines.length <= 6 && lines.at(-1) <= max, JSON.stringify([values, fps, max, lines]));
  }
});

test('a pause leaves a gap in the line', () => {
  assert.equal(L.linePath([[0, 1], [10, 2.25], null, [30, 4], [40, 5]]), 'M0.0 1.0L10.0 2.3M30.0 4.0L40.0 5.0');
  assert.equal(L.linePath([null]), '');
});
