// The Monitors screen: where the monitors are and what each one shows.
import { hzRange, sameEverywhere, totalArea } from './logic.js';
import { $, $$, actions, call, chip, dialog, emptyHtml, entry, esc, icon, monitorName, primary, redraw, run, segHtml, spanned, store, t, titleOf, toast, tx, ui, wallpaperOptions } from './page.js';
import { apply } from './library.js';
import { openPlaylist, reason } from './playlists.js';
import { saveGeneral } from './prefs.js';
import { backAttr, thumbHtml } from './preview.js';

const MODES = ['each', 'same', 'span'];
let picked = null;            // index of the monitor chosen in the picture
const box = $('#tab-monitors');
const plan = i => ui.state.page.monitors[i].plan;

/** `each`, `same` or `span`. "Same on all" is only true while it is. */
function mode() {
  if (spanned()) return 'span';
  return store.get('nouwall.monMode') === 'same' && sameEverywhere(ui.state) ? 'same' : 'each';
}

export function renderMonitors() {
  const ms = ui.state.monitors, now = mode(), held = document.activeElement && document.activeElement.closest('.mon-box');
  if (!ms.length) { box.innerHTML = emptyHtml('monitor', '', t('mon.none')); return; }
  const all = totalArea(ms);
  const seg = ms.length > 1 ? segHtml('data-a="monMode"', t('mon.mode'), MODES.map(k => [k, t('mon.mode.' + k)]), now) : '';
  redraw(box, `<div class="stack"><div class="panel"><div class="panel-h wrap"><div class="ico">${icon('monitor')}</div><div class="t"><h2>${tx('mon.layout')}</h2><p>${tx(`mon.hint.${now}`, { size: `${all.width}×${all.height}` })}</p></div>${seg}</div><div class="layout-map" id="layoutMap"></div></div>
    <div class="mon-grid" id="monitors">${now === 'each' ? ms.map(card).join('') : allCard(now, all)}</div></div>`);
  drawMap(all, now);
  if (held) $(`.mon-box[data-v="${held.dataset.v}"]`, box)?.focus({ preventScroll: true });
}

/** The monitors to scale. */
function drawMap(all, now) {
  const map = $('#layoutMap'), W = map.clientWidth || 600, H = map.clientHeight || 220, pad = 24;
  const k = Math.min((W - pad * 2) / all.width, (H - pad * 2) / all.height);
  const ox = (W - all.width * k) / 2, oy = (H - all.height * k) / 2, px = (...v) => v.map(([name, n]) => `${name}:${n}px`).join(';');
  map.innerHTML = ui.state.monitors.map(m => {
    const e = entry(m.wallpaper), x = (m.x - all.x) * k, y = (m.y - all.y) * k, width = m.width * k - 4;
    const at = px(['left', ox + x + 2], ['top', oy + y + 2], ['width', width], ['height', m.height * k - 4]);
    const label = `${t('lib.monitorN', { n: m.index + 1 })}, ${m.width}×${m.height}, ${e ? titleOf(e) : t('mon.noWallpaper')}`;
    // One picture over all monitors: every box shows its part of it.
    const part = now === 'span' ? `<i class="mon-part" ${backAttr(e, px(['left', -x - 2], ['top', -y - 2], ['width', all.width * k], ['height', all.height * k]))}></i>` : '';
    const inner = `${part}<span class="num">${m.index + 1}</span><span class="cap">${width > 110 ? `${m.width}×${m.height}${now === 'each' && e ? ' · ' + esc(titleOf(e)) : ''}` : ''}</span>`;
    const attrs = `class="mon-box${now === 'each' && picked === m.index ? ' sel' : ''}" aria-label="${esc(label)}" ${now === 'span' ? `style="${at}"` : backAttr(e, at)}`;
    return now === 'each' ? `<button type="button" data-a="monPick" data-v="${m.index}" ${attrs}>${inner}</button>` : `<div role="img" ${attrs}>${inner}</div>`;
  }).join('');
}

const stateChip = m => (m.paused ? chip(t('pause.' + m.paused), 'pause', 'warn') : chip(t('mon.running'), 'play', 'ok'));
const spec = (name, value, cls = '') => `<div class="spec ${cls && 'wide'}"><div class="k">${tx(name)}</div><div class="v ${cls}" title="${esc(value)}">${esc(value)}</div></div>`;
const face = e => (e ? thumbHtml(e, false) : `<div class="thumb">${icon('monitor')}</div>`);
const planName = p => (p.mode === 'time' || p.mode === 'theme' ? t('pl.kind.' + p.mode) : t('mon.playlist', { n: p.items.length }));

function card(m) {
  const e = entry(m.wallpaper), p = plan(m.index), on = p.mode !== 'off', name = monitorName(m) + (m.primary ? ' · ' + t('mon.primary') : '');
  const list = on || p.items.length ? `<optgroup label="${tx('tab.playlists')}"><option value=":plan"${on ? ' selected' : ''}>${esc(planName(p))}</option></optgroup>` : '';
  return `<div class="panel mon-card${picked === m.index ? ' sel' : ''}" data-mon="${m.index}">
    <div class="mon-head"><div class="num">${m.index + 1}</div><div class="t"><h3>${esc(name)}</h3><span title="${esc(m.status || '')}">${esc(m.status || t('mon.noRenderer'))}</span></div>${stateChip(m)}</div>
    <div class="specs">${spec('mon.res', `${m.width}×${m.height}`)}${spec('mon.refresh', `${m.refresh_hz} Hz`)}${spec('mon.device', m.device || '-', 'mono')}</div>
    <div class="mon-wp">${face(e)}<div class="t"><b title="${esc(titleOf(e))}">${e ? esc(titleOf(e)) : `<span class="muted">${tx('mon.noWallpaper')}</span>`}</b>${on ? `<small class="muted">${esc(reason(m))}</small>` : ''}
      <div class="pick"><select data-assign="${m.index}" aria-label="${tx('mon.for', { monitor: name })}">${list}<optgroup label="${tx('tab.library')}">${wallpaperOptions(on ? '' : m.wallpaper, on || m.wallpaper ? '' : t('mon.pick'))}</optgroup></select>${on ? `<button type="button" class="btn icon" data-a="monPlan" data-v="${m.index}" aria-label="${tx('mon.editPlan')}" title="${tx('mon.editPlan')}">${icon('playlist')}</button>` : ''}</div></div></div>
  </div>`;
}
function allCard(now, all) {
  const ms = ui.state.monitors, first = primary() || ms[0], e = entry(first.wallpaper), waits = ms.find(m => m.paused);
  const main = `<div class="panel mon-card"><div class="mon-head"><div class="num">${icon('monitor')}</div><div class="t"><h3>${tx('lib.allMonitors')}</h3><span>${tx(`mon.how.${now}`)}</span></div>${ms.every(m => m.paused) ? stateChip(waits) : stateChip({})}</div>
    <div class="specs">${spec('mon.total', `${all.width}×${all.height}`)}${spec('mon.refresh', hzRange(ms))}</div>
    <div class="mon-wp">${face(e)}<div class="t"><b title="${esc(titleOf(e))}">${e ? esc(titleOf(e)) : tx('mon.noWallpaper')}</b><div class="pick"><select data-assign="all" aria-label="${tx('mon.forAll')}">${wallpaperOptions(first.wallpaper, first.wallpaper ? '' : t('mon.pick'))}</select></div></div></div></div>`;
  if (now !== 'span') return main;
  const tips = [t('mon.tip.wide', { n: (all.width / all.height).toFixed(1) }), t('mon.tip.gaps')];
  return main + `<div class="panel mon-card"><div class="mon-head"><div class="ico">${icon('info')}</div><div class="t"><h3>${tx('mon.tips')}</h3></div></div><ul class="reasons">${tips.map(x => `<li>${icon('check')}<span>${esc(x)}</span></li>`).join('')}</ul></div>`;
}

/** Every monitor shows the wallpaper of the primary one, and nothing changes it by itself. */
async function sameOnAll() {
  const first = primary() || ui.state.monitors[0], e = entry(first.wallpaper);
  if (!e) throw new Error(t('mon.needOne'));
  for (const m of ui.state.monitors) if (plan(m.index).mode !== 'off') await call('plan', { monitor: m.index, plan: { ...plan(m.index), mode: 'off' } });
  await call('apply', { id: e.id, monitor: 'all', force: true });
  store.set('nouwall.monMode', 'same');
  renderMonitors();
  toast(t('mon.sameNow', { title: titleOf(e) }));
}
async function changeMode(to) {
  if (to === mode()) return;
  // While one picture covers all monitors, each still has a wallpaper of its own to go back to.
  if (to === 'same' && (spanned() || !sameEverywhere(ui.state))) {
    const e = entry((primary() || ui.state.monitors[0]).wallpaper);
    if (!e) return toast(t('mon.needOne'), true);
    return dialog({ ic: 'monitor', title: t('mon.same.title'), lead: t('mon.same.text', { title: titleOf(e) }), ok: t('lib.apply'), async onOk() { if (spanned()) await saveGeneral({ span: false }); await sameOnAll(); } });
  }
  store.set('nouwall.monMode', to);
  if ((to === 'span') !== ui.state.config.general.span) await saveGeneral({ span: to === 'span' });
  renderMonitors();
}

Object.assign(actions, {
  monMode(b) { changeMode(b.dataset.v); },
  monPick(b) { picked = Number(b.dataset.v); b.focus(); renderMonitors(); $(`[data-mon="${picked}"]`, box).scrollIntoView({ block: 'nearest' }); },
  monPlan(b) { openPlaylist(Number(b.dataset.v)); },
});
box.addEventListener('change', ev => {
  const s = ev.target.closest('select[data-assign]');
  if (!s || !s.value) return;
  if (s.value !== ':plan') return apply(s.value, s.dataset.assign);
  const i = Number(s.dataset.assign), p = plan(i);
  run('plan', { monitor: i, plan: { ...p, mode: p.mode === 'off' ? 'interval' : p.mode } });
});
new ResizeObserver(() => { if (ui.state && ui.tab === 'monitors' && $('#layoutMap')) drawMap(totalArea(ui.state.monitors), mode()); }).observe(box);
