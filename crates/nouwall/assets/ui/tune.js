// The stage on the Library screen and the settings of the wallpaper on it.
import { changesOf, clamp, cleared, draftOf, excerpt, fitted, kindOf, mmss, place, renderSize, stepOf, tabsOf, totalArea, trimmed } from './logic.js';
import { $, $$, actions, call, emptyHtml, entry, esc, icon, libUrl, monitorName, primary, redraw, screens, segHtml, setRangeFill, settingRow, spanned, store, switchHtml, t, toast, tx, ui, warnLine } from './page.js';
import { clearPreview, forgetThumb, pictures, pictureUrl, seek, shaderScale, showPicture, showPreview, shownPicture, smallPicture, videoLength, whenPlaying } from './preview.js';

let draft = null;             // settings being edited for the selected wallpaper
let draftId = null;
let dirty = false;
const kept = new Map();       // unsaved edits of other wallpapers, by id
let tab = '';                 // open tab under the preview
let drawn = '';               // what the controls were last drawn for
let drawnDraft = null;

const current = () => entry(ui.selected);
export function targetMonitor() {
  const v = $('#targetSel').value;
  if (spanned()) return { ...primary(), ...totalArea(ui.state.monitors) };
  return v === 'all' || v === '' ? primary() : ui.state.monitors.find(m => m.index === Number(v)) || primary();
}
const isPicture = e => e.kind === 'video' || e.kind === 'image';

/** Draw the stage for the selected wallpaper. Unsaved edits stay, also when something else changed it. */
export function renderStage() {
  const e = current(), before = $('#targetSel').value;
  $('#targetSel').innerHTML = `<option value="all">${tx('lib.allMonitors')}</option>` + (screens().length > 1 ? ui.state.monitors.map(m => `<option value="${m.index}">${esc(monitorName(m))} · ${m.width}×${m.height}</option>`).join('') : '');
  if ([...$('#targetSel').options].some(o => o.value === before)) $('#targetSel').value = before;
  $('#controls').hidden = !e;
  if (!e) { draft = draftId = null; drawn = ''; return clearPreview(); }
  if (draftId !== e.id) {
    if (draftId && dirty) kept.set(draftId, draft); else kept.delete(draftId);
    draft = kept.has(e.id) ? fitted(e, kept.get(e.id)) : draftOf(e);
    draftId = e.id;
  } else if (dirty) draft = fitted(e, draft);
  else {
    const saved = draftOf(e);
    if (JSON.stringify(saved) !== JSON.stringify(draft)) draft = saved;
  }
  changed();
  drawControls();
}

/** After every edit: the preview, the "not saved" mark and the buttons. */
function changed() {
  const e = current();
  dirty = Object.keys(changesOf(e, draft)).length > 0;
  $('#dirty').hidden = !dirty;
  $('#saveBtn').disabled = !dirty;
  $('#viewport').classList.toggle('pan', isPicture(e));
  showPreview(e, draft, targetMonitor());
}
function edit(key, value) {
  const [part, name] = key.split('.');
  draft = { ...draft, [part]: { ...draft[part], [name]: value } };
  drawnDraft = draft;
  changed();
}
const get = key => { const [part, name] = key.split('.'); return draft[part][name]; };

/** Save the edits; false when that did not work. */
export async function saveDraft() {
  const e = current();
  if (!e || !dirty) return true;
  const change = changesOf(e, draft);
  try { await call('tune', { id: e.id, change }); } catch (err) { toast(err.message, true); return false; }
  if (change.values) forgetThumb(e.id);
  return true;
}
export const hasEdits = () => dirty;
/** The wallpaper is gone; a new one may get its id. */
export function forgetEdits(id) {
  kept.delete(id);
  if (draftId === id) { draft = draftId = null; dirty = false; }
}
export function openTab(name) { tab = name; store.set('nouwall.ctl', name); drawControls(true); }

// ---------- controls ----------
const pct = v => Math.round(v * 100) + '%';
const pan = (neg, pos) => v => { const n = Math.round(Math.abs(v) * 100); return n ? t(v < 0 ? neg : pos, { n }) : t('pan.center'); };
const TEXT = {
  'display.zoom': pct, 'display.pan_x': pan('pan.left', 'pan.right'), 'display.pan_y': pan('pan.up', 'pan.down'),
  'adjust.brightness': pct, 'adjust.contrast': pct, 'adjust.saturation': pct, 'adjust.dim': pct,
  'adjust.blur': v => (v ? v.toFixed(1) + '%' : t('off')), 'motion.amount': pct, 'motion.seconds': v => t('unit.s', { n: Math.round(v) }),
  'playback.speed': v => v.toFixed(2) + '×',
};
const textOf = (key, v, step) => (TEXT[key] ? TEXT[key](v) : v.toFixed(Math.max(0, -Math.floor(Math.log10(step) + 1e-9))));
function slider(key, label, min, max, step, hint = '') {
  const v = get(key), id = 'd-' + key.replace('.', '-');
  return `<div class="ctl"><div class="ctl-h"><label for="${id}">${esc(label)}</label><span class="val" id="${id}-v">${esc(textOf(key, v, step))}</span></div><input type="range" id="${id}" data-d="${key}" min="${min}" max="${max}" step="${step}" value="${v}" aria-valuetext="${esc(textOf(key, v, step))}" style="--p:${(v - min) / (max - min) * 100}%">${hint ? `<div class="hint">${esc(hint)}</div>` : ''}</div>`;
}
const field = (label, body, hint = '', forId = '') => `<div class="ctl"><div class="ctl-h">${forId ? `<label for="${forId}">${esc(label)}</label>` : `<span class="lbl">${esc(label)}</span>`}</div>${body}${hint ? `<div class="hint">${esc(hint)}</div>` : ''}</div>`;
const seg = (key, label, options, hint) => field(label, segHtml(`data-a="dseg" data-k="${key}"`, label, options, get(key), 'full'), hint);

function paramHtml(p) {
  const key = 'values.' + p.name, id = 'd-values-' + p.name, v = get(key);
  const label = (ui.lang === 'id' && p.label_id) || p.label || p.name;
  if (p.kind === 'float') return slider(key, label, p.min, p.max, stepOf(p.min, p.max));
  if (p.kind === 'color') return field(label, `<label class="color"><input type="color" id="${id}" data-d="${key}" value="${esc(v)}"><span class="mono">${esc(v)}</span></label>`, '', id);
  if (p.kind === 'bool') return field(label, switchHtml(`id="${id}" data-d="${key}"`, label, v));
  if (p.options.length <= 4 && p.options.join('').length <= 32) return seg(key, label, p.options.map((o, i) => [i, o]));
  return field(label, `<select id="${id}" data-d="${key}">${p.options.map((o, i) => `<option value="${i}"${i === v ? ' selected' : ''}>${esc(o)}</option>`).join('')}</select>`, '', id);
}

function resolutionHtml(e) {
  const m = targetMonitor(), shader = e.kind === 'shader', saved = draft.display.resolution, tier = Math.round(ui.state.tier.budget.render_scale * 100);
  const options = [['', shader ? t('res.autoTier', { n: tier }) : t('res.native', { w: m.width, h: m.height })]];
  if (shader && tier < 100) options.push([m.height, t('res.full', { w: m.width, h: m.height })]);
  for (const h of [2160, 1440, 1080, 900, 720, 540]) if (h < m.height) options.push([h, `${h}p · ${Math.round(m.width * h / m.height)}×${h}`]);
  if (saved && !options.some(o => o[0] === saved)) options.push([saved, saved + 'p']);
  let value, hint;
  if (shader) {
    const s = shaderScale(draft, m);
    value = pct(s); hint = s < 1 ? t('res.shaderScaled', { w: Math.round(m.width * s), h: Math.round(m.height * s) }) : t('res.shaderFull');
  } else {
    const [w, h] = renderSize(draft.display, m.width, m.height), n = Math.round((1 - w * h / (m.width * m.height)) * 100);
    value = `${w}×${h}`; hint = n > 0 ? t('res.videoScaled', { w, h, n }) : t('res.videoFull');
  }
  return `<div class="ctl"><div class="ctl-h"><label for="resSel">${tx('lib.res')}</label><span class="val">${esc(value)}</span></div><select id="resSel">${options.map(([v, x]) => `<option value="${v}"${(saved || '') === v ? ' selected' : ''}>${esc(x)}</option>`).join('')}</select><div class="hint">${esc(hint)}</div></div>`;
}

function motionHtml() {
  const moving = draft.motion.style !== 'none';
  return seg('motion.style', t('motion.label'), ['none', 'zoom', 'pan'].map(k => [k, t('motion.' + k)]), t(moving ? 'motion.hint' : 'motion.none.hint'))
    + (moving ? slider('motion.amount', t('motion.amount'), 0.02, 0.3, 0.01) + slider('motion.seconds', t('motion.seconds'), 10, 600, 10) : '');
}

/** A shader that moves with the sound, and whether it may. */
function soundNote(e) {
  if (!e.sound) return '';
  const on = ui.state.config.general.sound_reaction;
  return warnLine(on ? 'ok' : 'info', t('sound.reacts'), t(on ? 'sound.on' : 'sound.off'), on ? '' : `<button type="button" class="btn sm" data-a="toGeneral">${tx('sound.open')}</button>`);
}

const DRAW = {
  params: e => (e.sound ? `<div class="wide">${soundNote(e)}</div>` : '') + e.params.map(paramHtml).join(''),
  colour: e => slider('adjust.brightness', t('adj.brightness'), 0, 2, 0.05) + slider('adjust.contrast', t('adj.contrast'), 0, 2, 0.05) + slider('adjust.saturation', t('adj.saturation'), 0, 2, 0.05)
    + slider('adjust.dim', t('adj.dim'), 0, 0.9, 0.05, t('adj.dim.hint')) + (e.can_blur ? slider('adjust.blur', t('adj.blur'), 0, 5, 0.1) : '')
    + (e.kind === 'video' ? `<div class="wide hint">${tx('adj.video')}</div>` : ''),
  display(e) {
    if (e.kind === 'shader') return resolutionHtml(e);
    if (e.kind === 'web') return slider('display.zoom', t('lib.zoom'), 0.5, 2, 0.05, t('lib.zoom.hint'));
    return seg('display.fit', t('lib.fit'), ['cover', 'contain', 'stretch', 'center'].map(k => [k, t('fit.' + k)]), t(`fit.${draft.display.fit}.long`))
      + slider('display.zoom', t('lib.size'), 0.5, 2, 0.05, t('lib.size.hint')) + slider('display.pan_x', t('lib.panX'), -1, 1, 0.05) + slider('display.pan_y', t('lib.panY'), -1, 1, 0.05, t('lib.pan.hint'))
      + resolutionHtml(e) + (e.kind === 'image' ? motionHtml() : '');
  },
  playback: () => slider('playback.speed', t('play.speed'), 0.25, 4, 0.05, t('play.speed.hint'))
    + field(t('play.trim'), `<div class="trim" id="trim"><div class="track"></div><div class="part" id="trimPart"></div><div class="head" id="trimHead"></div><button type="button" role="slider" data-h="start" aria-label="${tx('play.start')}"></button><button type="button" role="slider" data-h="end" aria-label="${tx('play.end')}"></button></div><div class="mono muted" id="trimVal"></div>`, t('play.trim.hint')),
  slides() {
    const s = draft.slideshow, every = [30, 60, 300, 600, 1800, 3600, 86400];
    if (!every.includes(s.interval_seconds)) every.push(s.interval_seconds);
    return `<div class="wide" id="slideBox"></div>`
      + field(t('slides.every'), `<select id="d-slideshow-interval_seconds" data-d="slideshow.interval_seconds" data-num>${every.sort((a, b) => a - b).map(n => `<option value="${n}"${n === s.interval_seconds ? ' selected' : ''}>${esc(duration(n))}</option>`).join('')}</select>`, '', 'd-slideshow-interval_seconds')
      + seg('slideshow.order', t('order.label'), [['sequence', t('order.sequence')], ['shuffle', t('order.shuffle')]])
      + field(t('slides.sub'), switchHtml('id="d-slideshow-subfolders" data-d="slideshow.subfolders"', t('slides.sub'), s.subfolders));
  },
};
/** "5 minutes" */
export function duration(s) {
  const [n, unit] = s % 86400 === 0 ? [s / 86400, 'day'] : s % 3600 === 0 ? [s / 3600, 'hour'] : s % 60 === 0 ? [s / 60, 'minute'] : [s, 'second'];
  return t(`every.${unit}${n === 1 ? '1' : ''}`, { n });
}

function drawControls(again) {
  const e = current(), tabs = tabsOf(e), m = targetMonitor();
  tab ||= store.get('nouwall.ctl') || '';
  const open = tabs.includes(tab) ? tab : tabs[0];
  const key = JSON.stringify([ui.lang, open, e.id, tabs, e.params, e.errors, e.sound && ui.state.config.general.sound_reaction, m, ui.state.tier.budget]);
  if (!again && key === drawn && draft === drawnDraft) return;
  drawn = key; drawnDraft = draft;
  redraw($('#ctlTabs'), tabs.map(k => `<button type="button" data-a="ctl" data-v="${k}" aria-pressed="${k === open}">${tx('ctl.' + k)}</button>`).join(''));
  $('#ctlTabs').hidden = tabs.length < 2;
  if (open === 'source') return drawSource(e);
  redraw($('#ctlBody'), `<div class="ctl-grid">${DRAW[open](e)}</div>`);
  if (open === 'playback') drawTrim();
  if (open === 'slides') drawSlides(e);
}
const redrawControls = () => { drawnDraft = null; drawControls(); };

Object.assign(actions, {
  ctl(b) { openTab(b.dataset.v); },
  dseg(b) { const v = b.dataset.v; edit(b.dataset.k, b.dataset.k.startsWith('values.') ? Number(v) : v); redrawControls(); },
  reset() { draft = cleared(current()); changed(); redrawControls(); },
  async save() { if (await saveDraft()) toast(t('toast.saved')); },
  picture(b) { showPicture(Number(b.dataset.v)); $$('.slide .pic').forEach(x => x.setAttribute('aria-pressed', String(x === b))); },
  async editShader() { try { await call('edit_shader', { id: ui.selected }); } catch (err) { toast(err.message, true); } },
});
$('#controls').addEventListener('input', ev => {
  const el = ev.target, key = el.dataset.d;
  if (el.type === 'range') {
    setRangeFill(el);
    const v = Number(el.value), text = textOf(key, v, Number(el.step));
    $(`#${el.id}-v`).textContent = text; el.setAttribute('aria-valuetext', text);
    edit(key, v);
  } else if (el.type === 'color') { el.nextElementSibling.textContent = el.value; edit(key, el.value); }
});
$('#controls').addEventListener('change', ev => {
  const el = ev.target, key = el.dataset.d;
  if (el.id === 'targetSel') { changed(); redrawControls(); }
  else if (el.id === 'resSel') { edit('display.resolution', el.value ? Number(el.value) : null); redrawControls(); }
  else if (el.type === 'checkbox') { edit(key, el.checked); if (key === 'slideshow.subfolders') drawSlides(current()); }
  else if (el.tagName === 'SELECT') edit(key, Number(el.value));
});

// ---------- trim ----------
let head = 0;
whenPlaying(s => {
  // The length is only known once the video is loaded.
  if ($('#trim') && !$('#trim').dataset.length) drawTrim();
  head = s;
  const d = videoLength();
  if ($('#trimHead') && d) $('#trimHead').style.left = clamp(s / d, 0, 1) * 100 + '%';
});
function drawTrim() {
  const box = $('#trim'), d = videoLength();
  if (!box) return;
  $$('button', box).forEach(b => { b.disabled = !d; });
  if (!d) { $('#trimVal').textContent = t('play.unknown'); return; }
  box.dataset.length = d;
  const p = draft.playback, at = { start: p.start, end: p.end ?? d };
  Object.assign($('#trimPart').style, { left: at.start / d * 100 + '%', width: (at.end - at.start) / d * 100 + '%' });
  $$('button', box).forEach(b => {
    const v = at[b.dataset.h];
    b.style.left = v / d * 100 + '%';
    b.setAttribute('aria-valuemin', 0); b.setAttribute('aria-valuemax', d.toFixed(1)); b.setAttribute('aria-valuenow', v.toFixed(1)); b.setAttribute('aria-valuetext', mmss(v));
  });
  $('#trimVal').textContent = t('play.range', { a: mmss(at.start), b: mmss(at.end), all: mmss(d) });
}
function moveTrim(handle, v) {
  const d = videoLength();
  if (!d) return;
  const p = trimmed(draft.playback, handle, v, d);
  draft = { ...draft, playback: p }; drawnDraft = draft;
  changed(); drawTrim();
  seek(handle === 'start' ? p.start : Math.max(p.start, (p.end ?? d) - 1));
}
$('#controls').addEventListener('keydown', ev => {
  const h = ev.target.closest('#trim button'), step = { ArrowLeft: -0.5, ArrowDown: -0.5, ArrowRight: 0.5, ArrowUp: 0.5, PageDown: -5, PageUp: 5 }[ev.key];
  if (!h || !step) return;
  ev.preventDefault();
  moveTrim(h.dataset.h, (h.dataset.h === 'start' ? draft.playback.start : draft.playback.end ?? videoLength()) + step);
});
$('#controls').addEventListener('pointerdown', ev => {
  const box = ev.target.closest('#trim'), d = videoLength();
  if (!box || ev.button !== 0 || !d) return;
  const at = e2 => { const r = box.getBoundingClientRect(); return (e2.clientX - r.left) / r.width * d; };
  const near = Math.abs(at(ev) - draft.playback.start) < Math.abs(at(ev) - (draft.playback.end ?? d)) ? 'start' : 'end';
  const h = ev.target.dataset.h || near;
  ev.preventDefault();
  $(`[data-h="${h}"]`, box).focus();
  box.setPointerCapture(ev.pointerId);
  moveTrim(h, at(ev));
  box.onpointermove = e2 => moveTrim(h, at(e2));
  box.onpointerup = box.onpointercancel = () => { box.onpointermove = null; };
});

// ---------- slideshow pictures ----------
const MANY = 12;
const count = n => n.toLocaleString(ui.lang);
async function drawSlides(e) {
  const box = $('#slideBox'), { subfolders } = draft.slideshow;
  const old = () => !box.isConnected || draft?.slideshow?.subfolders !== subfolders;
  let p;
  try { p = await pictures(e, subfolders); } catch (err) { if (!old()) box.innerHTML = warnLine('warn', t('slides.missing'), err.message); return; }
  if (old()) return;
  const shown = p.files.slice(0, MANY);
  box.innerHTML = `<div class="src-file">${icon('folder')}<div class="t"><b>${tx('slides.count', { n: count(p.total) })}</b><span class="mono" title="${esc(p.folder)}">${esc(p.folder)}</span></div></div>
    <div class="slides">${shown.map((f, n) => `<div class="slide"><button type="button" class="pic" data-a="picture" data-v="${n}" aria-pressed="${n === shownPicture()}" title="${esc(f)}"><div class="thumb image">${icon('image')}</div>${esc(f.split('/').pop())}</button></div>`).join('')}</div>
    ${p.files.length > MANY ? `<div class="hint">${tx('slides.more', { n: count(p.total - MANY) })}</div>` : ''}${p.total > p.files.length ? `<div class="hint">${tx('slides.part', { n: count(p.files.length) })}</div>` : ''}<div class="hint">${tx('slides.hint')}</div>`;
  const boxes = $$('.slide .thumb', box);
  // One after the other: photos are large.
  for (let n = 0; n < shown.length && !old(); n++) {
    const url = await smallPicture(pictureUrl(p, shown[n]));
    if (url) boxes[n].innerHTML = `<img alt="" src="${url}">`;
  }
}

// ---------- shader source ----------
async function drawSource(e) {
  const errors = e.errors || [], first = errors[0], shown = ui.state.monitors.some(m => m.wallpaper === e.id);
  const status = first ? warnLine('critical', t(errors.length > 1 ? 'src.errors' : 'src.error', { n: errors.length }), t('src.error.sub'))
    : shown ? warnLine('ok', e.reloaded ? t('src.reloaded', { time: new Date(e.reloaded * 1000).toLocaleTimeString(ui.lang, { hour: '2-digit', minute: '2-digit', second: '2-digit' }) }) : t('src.ok'), t('src.ok.sub')) : warnLine('info', t('src.idle'), t('src.idle.sub'));
  const list = errors.slice(0, 5).map(x => `<li>${x.line ? `<b>${tx('src.line', { n: x.line })}</b> ` : ''}${esc(x.message)}</li>`).join('');
  redraw($('#ctlBody'), `<div class="stack"><div class="src-file">${icon('code')}<div class="t"><b>${esc(e.entry)}</b><span class="mono" title="${esc(e.id)}/${esc(e.entry)}">${esc(e.id)}/${esc(e.entry)}</span></div><button type="button" class="btn sm" data-a="editShader">${icon('external')}${tx('src.open')}</button></div>
    ${status}${list ? `<ul class="reasons">${list}</ul>` : ''}${soundNote(e)}<div id="srcCode"></div></div>`);
  if (!first || !first.line) return;
  let source;
  try { const r = await fetch(libUrl(e), { cache: 'no-store' }); if (!r.ok) return; source = await r.text(); } catch (_) { return; }
  const box = $('#srcCode'), lines = excerpt(source, first.line);
  if (!box || !lines.length || current() !== entry(e.id)) return;
  box.innerHTML = `<pre class="code src" tabindex="0" aria-label="${tx('src.lines', { a: lines[0][0], b: lines[lines.length - 1][0] })}">${lines.map(([n, text]) => `<span class="ln${n === first.line ? ' bad' : ''}" data-n="${n}">${esc(text) || ' '}</span>${n === first.line ? `<span class="ln note" data-n="">${' '.repeat(Math.max(0, (first.column || 1) - 1))}^ ${esc(first.message)}</span>` : ''}`).join('')}</pre>`;
}

// ---------- move and size the picture on the stage ----------
function sync(...keys) {
  for (const key of keys) {
    const el = $('#d-' + key.replace('.', '-'));
    if (!el) continue;
    el.value = get(key); setRangeFill(el);
    const text = textOf(key, get(key), Number(el.step));
    $(`#${el.id}-v`).textContent = text; el.setAttribute('aria-valuetext', text);
  }
}
$('#viewport').addEventListener('pointerdown', ev => {
  const box = ev.currentTarget, e = current(), el = $(':scope > video, :scope > img', box);
  if (ev.button !== 0 || !e || !isPicture(e) || !el) return;
  const w = el.videoWidth || el.naturalWidth, h = el.videoHeight || el.naturalHeight;
  if (!w) return;
  const m = targetMonitor(), k = box.clientWidth / m.width, r = place(draft.display, w, h, m.width, m.height);
  // How far the picture can move on the preview, in pixels.
  const room = [(m.width - r.w) / 2 * k, (m.height - r.h) / 2 * k], from = { x: ev.clientX, y: ev.clientY, px: draft.display.pan_x, py: draft.display.pan_y };
  const to = (start, delta, space) => (Math.abs(space) > 1 ? Math.round(clamp(start + delta / space, -1, 1) * 100) / 100 : start);
  box.setPointerCapture(ev.pointerId);
  box.onpointermove = e2 => {
    draft = { ...draft, display: { ...draft.display, pan_x: to(from.px, e2.clientX - from.x, room[0]), pan_y: to(from.py, e2.clientY - from.y, room[1]) } };
    drawnDraft = draft;
    changed(); sync('display.pan_x', 'display.pan_y');
  };
  box.onpointerup = box.onpointercancel = () => { box.onpointermove = null; };
});
$('#viewport').addEventListener('wheel', ev => {
  const e = current();
  if (!ev.ctrlKey || !e || !isPicture(e)) return;
  ev.preventDefault();
  edit('display.zoom', clamp(Math.round((draft.display.zoom - Math.sign(ev.deltaY) * 0.05) * 100) / 100, 0.5, 2));
  sync('display.zoom');
}, { passive: false });
