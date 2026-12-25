// Plain functions without a page or an app behind them, so `node --test` can check them.

export const clamp = (v, a, b) => Math.min(b, Math.max(a, v));

// ---------- a wallpaper and its settings ----------
/** Settings of a wallpaper as nouwall_core fills them in when they are missing. */
export const DEFAULTS = {
  display: { fit: 'cover', zoom: 1, pan_x: 0, pan_y: 0, resolution: null },
  adjust: { brightness: 1, contrast: 1, saturation: 1, dim: 0, blur: 0 },
  motion: { style: 'none', amount: 0.08, seconds: 60 },
  playback: { speed: 1, start: 0, end: null },
  slideshow: { folder: '.', interval_seconds: 300, order: 'sequence', subfolders: false },
};
export const KINDS = ['shader', 'video', 'web', 'image', 'slideshow'];
/** A slideshow is stored as an image wallpaper with a folder. */
export const kindOf = e => (e.slideshow ? 'slideshow' : e.kind);
/** Tabs under the preview, in the order they are shown. */
export function tabsOf(e) {
  const kind = kindOf(e);
  const tabs = { shader: ['params', 'colour', 'display', 'source'], video: ['playback', 'colour', 'display'], image: ['display', 'colour'], slideshow: ['slides', 'colour', 'display'], web: ['display', 'colour'] }[kind];
  return tabs.filter(k => (k !== 'colour' || e.can_adjust) && (k !== 'params' || (e.params || []).length));
}

/** A saved value as the page edits it (a choice is its position), or the default when it does not fit. */
export function paramValue(p, saved) {
  switch (p.kind) {
    case 'float': return typeof saved === 'number' && Number.isFinite(saved) ? clamp(saved, p.min, p.max) : p.default;
    case 'color': return typeof saved === 'string' && /^#[0-9a-f]{6}$/i.test(saved) ? saved.toLowerCase() : p.default;
    case 'bool': return typeof saved === 'boolean' ? saved : p.default;
    default: {
      const n = typeof saved === 'string' ? p.options.indexOf(saved) : saved;
      return Number.isInteger(n) && n >= 0 && n < p.options.length ? n : p.default;
    }
  }
}
/** Step of a slider so that it has about a hundred positions on round numbers. */
export function stepOf(min, max) {
  const raw = (max - min) / 100;
  if (!(raw > 0)) return 0.01;
  const p = 10 ** Math.floor(Math.log10(raw));
  return +(raw / p >= 5 ? p * 5 : raw / p >= 2 ? p * 2 : p).toPrecision(1);
}

/** Everything that can be edited under the preview, as one object. */
export function draftOf(e) {
  const d = {};
  for (const part of ['display', 'adjust', 'motion', 'playback']) d[part] = { ...DEFAULTS[part], ...(e[part] || {}) };
  d.slideshow = e.slideshow ? { ...DEFAULTS.slideshow, ...e.slideshow } : null;
  d.values = Object.fromEntries((e.params || []).map(p => [p.name, paramValue(p, (e.values || {})[p.name])]));
  return d;
}
/** Unsaved edits after the parameters of the shader changed: new ones get their value, those that are gone are dropped. */
export function fitted(e, draft) {
  if (!e.params) return draft;
  const saved = e.values || {}, values = Object.fromEntries(e.params.map(p => [p.name, paramValue(p, p.name in draft.values ? draft.values[p.name] : saved[p.name])]));
  return JSON.stringify(values) === JSON.stringify(draft.values) ? draft : { ...draft, values };
}
/** Ids that now belong to no wallpaper or to a new one. */
export function replaced(before, after) {
  const now = new Map(after.map(e => [e.id, e.added]));
  return before.filter(e => !now.has(e.id) || now.get(e.id) !== e.added).map(e => e.id);
}
/** The same wallpaper with every setting at its default. */
export function cleared(e) {
  const keep = e.slideshow && { folder: e.slideshow.folder || '.', subfolders: !!e.slideshow.subfolders };
  return draftOf({ params: e.params, slideshow: keep || undefined });
}
const plain = v => (typeof v === 'number' ? +v.toFixed(3) : v ?? null);
const same = (a, b) => Object.keys({ ...a, ...b }).every(k => plain((a || {})[k]) === plain((b || {})[k]));
/** Arguments for the `tune` command: only the parts that differ from what is saved. */
export function changesOf(e, draft) {
  const saved = draftOf(e), out = {};
  for (const part of ['display', 'adjust', 'motion', 'playback', 'slideshow']) {
    if (!draft[part] || same(draft[part], saved[part])) continue;
    out[part] = Object.fromEntries(Object.entries(draft[part]).map(([k, v]) => [k, plain(v)]).filter(([, v]) => v !== null));
  }
  const values = {};
  for (const p of e.params || []) {
    const v = plain(draft.values[p.name]);
    // Null puts a parameter back to its default.
    if (v !== plain(saved.values[p.name])) values[p.name] = v === plain(p.default) ? null : v;
  }
  if (Object.keys(values).length) out.values = values;
  return out;
}

// ---------- the picture on the screen ----------
/** Same math as nouwall_core::Display::place: where a source image lands on a target. */
export function place(d, sw, sh, tw, th) {
  const zoom = clamp(+d.zoom || 1, 0.5, 2.6), px = clamp(+d.pan_x || 0, -1, 1), py = clamp(+d.pan_y || 0, -1, 1);
  let sx, sy;
  if (d.fit === 'contain') sx = sy = Math.min(tw / sw, th / sh);
  else if (d.fit === 'stretch') { sx = tw / sw; sy = th / sh; }
  else if (d.fit === 'center') sx = sy = 1;
  else sx = sy = Math.max(tw / sw, th / sh);
  const w = sw * sx * zoom, h = sh * sy * zoom;
  return { x: (tw - w) / 2 * (1 + px), y: (th - h) / 2 * (1 + py), w, h };
}
/** Same math as nouwall_core::Motion::at: the placement after `t` seconds. */
export function moved(m, d, t) {
  if (!m || m.style === 'none') return d;
  const a = (t / m.seconds % 1) * Math.PI * 2;
  if (m.style === 'zoom') return { ...d, zoom: d.zoom * (1 + m.amount * (0.5 - 0.5 * Math.cos(a))) };
  return { ...d, zoom: d.zoom * (1 + m.amount), pan_x: clamp(d.pan_x + Math.sin(a), -1, 1), pan_y: clamp(d.pan_y + 0.4 * Math.sin(a * 2), -1, 1) };
}
/** The colours a wallpaper can really show, like nouwall_core::Adjust::for_kind. */
export const shownAdjust = (e, a) => (e.can_blur ? a : { ...a, blur: 0 });
/** Same math as nouwall_core::Adjust::css_filter, with the blur in pixels of the preview. */
export function cssFilter(a, height) {
  const parts = [];
  for (const [name, v] of [['brightness', a.brightness], ['contrast', a.contrast], ['saturate', a.saturation], ['brightness', 1 - a.dim]]) {
    if (Math.abs(v - 1) > 0.001) parts.push(`${name}(${+v.toFixed(3)})`);
  }
  if (a.blur > 0) parts.push(`blur(${+(a.blur / 100 * height).toFixed(2)}px)`);
  return parts.join(' ') || 'none';
}
export function renderSize(d, mw, mh) {
  if (d.resolution && d.resolution < mh) { const h = Math.max(360, d.resolution); return [Math.round(mw * h / mh), h]; }
  return [mw, mh];
}
export const resLabel = (w, h) => { const s = Math.min(w, h); return s >= 4320 ? '8K' : s >= 2160 ? '4K' : s >= 1440 ? '1440p' : s >= 1080 ? '1080p' : s >= 720 ? '720p' : `${w}×${h}`; };

/** Move the start or the end of a trim; at least half a second stays. */
export function trimmed(p, handle, v, duration) {
  const least = Math.min(0.5, duration), end = p.end ?? duration;
  v = Math.round(clamp(v, 0, duration) * 10) / 10;
  if (handle === 'start') return { ...p, start: clamp(v, 0, Math.max(0, end - least)) };
  const e = clamp(v, Math.min(duration, p.start + least), duration);
  // The end of the file is stored as "no end", so the gapless loop can be used.
  return { ...p, end: e >= duration - 0.05 ? null : e };
}
export const mmss = s => { const t = Math.round(s * 10), m = Math.floor(t / 600), r = (t - m * 600) / 10; return `${m}:${r < 10 ? '0' : ''}${r.toFixed(1)}`; };

// ---------- library list ----------
/** The same rules as nouwall_core::Query; `text` gives the shown title and description. */
export function find(library, q, text) {
  const words = (q.text || '').toLowerCase().split(/\s+/).filter(Boolean);
  const hit = e => {
    if (q.kind && q.kind !== 'all' && kindOf(e) !== q.kind) return false;
    if (q.favourites && !e.favourite) return false;
    if ((q.tags || []).some(x => !(e.tags || []).includes(x))) return false;
    const hay = [text(e).title, text(e).description, e.title, e.author, e.id, ...(e.tags || [])].join('\n').toLowerCase();
    return words.every(w => hay.includes(w));
  };
  const name = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
  const byName = (a, b) => name.compare(text(a).title, text(b).title);
  const order = {
    title: byName,
    added: (a, b) => (b.added || 0) - (a.added || 0) || byName(a, b),
    used: (a, b) => (b.used || 0) - (a.used || 0) || byName(a, b),
    kind: (a, b) => KINDS.indexOf(kindOf(a)) - KINDS.indexOf(kindOf(b)) || byName(a, b),
  };
  return library.filter(hit).sort(order[q.sort] || byName);
}
/** Tags with how often they are used, most used first. */
export function tagCounts(library) {
  const n = new Map();
  for (const e of library) for (const x of e.tags || []) n.set(x, (n.get(x) || 0) + 1);
  return [...n].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
}
/** Same rules as nouwall_core::search::clean_tag. */
export const cleanTag = s => [...String(s).replace(/[\u0000-\u001f\u007f,]/g, ' ').split(/\s+/).filter(Boolean).join(' ').replace(/^#+/, '').toLowerCase()].slice(0, 30).join('').trim();

/** Lines around an error, for the Source tab: [[number, text], ...]. */
export function excerpt(source, line, around = 3) {
  const all = source.split(/\r?\n/);
  if (!(line >= 1 && line <= all.length)) return [];
  const from = Math.max(1, line - around), to = Math.min(all.length, line + around);
  return all.slice(from - 1, to).map((text, i) => [from + i, text.slice(0, 400)]);
}

// ---------- playlists ----------
export const EVERY = [5, 15, 30, 60, 180, 1440, 0];
/** A plan as the Playlists screen edits it: `kind` stays also while it is off. */
export function editable(plan) {
  const kind = plan.mode !== 'off' ? plan.mode : plan.items.length ? 'interval' : plan.slots.length ? 'time' : plan.light || plan.dark ? 'theme' : 'interval';
  return { ...plan, on: plan.mode !== 'off', kind, items: [...plan.items], slots: plan.slots.map(s => ({ ...s })) };
}
export function planOf({ on, kind, ...p }) { return { ...p, mode: on ? kind : 'off' }; }
/** Another way to change; lists that are still empty start with what is there. */
export function withKind(p, kind) {
  const next = { ...p, kind };
  if (kind === 'time' && !p.slots.length) next.slots = p.items.slice(0, 24).map((wallpaper, i, all) => ({ from: hhmm(Math.floor(1440 / all.length * i / 30) * 30), wallpaper }));
  if (kind === 'interval' && !p.items.length) next.items = [...new Set(p.slots.map(s => s.wallpaper))];
  if (kind === 'theme' && !p.light && !p.dark) [next.light, next.dark] = [p.items[0] || null, p.items[1] || p.items[0] || null];
  return next;
}
/** Put one wallpaper into the list of a plan, saved or being edited, or take it out. */
export function withItem(p, id, there) {
  const items = there ? [...new Set([...p.items, id])] : p.items.filter(x => x !== id), next = { ...p, items };
  if (!items.length && p.mode === 'interval') next.mode = 'off';
  if (!items.length && p.kind === 'interval') next.on = false;
  return next;
}
export const minutes = time => { const m = /^(\d{1,2}):(\d{2})/.exec(time || ''); return m ? m[1] * 60 + +m[2] : 0; };
export const hhmm = m => `${String(Math.floor(m / 60) % 24).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`;
export const bySlot = slots => [...slots].sort((a, b) => minutes(a.from) - minutes(b.from));
/** The day from midnight to midnight: [from, to, wallpaper], minutes. */
export function dayParts(slots) {
  const s = bySlot(slots);
  if (!s.length) return [];
  const parts = s.map((x, i) => [minutes(x.from), i + 1 < s.length ? minutes(s[i + 1].from) : 1440, x.wallpaper]);
  // Until the first slot the last one of the day before still shows.
  if (parts[0][0] > 0) parts.unshift([0, parts[0][0], s[s.length - 1].wallpaper]);
  return parts.filter(([a, b]) => b > a);
}
/** A start time for one more slot: the middle of the longest stretch, on the half hour. */
export function freeTime(slots) {
  const starts = bySlot(slots).map(s => minutes(s.from));
  if (!starts.length) return '08:00';
  let best = [0, starts[0]];
  starts.forEach((a, i) => { const length = ((starts[(i + 1) % starts.length] - a + 1440) % 1440) || 1440; if (length > best[0]) best = [length, a]; });
  const [length, from] = best, middle = from + length / 2, half = Math.round(middle / 30) * 30;
  return hhmm((half > from && half < from + length ? half : Math.floor(middle)) % 1440);
}
export function moveItem(list, from, to) {
  const out = [...list];
  out.splice(clamp(to, 0, list.length - 1), 0, out.splice(from, 1)[0]);
  return out;
}

// ---------- app rules ----------
/** `C:\\Games\\Foo.EXE` and `foo` are both `foo.exe`, as in the engine. */
export function programName(text) {
  const name = (text || '').trim().replace(/^"+|"+$/g, '').split(/[/\\]/).pop().trim().toLowerCase();
  return !name || name.includes('.') ? name : name + '.exe';
}
/** Whether a rule decides something on a monitor right now. */
export function ruleActive(rule, rules, monitors) {
  if (!rule.enabled) return false;
  const name = programName(rule.program), shows = monitors.map(m => m.showing).filter(Boolean);
  if (rule.action === 'pause') return shows.some(s => s.paused_by === name);
  if (rule.action === 'switch') return shows.some(s => s.source.kind === 'app' && s.source.program === name && s.wallpaper === rule.wallpaper);
  // The engine only says that a monitor is muted, not by which program.
  return shows.some(s => s.muted) && rules.filter(r => r.enabled && r.action === 'mute').length === 1;
}

// ---------- hotkeys ----------
/** The keys of a keydown event as the engine writes them, or why they cannot be used. */
export function hotkeyOf(ev) {
  if (['Control', 'Alt', 'AltGraph', 'Shift', 'Meta'].includes(ev.key)) return {};
  const code = ev.code || '';
  let key = (/^(F\d{1,2}|Numpad\d|Space|PageUp|PageDown|End|Home|Insert|Delete)$/.exec(code) || /^Digit(\d)$/.exec(code) || /^Arrow(\w+)$/.exec(code) || []).slice(-1)[0];
  // Windows goes by the letter on the key, not by its place on the keyboard.
  if (!key && code.startsWith('Key')) key = /^[a-z]$/i.test(ev.key) ? ev.key.toUpperCase() : code.slice(3);
  if (!key) return { why: 'key' };
  const mods = [ev.ctrlKey && 'Ctrl', ev.altKey && 'Alt', ev.shiftKey && 'Shift', ev.metaKey && 'Win'].filter(Boolean);
  if (!/^F\d/.test(key) && !mods.some(m => m !== 'Shift')) return { why: 'modifier' };
  return { keys: [...mods, key].join('+') };
}
/** `ctrl + alt+right` as `Ctrl + Alt + Right`, always in the same order. */
export function hotkeyText(keys) {
  const parts = (keys || '').split('+').map(p => p.trim()).filter(Boolean).map(p => p[0].toUpperCase() + p.slice(1).toLowerCase()).map(p => ({ Control: 'Ctrl', Super: 'Win', Meta: 'Win', Pageup: 'PageUp', Pagedown: 'PageDown' })[p] || p);
  const order = ['Ctrl', 'Alt', 'Shift', 'Win'], rank = p => order.indexOf(p) + 1 || 9;
  return parts.sort((a, b) => rank(a) - rank(b)).join(' + ');
}

// ---------- monitors ----------
/** The rectangle around all monitors. */
export function totalArea(ms) {
  const x = Math.min(...ms.map(m => m.x)), y = Math.min(...ms.map(m => m.y));
  return { x, y, width: Math.max(...ms.map(m => m.x + m.width)) - x, height: Math.max(...ms.map(m => m.y + m.height)) - y };
}
export function hzRange(ms) {
  const all = ms.map(m => m.refresh_hz), low = Math.min(...all), high = Math.max(...all);
  return low === high ? `${low} Hz` : `${low} - ${high} Hz`;
}
/** Every monitor shows the same wallpaper and none has a plan that changes it. */
export function sameEverywhere({ monitors, page }) {
  return monitors.length > 1 && !!monitors[0].wallpaper && monitors.every((m, i) => m.wallpaper === monitors[0].wallpaper && page.monitors[i].plan.mode === 'off');
}

// ---------- new states ----------
/** Keeps new states back while `busy()`; `check` asks for a fresh one if there was any. */
export function gate(busy, use, ask) {
  let missed = false;
  return {
    offer(state) { missed = busy(); if (!missed) use(state); },
    check() { if (missed && !busy()) { missed = false; ask(); } },
  };
}

// ---------- performance ----------
export const CODECS = { h264: 'H.264', hevc: 'HEVC', vp9: 'VP9', av1: 'AV1' };
/** What happened between two readings, per monitor: the frames, how many were
 *  late and the average time between them. */
export function measured(before, after) {
  const ms = after.at - before.at, monitors = {};
  if (ms <= 0) return null;
  for (const f of after.frames) {
    const old = before.frames.find(o => o.monitor === f.monitor);
    // A smaller count means that another wallpaper started.
    if (!old || f.frames < old.frames) continue;
    const frames = f.frames - old.frames, late = Math.max(0, f.late - old.late);
    monitors[f.monitor] = { frames, late, fps: frames * 1000 / ms, ms: frames ? ms / frames : null };
  }
  return monitors;
}
/** Height of the chart and its lines: 0, the time one frame may take, and twice that. */
export function chartScale(values, fps) {
  const limit = fps > 0 ? 1000 / fps : 0, high = Math.max(...values, limit), max = Math.max(limit * 1.5, high * 1.15);
  const step = limit && max / limit < 5 ? limit : max / 1.15 / 2;
  const lines = [0];
  for (let v = step; v <= max && lines.length < 6; v += step) lines.push(v);
  return { max, lines, limit };
}
/** An SVG path through the points; `null` leaves a gap. */
export function linePath(points) {
  let d = '', open = false;
  for (const p of points) {
    if (p) d += `${open ? 'L' : 'M'}${p[0].toFixed(1)} ${p[1].toFixed(1)}`;
    open = !!p;
  }
  return d;
}
