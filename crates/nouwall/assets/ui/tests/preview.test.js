// The preview when something comes in the wrong order, or the graphics driver is reset.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { answers, forget, pass, seen } from './stub.js';
await import('../settings.js');
const { actions, entry, primary } = await import('../page.js');
const { draftOf } = await import('../logic.js');
const { select } = await import('../library.js');
const { showPreview, smallPicture } = await import('../preview.js');

const SECOND = 1000, MINUTE = 60 * SECOND;
const stage = () => document.querySelector('#viewport');
const canvas = () => stage().children[0];
const code = name => `// ${name}\nvoid mainImage(out vec4 c, vec2 p) {}`;
async function shader() {
  actions.tab({ dataset: { tab: 'library' } });
  select('picture');
  select('shader');
  await pass(SECOND);
  forget();
}
/** Move a slider of the shader to `speed`. */
async function slide(speed) {
  const e = entry('shader');
  showPreview(e, { ...draftOf(e), values: { speed } }, primary());
  await pass(200);
}

/** Lets the test answer each question for the source by itself, and notes what is compiled. */
function sources() {
  const asked = [], compiled = [], normal = answers.shader;
  answers.shader = ({ values }) => new Promise((give, refuse) => asked.push({ values, give, refuse }));
  canvas().getContext('webgl2').shaderSource = (_, text) => { const m = /\/\/ (.+)/.exec(text); if (m) compiled.push(m[1]); };
  return { asked, compiled, done() { answers.shader = normal; } };
}

test('the last value of a slider wins, whichever answer comes first', async () => {
  await shader();
  const { asked, compiled, done } = sources();
  await slide(1);
  await slide(2);
  assert.deepEqual(asked.map(a => a.values.speed), [1, 2]);
  asked[1].give(code('second'));
  await pass(SECOND);
  asked[0].give(code('first'));
  await pass(SECOND);
  done();
  assert.deepEqual(compiled, ['second']);
});

test('an old value that fails does not take the preview away', async () => {
  await shader();
  const { asked, done } = sources();
  await slide(1);
  await slide(2);
  asked[1].give(code('second'));
  asked[0].refuse(new Error('too late'));
  await pass(SECOND);
  done();
  forget();
  await pass(SECOND);
  assert.ok(seen.draws > 15);
  assert.doesNotMatch(stage().innerHTML, /too late/);
});

test('nothing is drawn before there is a shader', async () => {
  await shader();
  select('picture');
  let give;
  const normal = answers.shader;
  answers.shader = () => new Promise(done => { give = done; });
  select('shader');
  await pass(200);
  // The window gets another size, for example.
  await slide(undefined);
  answers.shader = normal;
  assert.equal(seen.draws, 0);
  give(code('late'));
  await pass(SECOND);
  assert.ok(seen.draws > 15);
});

const lose = () => (canvas().listeners.webglcontextlost || []).forEach(f => f({ preventDefault() {} }));
test('a shader comes back after the graphics driver was reset, but not again and again', async () => {
  await shader();
  const before = canvas();
  lose();
  forget();
  await pass(3 * SECOND);
  assert.notEqual(canvas(), before);
  assert.ok(seen.draws > 30);
  // It was probably this shader.
  lose();
  await pass(SECOND);
  forget();
  await pass(5 * SECOND);
  assert.deepEqual([seen.draws, seen.timers], [0, 0]);
  assert.match(stage().innerHTML, /graphics driver/);
  await pass(MINUTE);
  await shader();
  lose();
  await pass(3 * SECOND);
  forget();
  await pass(SECOND);
  assert.ok(seen.draws > 15);
});

test('leaving the shader is not a reset', async () => {
  await shader();
  const old = canvas();
  select('picture');
  (old.listeners.webglcontextlost || []).forEach(f => f({ preventDefault() {} }));
  const now = canvas();
  await pass(3 * SECOND);
  assert.equal(canvas(), now);
  assert.equal(now.tagName, 'IMG');
});

test('the small pictures of one slideshow are kept, not of all', async () => {
  let read = 0;
  const normal = globalThis.Image;
  globalThis.Image = class extends normal { constructor() { super(); read++; } };
  const [one, two] = ['one', 'two'].map(id => ({ url: `http://${id}/`, files: ['a.jpg', 'b.jpg'], total: 2 }));
  for (const f of [...one.files, ...one.files]) await smallPicture(one, f);
  assert.equal(read, 2);
  await smallPicture(two, 'a.jpg');
  await smallPicture(one, 'a.jpg');
  assert.equal(read, 4);
  globalThis.Image = normal;
});
