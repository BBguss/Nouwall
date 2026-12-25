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
  const tabs = { shader: ['params', 'colour', 'display', 'source'], video: ['playback', 'display'], image: ['display', 'colour'], slideshow: ['slides', 'colour', 'display'], web: ['display', 'colour'] }[kind];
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
