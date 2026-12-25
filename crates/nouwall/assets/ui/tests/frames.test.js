import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import vm from 'node:vm';

const code = readFileSync(new URL('../frames.js', import.meta.url), 'utf8');

/** A window whose screen shows 60 pictures a second. */
function page(inside, name = '') {
  let now = 0, id = 0;
  const jobs = [], errors = [];
  const add = (at, f) => { jobs.push({ at, id: ++id, f }); return id; };
  const w = {
    name, devicePixelRatio: 1.25,
    performance: { now: () => now },
    setTimeout: (f, ms) => add(now + ms, f),
    requestAnimationFrame(f) {
      if (typeof f !== 'function') throw new TypeError('not a function');
      const at = (Math.floor(now / (1000 / 60) + 1e-6) + 1) * (1000 / 60);
      return add(at, () => f(at));
    },
    cancelAnimationFrame() { throw new Error('not the own one'); },
    reportError: e => errors.push(e.message),
  };
  w.window = w;
  w.top = inside ? {} : w;
  const own = w.requestAnimationFrame;
  vm.runInNewContext(code, w);
  const go = ms => {
    for (const end = now + ms; ;) {
      jobs.sort((a, b) => a.at - b.at || a.id - b.id);
      if (!jobs.length || jobs[0].at > end) { now = end; return; }
      const job = jobs.shift();
      now = Math.max(now, job.at);
      job.f();
    }
  };
  return { w, own, go, errors };
}

test('the settings page itself keeps its frames', () => {
  const { w, own } = page(false);
  assert.equal(w.requestAnimationFrame, own);
});

test('a page in the preview gets 20 frames a second with the real time', () => {
  const { w, go } = page(true), times = [];
  const draw = now => { times.push(now); w.requestAnimationFrame(draw); };
  w.requestAnimationFrame(draw);
  go(2000);
  assert.ok(times.length >= 38 && times.length <= 41, `${times.length} frames`);
  assert.ok(times.at(-1) > 1900);
});

test('a page in the preview draws as many pixels as it shows', () => {
  const ratio = (inside, name) => page(inside, name).w.devicePixelRatio;
  assert.equal(ratio(true, 'nouwall-preview 0.417'), 0.417);
  // A frame inside that page, and the settings page itself.
  assert.equal(ratio(true, 'advert'), 1.25);
  assert.equal(ratio(false, 'nouwall-preview 0.417'), 1.25);
});

test('all callbacks of a frame run once and can be cancelled', () => {
  const { w, go, errors } = page(true), ran = [];
  w.requestAnimationFrame(() => { ran.push('a'); w.cancelAnimationFrame(third); throw new Error('broken'); });
  const second = w.requestAnimationFrame(() => ran.push('b'));
  const third = w.requestAnimationFrame(() => ran.push('c'));
  w.requestAnimationFrame(() => ran.push('d'));
  w.cancelAnimationFrame(second);
  go(500);
  assert.deepEqual(ran, ['a', 'd']);
  assert.deepEqual(errors, ['broken']);
  assert.throws(() => w.requestAnimationFrame(), /not a function/);
});
