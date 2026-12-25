// What every screen uses: texts, the app behind the page, small DOM helpers,
// menus, dialogs and messages.
import { BUILTIN, STRINGS } from './strings.js';
import { clamp, kindOf } from './logic.js';

/** Shared by the screens. `state` is replaced with every answer of the app. */
export const ui = { state: null, lang: 'en', tab: '', selected: null };

// ---------- texts ----------
export const t = (key, vars = {}) => {
  const s = (STRINGS[ui.lang] && STRINGS[ui.lang][key]) ?? STRINGS.en[key] ?? key;
  return s.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? vars[k] : m));
};
export function applyStrings() {
  document.documentElement.lang = ui.lang;
  $$('[data-i18n]').forEach(el => { el.textContent = t(el.dataset.i18n); });
  $$('[data-i18n-title]').forEach(el => { el.title = t(el.dataset.i18nTitle); });
  $$('[data-i18n-placeholder]').forEach(el => { el.placeholder = t(el.dataset.i18nPlaceholder); });
  $$('[data-i18n-aria]').forEach(el => { el.setAttribute('aria-label', t(el.dataset.i18nAria)); });
  $$('.nav-btn').forEach(b => { b.title = t('tab.' + b.dataset.tab); });
}

// ---------- the app behind the page ----------
const pending = new Map();
const listeners = {};
// Not from zero: a slow answer must never meet a request of a newer page.
let seq = Date.now();
window.__nouwall = {
  resolve(id, ok, payload) { const p = pending.get(id); if (!p) return; pending.delete(id); ok ? p.res(payload) : p.rej(new Error(payload)); },
  emit(name, payload) { (listeners[name] || []).forEach(f => f(payload)); },
};
export const call = (cmd, args = {}) => new Promise((res, rej) => { const id = ++seq; pending.set(id, { res, rej }); window.ipc.postMessage(JSON.stringify({ id, cmd, args })); });
export const on = (name, f) => (listeners[name] ||= []).push(f);
/** Run a command and show its error; true when it worked. */
export async function run(cmd, args, done) {
  try { await call(cmd, args); if (done) toast(done); return true; } catch (err) { toast(err.message, true); return false; }
}

// ---------- while something is held or typed ----------
let pressed = false, whenFree = () => {};
/** A slider or a row is held, or a time is being typed. Drawing the screen again would cancel that. */
export const busy = () => pressed || (document.activeElement?.type === 'time' && document.hasFocus());
/** `f` runs whenever that may be over. */
export const onFree = f => { whenFree = f; };
addEventListener('pointerdown', () => { pressed = true; }, true);
// The answer to letting go, such as `change`, comes first.
const free = () => { pressed = false; setTimeout(() => whenFree(), 0); };
for (const type of ['pointerup', 'pointercancel', 'change']) addEventListener(type, free, true);
addEventListener('blur', free);
// Letting go outside the page, or in the list of a select, is not reported.
addEventListener('pointermove', ev => { if (pressed && !ev.buttons) free(); }, true);
addEventListener('focusout', () => setTimeout(() => whenFree(), 0));

// ---------- small helpers ----------
export const $ = (s, el = document) => el.querySelector(s);
export const $$ = (s, el = document) => [...el.querySelectorAll(s)];
export const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
/** Escaped text for a key. */
export const tx = (key, vars) => esc(t(key, vars));
export const icon = (id, cls = 'i') => `<svg class="${cls}" aria-hidden="true"><use href="#i-${id}"/></svg>`;
export const setRangeFill = el => el.style.setProperty('--p', ((el.value - el.min) / (el.max - el.min) * 100) + '%');
export const store = { get(k) { try { return localStorage.getItem(k); } catch (_) { return null; } }, set(k, v) { try { localStorage.setItem(k, v); } catch (_) {} } };
export const quiet = matchMedia('(prefers-reduced-motion: reduce)');

export const KIND_ICON = { shader: 'sparkles', video: 'film', web: 'globe', image: 'image', slideshow: 'images' };
export const SEV_ICON = { critical: 'octagon', warn: 'alert', info: 'info' };
export const kindName = k => t('kind.' + k);
export const libUrl = (e, file) => '/lib/' + encodeURIComponent(e.id) + '/' + String(file || e.entry).split('/').map(encodeURIComponent).join('/');
const builtinText = (e, field) => { const b = BUILTIN[e.id]; const known = b && [b.en[field], b.id[field]]; return known && known.includes(e[field]) ? (b[ui.lang][field] ?? e[field]) : e[field]; };
export const titleOf = e => (e ? builtinText(e, 'title') : '');
export const descOf = e => builtinText(e, 'description');

export const entry = id => (id && ui.state ? ui.state.library.find(e => e.id === id) : undefined);
/** One wallpaper covers all monitors. The engine then follows the primary one. */
export const spanned = () => ui.state.config.general.span && ui.state.monitors.length > 1;
/** The monitors that can have a wallpaper of their own. */
export const screens = () => (spanned() ? [primary()] : ui.state.monitors);
export const monitorName = m => (spanned() ? t('lib.allMonitors') : t('lib.monitorN', { n: m.index + 1 }));
export const primary = () => ui.state.monitors.find(m => m.primary) || ui.state.monitors[0] || { index: 0, width: 1920, height: 1080, x: 0, y: 0 };
export const activeOn = id => screens().filter(m => m.wallpaper === id);
/** Options of a select with wallpapers; a wallpaper that is gone stays visible as such. */
export function wallpaperOptions(value, empty) {
  const opts = [...ui.state.library].sort((a, b) => titleOf(a).localeCompare(titleOf(b))).map(e => `<option value="${esc(e.id)}"${e.id === value ? ' selected' : ''}>${esc(titleOf(e))}</option>`);
  if (value && !entry(value)) opts.unshift(`<option value="${esc(value)}" selected>${tx('wp.gone', { id: value })}</option>`);
  if (empty) opts.unshift(`<option value=""${value ? '' : ' selected'}>${esc(empty)}</option>`);
  return opts.join('');
}

// ---------- parts of the screens ----------
export const chip = (text, ic, cls = '') => `<span class="chip ${cls}">${ic ? icon(ic) : ''}${esc(text)}</span>`;
/** `action` is ready-made markup for a button. */
export const warnLine = (sev, title, text, action = '') => `<div class="warn-line ${sev}">${sev === 'ok' ? icon('check', 'i ok-i') : icon(SEV_ICON[sev])}<div><b>${esc(title)}</b>${text ? `<span>${esc(text)}</span>` : ''}</div>${action}</div>`;
export const switchHtml = (attr, label, on, off = false) => `<label class="switch"><input type="checkbox" ${attr} aria-label="${esc(label)}"${on ? ' checked' : ''}${off ? ' disabled' : ''}><span></span></label>`;
export const settingRow = (title, text, control) => `<div class="srow"><div class="t"><b>${esc(title)}</b>${text ? `<span>${esc(text)}</span>` : ''}</div><div class="ctrl">${control}</div></div>`;
/** Buttons of which one is pressed. options: [value, label, disabled] */
export const segHtml = (attr, label, options, value, cls = '') => `<div class="seg ${cls}" role="group" aria-label="${esc(label)}">${options.map(([v, text, off]) => `<button type="button" ${attr} data-v="${esc(v)}" aria-pressed="${String(v) === String(value)}"${off ? ' disabled' : ''}>${esc(text)}</button>`).join('')}</div>`;
export const emptyHtml = (ic, title, text = '', action = '') => `<div class="empty">${icon(ic)}<div>${title ? `<b>${esc(title)}</b>` : ''}${text ? `<div>${esc(text)}</div>` : ''}</div>${action}</div>`;

/** Redraw `el` and give the keyboard focus back to the same control. */
export function redraw(el, html) {
  const a = document.activeElement, inside = a && a !== document.body && el.contains(a);
  const path = inside && keyOf(a);
  const top = $$('[data-keep-scroll]', el).map(x => x.scrollTop);
  el.innerHTML = html;
  $$('[data-keep-scroll]', el).forEach((x, i) => { x.scrollTop = top[i] || 0; });
  if (path) $$('button, input, select, [tabindex]', el).find(x => keyOf(x) === path)?.focus({ preventScroll: true });
}
const keyOf = el => el.id || [el.tagName, ...Object.entries(el.dataset).map(([k, v]) => k + '=' + v)].join('|');

/** What the buttons with `data-a` do; every screen adds its own. */
export const actions = {};

// ---------- messages ----------
export function toast(text, err = false, ms = 4200) {
  const el = document.createElement('div');
  el.className = 'toast' + (err ? ' err' : '');
  el.innerHTML = icon(err ? 'alert' : 'check') + `<div>${esc(text)}</div>`;
  $('#toasts').append(el);
  setTimeout(() => el.remove(), ms);
}

// ---------- menus ----------
let menuBack = null;
export function closeMenu(focus) {
  const m = $('#menuLayer');
  if (!m.firstChild) return false;
  m.innerHTML = '';
  if (menuBack) { menuBack.removeAttribute('aria-expanded'); if (focus && menuBack.isConnected) menuBack.focus(); }
  menuBack = null;
  return true;
}
/** `at` is the button that opens it, or a point. items: [icon, label, action, {small, danger, end, checked, stay}], or null for a line. */
export function openMenu(at, items, label) {
  const again = menuBack && at === menuBack;
  closeMenu();
  if (again) return;
  const el = document.createElement('div');
  el.className = 'menu float'; el.setAttribute('role', 'menu'); el.setAttribute('aria-label', label);
  const draw = () => {
    el.innerHTML = items.map((it, n) => {
      if (!it) return '<hr>';
      const o = it[3] || {}, box = o.checked !== undefined, checked = box && (typeof o.checked === 'function' ? o.checked() : o.checked);
      return `<button type="button" role="${box ? 'menuitemcheckbox' : 'menuitem'}" data-n="${n}"${box ? ` aria-checked="${!!checked}"` : ''}${o.off ? ' aria-disabled="true"' : ''}${o.danger ? ' class="danger"' : ''}>${icon(it[0])}<span>${esc(it[1])}${o.small ? `<small>${esc(o.small)}</small>` : ''}</span>${o.end ? `<span class="end">${esc(o.end)}</span>` : ''}</button>`;
    }).join('');
  };
  draw();
  $('#menuLayer').append(el);
  let x = at.x, y = at.y;
  if (at.getBoundingClientRect) {
    const r = at.getBoundingClientRect();
    x = r.right - el.offsetWidth; y = r.bottom + 6;
    if (y + el.offsetHeight > innerHeight - 8) y = Math.max(8, r.top - el.offsetHeight - 6);
    menuBack = at; at.setAttribute('aria-expanded', 'true');
  } else menuBack = at.back || null;
  el.style.left = clamp(x, 8, Math.max(8, innerWidth - el.offsetWidth - 8)) + 'px';
  el.style.top = clamp(y, 8, Math.max(8, innerHeight - el.offsetHeight - 8)) + 'px';
  el.addEventListener('click', ev => {
    const b = ev.target.closest('button');
    if (!b) return;
    ev.stopPropagation();
    const it = items[+b.dataset.n];
    if ((it[3] || {}).off) return;
    if ((it[3] || {}).stay) { it[2](); draw(); $(`[data-n="${b.dataset.n}"]`, el).focus(); } else { closeMenu(true); it[2](); }
  });
  el.addEventListener('keydown', ev => {
    const bs = $$('button', el), i = bs.indexOf(document.activeElement);
    const to = { ArrowDown: (i + 1) % bs.length, ArrowUp: (i - 1 + bs.length) % bs.length, Home: 0, End: bs.length - 1 }[ev.key];
    if (to !== undefined) { ev.preventDefault(); bs[to].focus(); } else if (ev.key === 'Tab') closeMenu(true);
  });
  $('button', el)?.focus({ preventScroll: true });
}
document.addEventListener('pointerdown', ev => { if (!ev.target.closest('#menuLayer') && !(menuBack && menuBack.contains && menuBack.contains(ev.target))) closeMenu(); });
document.addEventListener('keydown', ev => { if (ev.key === 'Escape' && closeMenu(true)) ev.stopPropagation(); }, true);
addEventListener('resize', () => closeMenu());
document.addEventListener('scroll', ev => { if (ev.target.closest && !ev.target.closest('#menuLayer')) closeMenu(); }, true);

// ---------- dialogs ----------
/**
 * A question or a small form. `body` is ready-made markup. `onOk` may return
 * false to stay open, and may be async; an error it throws is shown inside.
 */
export function dialog({ ic, color = 'accent', title, lead, body = '', ok, okClass = 'primary', cancel, onOk, setup }) {
  closeMenu();
  $('#dialog')?.remove();
  const d = document.createElement('dialog');
  d.id = 'dialog'; d.className = 'overlay'; d.setAttribute('aria-labelledby', 'dlgTitle');
  d.innerHTML = `<form class="modal" method="dialog" novalidate><h2 id="dlgTitle"><svg class="i" aria-hidden="true" style="color:var(--${color})"><use href="#i-${ic}"/></svg><span>${esc(title)}</span></h2>${lead ? `<p class="lead">${esc(lead)}</p>` : ''}${body}<p class="err" role="alert"></p>
    <div class="foot"><button type="button" class="btn" data-x>${esc(cancel || t('dlg.cancel'))}</button>${ok ? `<button type="submit" class="btn ${okClass}" data-ok>${esc(ok)}</button>` : ''}</div></form>`;
  document.body.append(d);
  const close = () => d.close();
  d.addEventListener('close', () => d.remove());
  d.addEventListener('mousedown', ev => { if (ev.target === d) close(); });
  $('[data-x]', d).onclick = close;
  $('form', d).onsubmit = async ev => {
    ev.preventDefault();
    const b = $('[data-ok]', d);
    if (!b || b.disabled) return;
    b.disabled = true;
    try { if (!onOk || (await onOk(d)) !== false) close(); } catch (err) { $('.err', d).textContent = err.message; } finally { b.disabled = false; }
  };
  if (setup) setup(d);
  d.showModal();
  ($('[autofocus]', d) || $('input, select', d) || $('[data-ok]', d) || $('[data-x]', d)).focus({ preventScroll: true });
  return d;
}
