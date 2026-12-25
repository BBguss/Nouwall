// The Playlists screen: what each monitor shows and when it changes.
import { EVERY, KINDS, bySlot, clamp, dayParts, editable, freeTime, hhmm, kindOf, minutes, moveItem, planOf, withItem, withKind } from './logic.js';
import { $, $$, KIND_ICON, actions, call, chip, dialog, emptyHtml, entry, esc, icon, kindName, monitorName, openMenu, redraw, run, screens, segHtml, setRangeFill, settingRow, switchHtml, t, titleOf, toast, tx, ui, wallpaperOptions } from './page.js';
import { awake, onAwake } from './pace.js';
import { backAttr, thumbHtml } from './preview.js';

let shown = 0;                // index of the monitor on the screen
const drafts = new Map();     // unsaved plans, by monitor
const saved = i => ui.state.page.monitors[i].plan;
const plan = () => drafts.get(shown) || editable(saved(shown));
const changed = i => drafts.has(i) && JSON.stringify(planOf(drafts.get(i))) !== JSON.stringify(planOf(editable(saved(i))));
const now = () => { const d = new Date(); return d.getHours() * 60 + d.getMinutes(); };

/** Open the screen with one monitor. */
export function openPlaylist(i) { shown = i; actions.tab({ dataset: { tab: 'playlists' } }); }

export function renderPlaylists() {
  const ms = screens(), box = $('#tab-playlists');
  if (!ms.length) { box.innerHTML = emptyHtml('monitor', '', t('mon.none')); return; }
  shown = clamp(shown, 0, ms.length - 1);
  for (const i of [...drafts.keys()]) if (!ui.state.monitors[i] || !changed(i)) drafts.delete(i);
  redraw(box, `${ms.length > 1 ? `<div class="pl-bar">${segHtml('data-a="plMonitor"', t('lib.target'), ms.map(m => [m.index, monitorName(m) + (changed(m.index) ? ' *' : '')]), shown)}</div>` : ''}
    <div class="pl-grid"><div class="panel" id="plMain">${mainHtml()}</div><div class="stack pl-side"><div class="panel">${whenHtml()}</div><div class="panel stage">${nowHtml()}</div></div></div>`);
  const fade = $('[data-pl="fade_seconds"]', box);
  if (fade) setRangeFill(fade);
  followClock();
}

// ---------- the list ----------
const everyText = n => (n === 0 ? t('every.never') : n === 1440 ? t('every.day1') : n % 60 ? t('every.minute' + (n === 1 ? '1' : ''), { n }) : t('every.hour' + (n === 60 ? '1' : ''), { n: n / 60 }));
function summary(p) {
  if (!p.on) return t('pl.off');
  if (p.kind === 'theme') return t('pl.sub.theme');
  if (p.kind === 'time') return t('pl.sub.time', { n: p.slots.length });
  return t(p.interval_minutes ? 'pl.sub.interval' : 'pl.sub.hand', { n: p.items.length, every: everyText(p.interval_minutes) });
}
function mainHtml() {
  const p = plan(), dirty = changed(shown), others = ui.state.page.monitors[shown].other_rules, any = p.kind === 'time' ? p.slots.length : p.items.length;
  return `<div class="panel-h wrap"><div class="ico">${icon('playlist')}</div><div class="t"><h2>${esc(monitorName({ index: shown }))}</h2><p>${esc(summary(p))}</p></div>${p.kind !== 'theme' && any ? `<button type="button" class="btn sm" data-a="plAdd">${icon('plus')}${tx('pl.add')}</button>` : ''}${switchHtml('data-pl="on"', t('pl.use'), p.on)}</div>
    <div class="${p.on || !any && p.kind !== 'theme' ? '' : 'off-list'}">${p.kind === 'theme' ? themeHtml(p) : any ? (p.kind === 'time' ? dayHtml(p) + slotsHtml(p) : itemsHtml(p)) : emptyHtml('playlist', '', t('pl.empty'), `<button type="button" class="btn sm" data-a="plAdd">${icon('plus')}${tx('pl.add')}</button>`)}</div>
    ${others ? `<p class="hint">${tx('pl.others', { n: others })}</p>` : ''}
    <div class="actionbar">${screens().length > 1 ? `<button type="button" class="btn ghost sm" data-a="plCopy" aria-haspopup="menu">${icon('copy')}${tx('pl.copy')}</button>` : ''}<span class="grow"></span>${dirty ? `<span class="dirty-dot">${tx('lib.unsaved')}</span>` : ''}<button type="button" class="btn ghost sm" data-a="plUndo"${dirty ? '' : ' disabled'}>${icon('rotate')}${tx('pl.undo')}</button><button type="button" class="btn primary" data-a="plSave"${dirty ? '' : ' disabled'}>${icon('check')}${tx('lib.save')}</button></div>`;
}
const about = (id, extra = '') => { const e = entry(id); return `${thumbHtml(e, false)}<div class="t"><b title="${esc(e ? titleOf(e) : id)}">${e ? esc(titleOf(e)) : tx('wp.gone', { id })}</b><span>${e ? esc(kindName(kindOf(e))) : ''}${extra}</span></div>`; };
const removeButton = (k, id) => `<button type="button" class="btn ghost sm icon" data-a="plRemove" data-v="${k}" aria-label="${tx('pl.removeOne', { title: titleOf(entry(id)) || id })}" title="${tx('del.ok')}">${icon('x')}</button>`;
function itemsHtml(p) {
  const s = ui.state.monitors[shown], live = p.on && s.showing && s.showing.source.kind === 'playlist' ? s.wallpaper : null;
  return `<ol class="pl-list" id="plList">${p.items.map((id, k) => `<li class="pl-row" data-k="${k}"><button type="button" class="grip" data-grip="${k}" aria-label="${tx('pl.move', { title: titleOf(entry(id)) || id, n: k + 1, all: p.items.length })}" title="${tx('pl.drag')}">${icon('grip')}</button>${about(id)}<div>${id === live ? chip(t('pl.now'), 'play', 'ok') : ''}</div>${removeButton(k, id)}</li>`).join('')}</ol>`;
}
function slotsHtml(p) {
  const at = now(), order = bySlot(p.slots), live = p.on && order.length ? (order.filter(s => minutes(s.from) <= at).pop() || order[order.length - 1]) : null;
  return `<ol class="pl-list">${order.map(s => { const k = p.slots.indexOf(s), name = titleOf(entry(s.wallpaper)) || s.wallpaper; return `<li class="pl-row"><span class="grip" aria-hidden="true">${icon('clock')}</span>${about(s.wallpaper)}<div>${s === live ? chip(t('pl.now'), 'play', 'ok') : ''}<input type="time" data-pl="from" data-k="${k}" value="${esc(s.from)}" required aria-label="${tx('pl.startOf', { title: name })}"></div>${removeButton(k, s.wallpaper)}</li>`; }).join('')}</ol>`;
}
function dayHtml(p) {
  const text = bySlot(p.slots).map(s => `${s.from} ${titleOf(entry(s.wallpaper)) || s.wallpaper}`).join(', ');
  return `<div class="day"><div class="day-track" role="img" aria-label="${tx('pl.day', { list: text })}">${dayParts(p.slots).map(([a, b, id]) => `<div title="${esc(titleOf(entry(id)) || id)}" ${backAttr(entry(id), `left:${a / 14.4}%;width:${(b - a) / 14.4}%`)}></div>`).join('')}<i style="left:${now() / 14.4}%" title="${tx('pl.nowAt', { time: hhmm(now()) })}"></i></div><div class="day-scale" aria-hidden="true"><span>00:00</span><span>06:00</span><span>12:00</span><span>18:00</span><span>24:00</span></div></div>`;
}
function themeHtml(p) {
  return `<div class="slots">${[['light', 'sun'], ['dark', 'moon']].map(([k, ic]) => `<div class="slot"><div class="h">${icon(ic)}${tx('theme.' + k)}${p.on && ui.state.page.windows_theme === k ? chip(t('pl.now'), 'check', 'ok') : ''}</div>${thumbHtml(entry(p[k]), false)}<select data-pl="${k}" aria-label="${tx('pl.for.' + k)}">${wallpaperOptions(p[k], t('pl.noChange'))}</select></div>`).join('')}</div>`;
}

// ---------- when, and what is on now ----------
function whenHtml() {
  const p = plan(), every = EVERY.includes(p.interval_minutes) ? EVERY : [...EVERY, p.interval_minutes];
  const rows = p.kind === 'interval'
    ? settingRow(t('pl.every'), '', `<select data-pl="interval_minutes" aria-label="${tx('pl.every')}">${every.map(n => `<option value="${n}"${n === p.interval_minutes ? ' selected' : ''}>${esc(everyText(n))}</option>`).join('')}</select>`) + settingRow(t('order.shuffle'), t('pl.shuffle.sub'), switchHtml('data-pl="shuffle"', t('order.shuffle'), p.order === 'shuffle')) + fadeHtml(p)
    : p.kind === 'time' ? settingRow(t('pl.times'), t('pl.times.sub'), '')
      : settingRow(t(ui.state.page.windows_theme === 'light' ? 'pl.windowsLight' : 'pl.windowsDark'), t('pl.windows.sub'), '');
  return `<div class="panel-h"><div class="ico">${icon('clock')}</div><div><h2>${tx('pl.when')}</h2><p>${tx('pl.when.sub', { monitor: monitorName({ index: shown }) })}</p></div></div>${segHtml('data-a="plKind"', t('pl.when'), ['interval', 'time', 'theme'].map(k => [k, t('pl.kind.' + k)]), p.kind, 'full')}<div class="rows">${rows}</div>`;
}
const fadeText = n => t('unit.s', { n: n.toLocaleString(ui.lang, { minimumFractionDigits: 1 }) });
function fadeHtml(p) {
  const s = p.fade_seconds, allowed = ui.state.config.general.crossfade;
  return settingRow(t('pl.fade'), t(allowed ? 'pl.fade.sub' : 'pl.fade.off'), switchHtml('data-pl="fade"', t('pl.fade'), allowed && s > 0, !allowed))
    + (allowed && s > 0 ? `<div class="srow"><div class="t"><b>${tx('pl.fadeTime')}</b><span id="fadeLabel">${fadeText(s)}</span></div><div class="ctrl"><input type="range" data-pl="fade_seconds" min="0.5" max="${Math.max(5, s)}" step="0.5" value="${s}" aria-label="${tx('pl.fadeTime')}" aria-valuetext="${fadeText(s)}"></div></div>` : '');
}
/** Why the monitor shows what it shows. */
export function reason(m) {
  const s = m.showing ? m.showing.source : { kind: 'none' }, p = ui.state.page.monitors[m.index].plan;
  if (s.kind === 'app') return t('why.app', { program: s.program });
  if (s.kind === 'playlist') {
    const list = (ui.state.config.playlist.find(x => x.id === s.id) || {}), k = (list.items || []).indexOf(m.wallpaper);
    const next = list.order === 'sequence' && list.items.length > 1 && k >= 0 ? entry(list.items[(k + 1) % list.items.length]) : null;
    return next ? t('why.next', { title: titleOf(next) }) : t('why.playlist');
  }
  if (s.kind === 'schedule') return t('why.schedule');
  return t(p.mode === 'time' || p.mode === 'theme' ? 'why.held' : 'why.fixed');
}
function nowHtml() {
  const m = ui.state.monitors[shown], e = entry(m.wallpaper), step = m.showing && m.showing.source.kind === 'playlist' && saved(shown).items.length > 1;
  const button = (cmd, ic) => `<button type="button" class="btn ghost sm icon" data-a="plStep" data-v="${cmd}" aria-label="${tx('pl.' + cmd)}" title="${tx('pl.' + cmd)}">${icon(ic)}</button>`;
  return `<div class="vp-frame"><div class="viewport still" ${backAttr(e)}>${e ? '' : `<div class="vp-msg">${icon('monitor')}<div>${tx('mon.noWallpaper')}</div></div>`}</div></div>
    <div class="now"><div class="t"><b>${e ? esc(titleOf(e)) : tx('mon.noWallpaper')}</b><span>${esc(reason(m))}</span></div>${step ? button('previous', 'prev') + button('next', 'next') : ''}</div>`;
}

// ---------- editing ----------
function edit(change) { drafts.set(shown, { ...plan(), ...change }); renderPlaylists(); }
const keep = i => i === undefined ? undefined : $(`[data-grip="${i}"]`)?.focus();
function move(from, to) {
  const p = plan();
  if (to < 0 || to >= p.items.length || to === from) return;
  edit({ items: moveItem(p.items, from, to) });
  keep(to);
}
/** Choose wallpapers for a list. */
function pickWallpapers(title, list, onOk) {
  dialog({
    ic: 'plus', title, ok: t('pl.add'),
    body: `<div class="pick-list">${list.map(e => `<button type="button" data-id="${esc(e.id)}" aria-pressed="false">${thumbHtml(e, false)}<div><b>${esc(titleOf(e))}</b><small>${icon(KIND_ICON[kindOf(e)])}${esc(kindName(kindOf(e)))}</small></div>${icon('check')}</button>`).join('')}</div>`,
    setup(d) {
      const ok = $('[data-ok]', d);
      ok.disabled = true;
      $('.pick-list', d).onclick = ev => {
        const b = ev.target.closest('button');
        if (!b) return;
        b.setAttribute('aria-pressed', String(b.getAttribute('aria-pressed') !== 'true'));
        ok.disabled = !$('.pick-list [aria-pressed="true"]', d);
      };
    },
    onOk(d) { onOk($$('.pick-list [aria-pressed="true"]', d).map(b => b.dataset.id)); },
  });
}
const sorted = list => [...list].sort((a, b) => KINDS.indexOf(kindOf(a)) - KINDS.indexOf(kindOf(b)) || titleOf(a).localeCompare(titleOf(b)));

/** From the menu of a wallpaper: put it into the playlist of some monitors. */
export function addToPlaylist(e) {
  const ms = screens();
  const row = m => {
    const p = saved(m.index), usesList = p.mode === 'off' || p.mode === 'interval';
    return settingRow(monitorName(m), usesList ? t('pl.count', { n: p.items.length }) + (p.mode === 'off' ? ' · ' + t('pl.isOff') : '') : t('pl.otherKind'), switchHtml(`data-m="${m.index}"`, monitorName(m), usesList && p.items.includes(e.id), !usesList));
  };
  dialog({
    ic: 'playlist', title: t('pl.addTitle', { title: titleOf(e) }), body: `<div class="rows">${ms.map(row).join('')}</div>`, ok: t('lib.save'),
    async onOk(d) {
      for (const box of $$('[data-m]', d)) {
        const i = Number(box.dataset.m), p = saved(i), has = p.items.includes(e.id);
        if (box.disabled || box.checked === has) continue;
        await call('plan', { monitor: i, plan: withItem(p, e.id, box.checked) });
        // Changes that are not saved yet would take it back later.
        if (drafts.has(i)) drafts.set(i, withItem(drafts.get(i), e.id, box.checked));
      }
      toast(t('pl.updated'));
    },
  });
}

Object.assign(actions, {
  plMonitor(b) { shown = Number(b.dataset.v); renderPlaylists(); },
  plKind(b) { edit(withKind(plan(), b.dataset.v)); },
  plRemove(b) {
    const p = plan(), k = Number(b.dataset.v);
    if (p.kind === 'time') edit({ slots: p.slots.filter((_, i) => i !== k) }); else edit({ items: p.items.filter((_, i) => i !== k) });
    ($('[data-a="plRemove"]') || $('[data-a="plAdd"]')).focus();
  },
  plAdd() {
    const p = plan(), list = sorted(p.kind === 'time' ? ui.state.library : ui.state.library.filter(e => !p.items.includes(e.id)));
    if (!list.length) return toast(t('pl.allIn'));
    pickWallpapers(t('pl.addTo', { monitor: monitorName({ index: shown }) }), list, ids => {
      // A list that was empty is meant to be used.
      const on = p.on || !(p.kind === 'time' ? p.slots : p.items).length;
      if (p.kind === 'interval') return edit({ on, items: [...p.items, ...ids] });
      const slots = [...p.slots];
      for (const wallpaper of ids) slots.push({ from: freeTime(slots), wallpaper });
      edit({ on, slots });
    });
  },
  async plStep(b) { await run(b.dataset.v, { monitor: shown }); },
  plUndo() { drafts.delete(shown); renderPlaylists(); },
  async plSave() {
    const i = shown, p = drafts.get(i);
    if (p && await run('plan', { monitor: i, plan: planOf(p) }, t('pl.saved', { monitor: monitorName({ index: i }) }))) drafts.delete(i);
  },
  plCopy(b) {
    openMenu(b, ui.state.monitors.filter(m => m.index !== shown).map(m => ['monitor', monitorName(m), () => {
      drafts.set(m.index, structuredClone(plan()));
      shown = m.index; renderPlaylists();
      toast(t(changed(shown) ? 'pl.copied' : 'pl.same', { monitor: monitorName(m) }));
    }]), t('pl.copy'));
  },
});

const box = $('#tab-playlists');
box.addEventListener('change', ev => {
  const el = ev.target, key = el.dataset.pl;
  if (!key) return;
  if (key === 'on') edit({ on: el.checked });
  else if (key === 'shuffle') edit({ order: el.checked ? 'shuffle' : 'sequence' });
  else if (key === 'fade') edit({ fade_seconds: el.checked ? 1 : 0 });
  else if (key === 'interval_minutes' || key === 'fade_seconds') edit({ [key]: Number(el.value) });
  else if (key !== 'from') edit({ [key]: el.value || null });
});
box.addEventListener('input', ev => {
  if (ev.target.dataset.pl !== 'fade_seconds') return;
  const text = fadeText(Number(ev.target.value));
  setRangeFill(ev.target);
  $('#fadeLabel').textContent = text; ev.target.setAttribute('aria-valuetext', text);
});
// The list is sorted by time only when the field is left, so typing is not interrupted.
box.addEventListener('focusout', ev => {
  const el = ev.target;
  if (el.dataset.pl !== 'from') return;
  const k = Number(el.dataset.k), slots = plan().slots;
  if (!slots[k] || slots[k].from === el.value) return;
  if (!el.value) { el.value = slots[k].from; return; }
  const next = ev.relatedTarget && box.contains(ev.relatedTarget) ? ev.relatedTarget : null;
  setTimeout(() => { edit({ slots: slots.map((s, i) => (i === k ? { ...s, from: el.value } : s)) }); if (next && next.dataset.k) $(`[data-pl="from"][data-k="${next.dataset.k}"]`)?.focus(); }, 0);
});
box.addEventListener('keydown', ev => {
  if (ev.key === 'Enter' && ev.target.dataset.pl === 'from') ev.target.blur();
  const g = ev.target.closest('button.grip'), step = { ArrowUp: -1, ArrowDown: 1 }[ev.key];
  if (!g || !step) return;
  ev.preventDefault();
  move(Number(g.dataset.grip), Number(g.dataset.grip) + step);
});
box.addEventListener('pointerdown', ev => {
  const g = ev.target.closest('button.grip');
  if (!g || ev.button !== 0) return;
  ev.preventDefault();
  g.focus();
  const row = g.closest('.pl-row'), list = row.parentNode, from = Number(row.dataset.k);
  let y = ev.clientY;
  row.classList.add('drag');
  g.setPointerCapture(ev.pointerId);
  g.onpointermove = e2 => {
    const d = e2.clientY - y, next = row.nextElementSibling, last = row.previousElementSibling;
    if (next && d > next.offsetHeight / 2) { y += next.offsetHeight; list.insertBefore(next, row); } else if (last && -d > last.offsetHeight / 2) { y -= last.offsetHeight; list.insertBefore(last, row.nextElementSibling); }
    row.style.transform = `translateY(${e2.clientY - y}px)`;
  };
  g.onpointerup = g.onpointercancel = () => {
    g.onpointermove = null;
    row.classList.remove('drag');
    row.style.transform = '';
    move(from, [...list.children].indexOf(row));
  };
});
// The mark for "now" and the row it belongs to move with the clock.
let minute = 0;
const showsNow = () => ui.tab === 'playlists' && !!ui.state && plan().kind === 'time' && awake();
function followClock() {
  clearTimeout(minute);
  if (showsNow()) minute = setTimeout(() => { if (box.contains(document.activeElement)) followClock(); else if (showsNow()) renderPlaylists(); }, 60000);
}
onAwake(() => { if (showsNow() && !box.contains(document.activeElement)) renderPlaylists(); else followClock(); });
