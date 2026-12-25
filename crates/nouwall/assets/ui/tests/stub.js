// The page without a browser: elements that accept everything, a pretend app, and a
// clock that only moves when it is told to. It counts what the page does by itself.
const immediate = setImmediate;
const start = Date.now();

/** What happened since the last `forget()`. `painted` counts new markup, texts and styles. */
export const seen = {};
export const forget = () => Object.assign(seen, { frames: 0, timers: 0, painted: 0, draws: 0, calls: [] });
forget();

// ---------- the clock ----------
const clock = { now: 0, hz: 60 };
const timers = new Map(), waiting = new Map();
let ids = 0;
/** Refresh rate of the pretend display. */
export const display = hz => { clock.hz = hz; };
const settle = () => new Promise(done => immediate(done));
/** Let `ms` milliseconds pass. */
export async function pass(ms) {
  const end = clock.now + ms;
  for (;;) {
    await settle();
    const frame = waiting.size ? (Math.floor(clock.now * clock.hz / 1000 + 1e-6) + 1) * 1000 / clock.hz : Infinity;
    const [id, timer] = [...timers].reduce((a, b) => (b[1].at < a[1].at ? b : a), [0, { at: Infinity }]);
    if (Math.min(frame, timer.at) > end) break;
    clock.now = Math.max(clock.now, Math.min(frame, timer.at));
    if (timer.at <= frame) {
      if (timer.every) timer.at += timer.every; else timers.delete(id);
      seen.timers++;
      timer.f();
    } else {
      const batch = [...waiting.values()];
      waiting.clear();
      seen.frames++;
      batch.forEach(f => f(clock.now));
    }
  }
  clock.now = end;
  await settle();
}
const later = every => (f, ms = 0, ...args) => { timers.set(++ids, { f: () => f(...args), at: clock.now + Math.max(0, ms), every: every && Math.max(1, ms) }); return ids; };
const never = id => { timers.delete(id); };

// ---------- the page ----------
const painted = () => { seen.painted++; };
const styles = () => new Proxy({ setProperty(k, v) { if (this[k] !== v) { this[k] = v; } } }, { set(o, k, v) { if (o[k] !== v) { o[k] = v; painted(); } return true; } });
/** Accepts every call and counts what is drawn. */
const gl = canvas => new Proxy({ canvas, drawArrays() { seen.draws++; }, getExtension: () => null, isContextLost: () => false }, { get: (o, k) => (k in o ? o[k] : /^[A-Z_0-9]+$/.test(k) ? 1 : () => ({})) });

class Element {
  constructor(tag = 'div') {
    Object.assign(this, { tagName: tag.toUpperCase(), dataset: {}, style: styles(), options: [], children: [], attributes: {}, listeners: {}, found: {}, value: '', isConnected: true, clientWidth: 800, clientHeight: 450, offsetWidth: 800, scrollTop: 0 });
    this.classList = { add() {}, remove() {}, contains: () => false, toggle() {} };
  }
  get parentElement() { return (this.parent ||= new Element()); }
  get firstChild() { return this.children[0] || null; }
  get innerHTML() { return this.html || ''; }
  set innerHTML(v) { this.html = v; this.found = {}; this.children.forEach(c => { c.isConnected = false; }); this.children = []; painted(); }
  get textContent() { return this.text || ''; }
  set textContent(v) { if (this.text !== v) { this.text = v; painted(); } }
  append(...list) { list.forEach(c => { c.isConnected = true; c.parent = this; this.children.push(c); }); painted(); }
  prepend(...list) { this.append(...list); }
  insertAdjacentHTML() { painted(); }
  remove() { this.isConnected = false; if (this.parent) this.parent.children = this.parent.children.filter(c => c !== this); }
  // Every element that is asked for by name is there; lists are empty.
  querySelector(s) { return (this.found[s] ||= new Element()); }
  querySelectorAll(s) { return this.children.filter(c => c.tagName === s.toUpperCase()); }
  closest() { return null; }
  contains() { return false; }
  setAttribute(k, v) { this.attributes[k] = v; }
  getAttribute(k) { return this.attributes[k] ?? null; }
  removeAttribute(k) { delete this.attributes[k]; }
  addEventListener(type, f) { (this.listeners[type] ||= []).push(f); }
  getBoundingClientRect() { return { left: 0, top: 0, right: 800, bottom: 450, width: 800, height: 450 }; }
  focus() {}
}
class Picture extends Element {
  constructor() { super('img'); this.naturalWidth = 1920; this.naturalHeight = 1080; }
  set src(v) { queueMicrotask(() => (/broken/.test(v) ? this.onerror?.() : this.onload?.())); }
  async decode() {}
}
class Video extends Element {
  constructor() { super('video'); Object.assign(this, { paused: true, readyState: 0, duration: 10, videoWidth: 1920, videoHeight: 1080 }); }
  set src(v) { queueMicrotask(() => { this.readyState = 4; this.onloadedmetadata?.(); }); }
  get currentTime() { return this.at || 0; }
  set currentTime(v) { this.at = v; queueMicrotask(() => this.onseeked?.()); }
  async play() { this.paused = false; }
  pause() { this.paused = true; }
  load() { this.paused = true; }
}
class Canvas extends Element {
  constructor() { super('canvas'); }
  getContext() { return (this.context ||= gl(this)); }
  toDataURL() { return 'data:,'; }
}
const TAGS = { img: Picture, video: Video, canvas: Canvas };
const observer = found => class { constructor(f) { this.f = f; } observe(target) { if (found) queueMicrotask(() => this.f([{ isIntersecting: true, target }])); } unobserve() {} disconnect() {} };

const listeners = {};
/** Something the user or Windows does. */
export function happen(type) { [...(listeners[type] || []), ...(document.listeners[type] || [])].forEach(f => f({ type, target: document.body, buttons: 0 })); }
const saved = new Map();
const give = (name, value) => Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
const body = new Element('body');
give('document', Object.assign(new Element('html'), { body, activeElement: body, hidden: false, documentElement: new Element('html'), hasFocus: () => true, createElement: tag => new (TAGS[tag] || Element)(tag) }));
for (const [name, value] of Object.entries({
  window: globalThis, devicePixelRatio: 1, innerWidth: 1240, innerHeight: 800, performance: { now: () => clock.now },
  setTimeout: later(false), setInterval: later(true), clearTimeout: never, clearInterval: never,
  requestAnimationFrame: f => { waiting.set(++ids, f); return ids; }, cancelAnimationFrame: id => { waiting.delete(id); },
  addEventListener: (type, f) => { (listeners[type] ||= []).push(f); },
  localStorage: { getItem: k => saved.get(k) ?? null, setItem: (k, v) => saved.set(k, v) },
  matchMedia: () => ({ matches: false, addEventListener() {} }), nouwallTheme: { set() {}, onChange() {} },
  ResizeObserver: observer(false), IntersectionObserver: observer(true), CSS: { escape: s => s },
  HTMLImageElement: Picture, Image: Picture,
})) give(name, value);
// The time of day moves with the clock.
Date.now = () => start + clock.now;

// ---------- the app behind it ----------
const adjust = { brightness: 1, contrast: 1, saturation: 1, dim: 0, blur: 0 };
const wallpaper = (id, kind, more) => ({
  id, title: id, kind, entry: { shader: 'main.glsl', video: 'a.mp4', web: 'index.html', image: 'a.jpg' }[kind], author: '', description: '', tags: [], warnings: [], errors: [], params: [], channels: [], values: {}, added: 1,
  can_adjust: true, can_blur: true, adjust, display: { fit: 'cover', zoom: 1, pan_x: 0, pan_y: 0, resolution: null }, motion: { style: 'none', seconds: 60, amount: 0.1 }, playback: { speed: 1, start: 0, end: null }, slideshow: null, ...more,
});
const plan = { mode: 'off', items: [], order: 'sequence', interval_minutes: 30, fade_seconds: 1, slots: [], light: null, dark: null };
const screen = (index, scale) => ({ index, device: 'D' + index, x: index * 1920, y: 0, width: 1920, height: 1080, refresh_hz: 60, primary: !index, wallpaper: 'shader', showing: null, status: '', paused: null });
export const state = {
  version: '0.2.0', lang: 'en', paused: false, attached: true, problems: [], latest: null, paths: { library: 'l', config: 'c', log: 'g' },
  tier: { tier: 'mid', detected: 'mid', overridden: false, reasons: ['ok'], budget: { max_video_width: 3840, max_video_height: 2160, max_video_fps: 60, shader_fps: 60, render_scale: 1 } },
  hardware: { gpu: { name: 'GPU', kind: 'integrated', dedicated_vram_mb: 128 }, logical_cpus: 8, ram_mb: 16000, power: 'ac', battery_percent: null, os_build: 22621, monitors: [{ width: 1920, height: 1080, refresh_hz: 60 }], decode: [] },
  monitors: [screen(0), screen(1)],
  page: { windows_theme: 'dark', hotkey_problems: [], window: { front: true, covered: false }, monitors: [{ plan, other_rules: 0, scale: 1.25 }, { plan: { ...plan, mode: 'time', slots: [{ from: '08:00', wallpaper: 'shader' }] }, other_rules: 0, scale: 1 }] },
  library: [wallpaper('shader', 'shader'), wallpaper('video', 'video'), wallpaper('web', 'web', { can_adjust: false }), wallpaper('picture', 'image'), ...['moving', 'broken'].map(id => wallpaper(id, 'image', { motion: { style: 'zoom', seconds: 60, amount: 0.1 } }))],
  config: { general: { fps_cap: 60, volume: 1, mute: true, language: 'en', appearance: 'dark', tier_override: null, span: false }, hotkeys: {}, rules: [], schedule: [] },
};
const stats = () => ({ stats: { cpu_percent: 1, private_bytes: 1e8, video_memory: 1e8, frames: [0, 1].map(monitor => ({ monitor, frames: Math.round(clock.now / 16), late: 0, fps: 60, target_fps: 60, average_ms: 16.6, work_ms: 2, width: 1920, height: 1080 })) }, wallpapers: [] });
/** What the app answers, by command. */
export const answers = { state: () => state, shader: () => 'void mainImage(out vec4 c, vec2 p) {}', performance: stats };
give('ipc', {
  postMessage(text) {
    const { id, cmd, args } = JSON.parse(text);
    seen.calls.push(cmd);
    queueMicrotask(async () => {
      try { const answer = structuredClone(await (answers[cmd] || (() => null))(args)); globalThis.__nouwall.resolve(id, true, answer); } catch (e) { globalThis.__nouwall.resolve(id, false, e.message); }
    });
  },
});
/** An event of the app. */
export const tell = (name, data) => globalThis.__nouwall.emit(name, data);
