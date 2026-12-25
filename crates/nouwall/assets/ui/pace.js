// When something on the page may move by itself, and how often. The page costs
// nothing while nobody can look at it, or when it is left alone in the background.

/** A window that is not the one in use keeps moving for this long. */
const REST_MS = 30000;
/** The timer may be this much late and the frame is still in time: the browser rounds up to the next one of the screen. */
const SLACK_MS = 8;

/** What the app says about the window: is it the one in use, is it behind others? */
let view = { front: true, covered: false };
let used = 0;                 // when somebody last did something here
let timer = 0, before = true;
const listeners = [];

/** False while the window cannot be seen or was not used for a while. */
export const awake = () => !document.hidden && !view.covered && (view.front || performance.now() - used < REST_MS);
/** `f` runs whenever that changes. */
export const onAwake = f => listeners.push(f);

function check() {
  clearTimeout(timer);
  const now = awake();
  if (now && !view.front) timer = setTimeout(check, used + REST_MS - performance.now());
  if (now === before) return;
  before = now;
  listeners.forEach(f => f());
}
export function look(next) {
  if (next.front !== view.front) used = performance.now();
  view = next;
  check();
}
/** Somebody did something, here or in the editor of a shader. */
export function touch() {
  used = performance.now();
  if (!before) check();
}
/** The pointer only gets here when the window can be seen. */
const pointed = () => { if (view.covered) view = { ...view, covered: false }; touch(); };
for (const type of ['pointermove', 'pointerdown', 'wheel']) addEventListener(type, pointed, { capture: true, passive: true });
for (const type of ['keydown', 'focus']) addEventListener(type, touch, true);
document.addEventListener('visibilitychange', check);

/**
 * Calls `draw` for every frame, at most `fps` times a second, until the function
 * it returns is called. The browser is only asked for the frames that are drawn;
 * a frame that draws nothing costs almost as much as one that does.
 */
export function frames(draw, fps) {
  let wait = 0, id = 0;
  const ask = () => { id = requestAnimationFrame(step); };
  const step = now => {
    wait = setTimeout(ask, 1000 / fps - SLACK_MS - (performance.now() - now));
    draw();
  };
  ask();
  return () => { clearTimeout(wait); cancelAnimationFrame(id); };
}
