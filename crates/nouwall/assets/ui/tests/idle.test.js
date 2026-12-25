// What the page costs while nobody touches it: frames, timers and new markup on every
// screen. A preview may move, slowly, and only while somebody can look at it.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';
import { display, forget, happen, pass, seen, state, tell } from './stub.js';
await import('../settings.js');
const { actions } = await import('../page.js');
const { select } = await import('../library.js');
const { openPlaylist } = await import('../playlists.js');

const SECOND = 1000, MINUTE = 60 * SECOND;
const open = tab => actions.tab({ dataset: { tab } });
/** The page after everything it does once is done. */
async function rested(show) {
  tell('window', { front: true, covered: false });
  show();
  await pass(20 * SECOND);
  forget();
}
const stage = () => document.querySelector('#viewport');
const moving = () => stage().children[0];

const SCREENS = {
  library: () => { open('library'); select('picture'); },
  playlists: () => openPlaylist(0), monitors: () => open('monitors'), settings: () => open('settings'), about: () => open('about'),
  hardware: () => { open('hardware'); actions.hwTab({ dataset: { v: 'device' } }); },
};
for (const [name, show] of Object.entries(SCREENS)) {
  test(`${name}: nothing happens without a moving preview`, async () => {
    await rested(show);
    await pass(10 * MINUTE);
    assert.deepEqual(seen, { frames: 0, timers: 0, painted: 0, draws: 0, calls: [] });
  });
}

test('playlists: the mark for "now" moves once a minute', async () => {
  await rested(() => openPlaylist(1));
  await pass(10 * MINUTE);
  assert.equal(seen.timers, 10);
  assert.equal(seen.frames, 0);
  await rested(() => open('about'));
  await pass(10 * MINUTE);
  assert.ok(seen.timers <= 1);
  assert.equal(seen.painted, 0);
});

test('performance: one reading a second, and none once it is closed', async () => {
  await rested(() => { open('hardware'); actions.hwTab({ dataset: { v: 'perf' } }); });
  await pass(MINUTE);
  assert.deepEqual([seen.frames, seen.calls.length], [0, 60]);
  await rested(() => open('monitors'));
  await pass(MINUTE);
  assert.deepEqual([seen.timers, seen.calls], [0, []]);
  // The minute from before is still there.
  await rested(() => open('hardware'));
  tell('window', { front: true, covered: true });
  await pass(5 * SECOND);
  forget();
  await pass(MINUTE);
  assert.deepEqual([seen.timers, seen.calls], [0, []]);
  tell('window', { front: true, covered: false });
  await pass(10 * SECOND);
  assert.equal(seen.calls.length, 11);
  actions.hwTab({ dataset: { v: 'device' } });
});

const kind = id => () => { open('library'); select(id); };
for (const hz of [60, 144]) {
  test(`a preview draws at most 30 frames a second at ${hz} Hz`, async () => {
    display(hz);
    for (const id of ['shader', 'moving']) {
      await rested(kind(id));
      await pass(10 * SECOND);
      assert.ok(seen.frames > 240 && seen.frames <= 300, `${id}: ${seen.frames} frames in 10 seconds`);
      assert.ok(seen.painted <= seen.frames, `${id}: painted ${seen.painted} times`);
      if (id === 'shader') assert.deepEqual([seen.draws, seen.painted], [seen.frames, 0]);
    }
    // The browser moves these by itself.
    for (const id of ['video', 'web']) {
      await rested(kind(id));
      await pass(10 * SECOND);
      assert.deepEqual([seen.frames, seen.timers, seen.painted], [0, 0, 0], id);
    }
    display(60);
  });
}

test('a picture that cannot be shown does not move', async () => {
  await rested(kind('broken'));
  await pass(MINUTE);
  assert.deepEqual([seen.frames, seen.timers], [0, 0]);
});

test('a moving picture is only shifted, not drawn again', async () => {
  await rested(kind('moving'));
  const { left, top, width, height, transform } = moving().style;
  await pass(5 * SECOND);
  const now = moving().style;
  assert.deepEqual([now.left, now.top, now.width, now.height], [left, top, width, height]);
  assert.notEqual(now.transform, transform);
});

test('a preview rests behind other windows, minimised, or when the window is not used for a while', async () => {
  const away = {
    covered: [() => tell('window', { front: false, covered: true }), 0], background: [() => tell('window', { front: false, covered: false }), 30 * SECOND],
    minimised: [() => { document.hidden = true; happen('visibilitychange'); }, 0],
  };
  for (const id of ['shader', 'moving', 'video', 'web']) {
    for (const [name, [leave, after]] of Object.entries(away)) {
      await rested(kind(id));
      leave();
      if (after) {
        await pass(after - SECOND);
        assert.ok(id === 'video' ? !moving().paused : id === 'web' ? moving() : seen.frames > 700, `${id} still moves`);
      }
      await pass(2 * SECOND);
      forget();
      await pass(10 * MINUTE);
      assert.deepEqual([seen.frames, seen.timers, seen.painted, seen.draws], [0, 0, 0, 0], `${id} ${name}`);
      const l = moving();
      if (id === 'video') assert.ok(!l || l.paused, name);
      if (id === 'web') assert.equal(l, undefined, name);
      // Back again.
      document.hidden = false;
      happen('visibilitychange');
      if (name === 'background') happen('pointermove'); else tell('window', { front: true, covered: false });
      await pass(SECOND);
      forget();
      await pass(SECOND);
      if (id === 'video') assert.ok(!moving().paused); else if (id === 'web') assert.equal(moving().tagName, 'IFRAME'); else assert.ok(seen.frames > 24, `${id} after ${name}`);
    }
  }
});

test('a shader goes on where it was', async () => {
  await rested(kind('shader'));
  const times = [], gl = moving().getContext('webgl2');
  gl.uniform1f = (_, v) => times.push(v);
  await pass(SECOND);
  tell('window', { front: true, covered: true });
  await pass(10 * MINUTE);
  tell('window', { front: true, covered: false });
  await pass(SECOND);
  assert.ok(Math.max(...times.map((v, i) => (i > 1 ? v - times[i - 2] : 0))) < 0.1);
});

test('an edited shader is shown although its editor is in front', async () => {
  await rested(kind('shader'));
  tell('window', { front: false, covered: false });
  await pass(5 * MINUTE);
  forget();
  tell('state', { ...state, library: state.library.map(e => (e.id === 'shader' ? { ...e, reloaded: 1 } : e)) });
  await pass(10 * SECOND);
  assert.ok(seen.draws > 240);
  await pass(MINUTE);
  forget();
  await pass(MINUTE);
  assert.equal(seen.draws, 0);
});

test('a web page has the size it has on its monitor and is drawn as small as it is shown', async () => {
  await rested(kind('web'));
  const f = moving();
  // 1920 pixels at 125 %, shown 800 pixels wide.
  assert.deepEqual([f.style.width, f.style.height, f.style.transform], ['1536px', '864px', `scale(${800 / 1536})`]);
  assert.equal(f.name, `nouwall-preview ${(800 / 1536).toFixed(3)}`);
  assert.equal(f.getAttribute('sandbox'), 'allow-scripts');
});

// ---------- inside the preview of a web page ----------
const guard = readFileSync(new URL('../frame.js', import.meta.url), 'utf8');
/** A window with its own clock, 144 frames a second, that the page in the preview runs in. */
function inside(name, top) {
  let now = 0, id = 0;
  const frames = new Map(), timers = [];
  const w = { name, devicePixelRatio: 1.25, performance: { now: () => now }, frames: 0, reportError() {} };
  w.window = w; w.top = top ? w : {};
  w.requestAnimationFrame = f => { frames.set(++id, f); return id; };
  w.cancelAnimationFrame = n => { frames.delete(n); };
  w.setTimeout = (f, ms) => { timers.push([now + ms, f]); return ++id; };
  const own = w.requestAnimationFrame;
  vm.runInNewContext(guard, w);
  return {
    w, own,
    pass(ms) {
      for (const end = now + ms; now < end;) {
        now += 1000 / 144;
        for (const x of timers.splice(0)) if (x[0] <= now) x[1](); else timers.push(x);
        if (frames.size) { const batch = [...frames.values()]; frames.clear(); w.frames++; batch.forEach(f => f(now)); }
      }
    },
  };
}
test('a web page in the preview gets 30 frames a second', () => {
  const p = inside('nouwall-preview 0.417');
  let drawn = 0, wrong = 0, last = 0;
  const loop = ts => { drawn++; assert.ok(ts > last); last = ts; p.w.requestAnimationFrame(loop); p.w.cancelAnimationFrame(p.w.requestAnimationFrame(() => wrong++)); };
  p.w.requestAnimationFrame(loop);
  // An error in one of them does not stop the others.
  p.w.requestAnimationFrame(() => { throw new Error('x'); });
  let other = 0;
  p.w.requestAnimationFrame(() => other++);
  p.pass(10 * SECOND);
  assert.ok(drawn > 240 && drawn <= 300, String(drawn));
  assert.ok(p.w.frames <= 300, 'the browser is not asked for more either');
  assert.deepEqual([wrong, other, p.w.devicePixelRatio], [0, 1, 0.417]);
  // A page inside the page.
  assert.equal(inside('advert').w.devicePixelRatio, 1.25);
  assert.notEqual(inside('advert').w.requestAnimationFrame, inside('advert').own);
});
test('the settings page itself is left alone', () => {
  const p = inside('nouwall-preview 0.4', true);
  assert.equal(p.w.requestAnimationFrame, p.own);
  assert.equal(p.w.devicePixelRatio, 1.25);
});

test('no effect that is worked out again for every frame', () => {
  const dir = new URL('../', import.meta.url), read = name => readFileSync(new URL(name, dir), 'utf8');
  assert.doesNotMatch(read('settings.css'), /backdrop-filter|infinite/);
  for (const f of readdirSync(dir).filter(f => f.endsWith('.js'))) {
    assert.doesNotMatch(read(f), /setInterval\(/, f);
    if (!['pace.js', 'frame.js'].includes(f)) assert.ok((read(f).match(/requestAnimationFrame\(/g) || []).length <= (f === 'preview.js' ? 1 : 0), `${f}: use frames() of pace.js`);
  }
});
