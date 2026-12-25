// The Performance tab: what the engine measures about itself, once a second and
// only while somebody can look at the tab.
import { CODECS, chartScale, kindOf, linePath, measured } from './logic.js';
import { $, actions, busy, call, chip, entry, esc, icon, kindName, monitorName, redraw, screens, spanned, t, titleOf, tx, ui, warnLine } from './page.js';
import { awake, onAwake } from './pace.js';

const SECONDS = 60;
let host = null, timer = 0;
let last = null;              // the reading before, to compare with
let wallpapers = [];          // what the engine says about each of them
let chosen = 0;               // monitor in the chart
const history = new Map();    // points of the last minute, by monitor
let hover = null;             // seconds ago the pointer or the arrow keys are at

const visible = () => host && host.isConnected && ui.tab === 'hardware' && awake();
export function renderPerformance(el) {
  if (host !== el) {
    host = el;
    el.innerHTML = '<div class="stack"><div class="panel" id="perfNow"></div><div class="two"><div class="panel"><div id="perfHead"></div><div id="perfChart"></div></div><div class="panel" id="perfWhy"></div></div></div>';
  }
  draw();
  if (!timer) tick();
}
/** Forgets everything; the next visit starts with a new minute. */
export function stopPerformance() {
  clearTimeout(timer);
  timer = 0; host = null; last = null; history.clear();
}
async function tick() {
  if (!visible()) { clearTimeout(timer); timer = 0; last = null; return; }
  timer = setTimeout(tick, 1000);
  const reading = await call('performance').catch(() => null);
  if (!reading || !visible()) return;
  const now = { at: performance.now(), ...reading.stats };
  const step = last && measured(last, now);
  wallpapers = reading.wallpapers;
  last = now;
  for (const m of screens()) {
    const list = history.get(m.index) || [];
    // The first reading after a break leaves a gap in the line.
    if (step || list.length) list.push({ at: now.at, ...(step?.[m.index] || { ms: null, fps: 0, late: 0, frames: 0 }) });
    history.set(m.index, list.filter(p => now.at - p.at <= SECONDS * 1000 + 500));
  }
  if (!busy()) draw();
}
onAwake(() => { if (visible() && !timer) tick(); });

const num = (n, digits = 1) => n.toLocaleString(ui.lang, { minimumFractionDigits: digits, maximumFractionDigits: digits });
const mb = bytes => `${num(bytes / 1048576, 0)} MB`;
const frames = i => last && last.frames.find(f => f.monitor === i);
const about = i => wallpapers.find(w => w.monitor === i);
function kindText(m, e) {
  const { decoder } = about(m.index) || {};
  return decoder ? `${kindName(kindOf(e))}, ${t(decoder.hardware ? 'perf.onGpu' : 'perf.onCpu', { codec: CODECS[decoder.codec] })}` : kindName(kindOf(e));
}
const why = m => (m.paused === 'app' && m.showing && m.showing.paused_by ? t('perf.byApp', { program: m.showing.paused_by }) : t('pause.' + m.paused));

const drawn = new WeakMap();
/** Much of it stays the same from one second to the next. */
function put(el, html) {
  if (drawn.get(el) === html) return;
  drawn.set(el, html);
  redraw(el, html);
}
function draw() {
  if (chosen >= screens().length) chosen = 0;
  put($('#perfNow', host), nowHtml());
  put($('#perfWhy', host), whyHtml());
  drawChart();
}
function row(m) {
  const e = entry(m.wallpaper), f = frames(m.index), late = (history.get(m.index) || []).reduce((n, p) => n + p.late, 0), dash = '<span class="muted">-</span>';
  const moves = f && f.target_fps > 0;
  const cells = m.paused || !f ? [dash, dash, dash] : moves ? [`${num(f.fps)} <small>${tx('perf.of', { n: num(f.target_fps, 0) })}</small>`, `${num(f.average_ms)} ms`, `${num(f.work_ms)} ms`] : [tx('perf.still'), dash, dash];
  return `<tr data-row class="${m.index === chosen ? 'sel' : ''}" data-a="perfRow" data-v="${m.index}"><td>${spanned() ? tx('perf.all') : m.index + 1}</td><td><button type="button" class="rowbtn" data-a="perfRow" data-v="${m.index}" aria-pressed="${m.index === chosen}" title="${tx('perf.show')}">${e ? esc(titleOf(e)) : tx('mon.noWallpaper')}</button><small>${e ? esc(kindText(m, e)) : ''}</small></td>
    <td>${m.paused ? chip(t('pause.' + m.paused), 'pause', 'warn') : e ? chip(t('mon.running'), 'play', 'ok') : dash}</td>${cells.map(c => `<td>${c}</td>`).join('')}<td>${f && f.width ? `${f.width}×${f.height}` : dash}</td><td>${f && moves ? num(late, 0) : dash}</td></tr>`;
}
function nowHtml() {
  const web = screens().some(m => entry(m.wallpaper)?.kind === 'web');
  const sum = !last ? t('perf.wait') : t('perf.total', { cpu: num(last.cpu_percent), memory: mb(last.private_bytes), video: mb(last.video_memory) });
  const th = ['mon', 'wallpaper', 'state', 'fps', 'time', 'work', 'size', 'late'].map(k => `<th scope="col"${k === 'work' || k === 'late' ? ` title="${tx(`perf.col.${k}.hint`)}"` : ''}>${tx('perf.col.' + k)}</th>`).join('');
  return `<div class="panel-h"><div class="ico">${icon('activity')}</div><div class="t"><h2>${tx('perf.now')}</h2><p>${esc(sum)}</p></div></div>
    <div class="tbl-wrap" data-keep-scroll><table class="matrix perf"><thead><tr>${th}</tr></thead><tbody>${screens().map(row).join('')}</tbody></table></div>${web ? `<p class="hint">${tx('perf.web')}</p>` : ''}`;
}

// ---------- why it is paused or slow ----------
function whyHtml() {
  const out = [], ms = screens(), names = list => list.map(monitorName).join(', ');
  const button = (a, text, v = '') => `<button type="button" class="btn sm" data-a="${a}" data-v="${esc(v)}">${esc(text)}</button>`;
  if (ui.state.paused) out.push(warnLine('warn', t('perf.allPaused'), t('perf.allPaused.text'), button('pause', t('resume'))));
  else {
    const reasons = new Map();
    for (const m of ms) if (m.paused) reasons.set(why(m), [...(reasons.get(why(m)) || []), m]);
    for (const [text, list] of reasons) out.push(warnLine('warn', t('perf.paused', { monitors: names(list) }), text, ['fullscreen', 'maximized', 'battery', 'app'].includes(list[0].paused) ? button('toRules', t('perf.rules')) : ''));
  }
  for (const m of ms) {
    const e = entry(m.wallpaper), f = frames(m.index), points = history.get(m.index) || [];
    if (!e || m.paused || !f || !f.target_fps) continue;
    const late = points.reduce((n, p) => n + p.late, 0), all = points.reduce((n, p) => n + p.frames, 0), limit = 1000 / f.target_fps;
    if (all > 60 && late / all >= 0.05) {
      const heavy = f.work_ms > limit * 0.8 ? t('perf.slow.work', { ms: num(f.work_ms), limit: num(limit), fps: num(f.target_fps, 0) }) : t('perf.slow.late', { late: num(late, 0), all: num(all, 0) });
      const known = e.warnings.find(w => w.severity !== 'info');
      out.push(warnLine('critical', t('perf.slow', { monitor: monitorName(m) }), known ? `${heavy} ${known.message}` : heavy, button('openWallpaper', t('perf.open'), e.id)));
    }
    if ((about(m.index) || {}).lowered) out.push(warnLine('info', t('perf.lowered', { monitor: monitorName(m) }), t('perf.lowered.text', { size: `${f.width}×${f.height}`, fps: num(f.target_fps, 0) })));
  }
  for (const p of ui.state.problems || []) out.push(warnLine('critical', t('perf.problem'), p));
  if (!out.length) out.push(warnLine('ok', t('perf.fine'), t(ui.state.config.general.auto_downgrade ? 'perf.fine.auto' : 'perf.fine.manual')));
  return `<div class="panel-h"><div class="ico">${icon('info')}</div><h2>${tx('perf.why')}</h2></div><div class="stack tight">${out.join('')}</div>`;
}

// ---------- the chart ----------
function drawChart() {
  const m = screens()[chosen], el = $('#perfChart', host);
  if (!m) return put(el, '');
  const e = entry(m.wallpaper), f = frames(chosen), all = history.get(chosen) || [], points = all.filter(p => p.ms !== null);
  put($('#perfHead', host), `<div class="panel-h"><div class="ico">${icon('clock')}</div><div class="t"><h2>${tx('perf.chart', { monitor: monitorName(m) })}</h2><p>${e ? esc(titleOf(e)) + ', ' : ''}${tx('perf.minute')}</p></div></div>`);
  const none = m.paused ? ['pause', `${why(m)}. ${t('perf.none.paused')}`] : !e ? ['monitor', t('mon.noWallpaper')] : e.kind === 'web' ? ['globe', t('perf.none.web')] : f && !f.target_fps && !points.length ? ['image', t('perf.none.still')] : points.length < 2 ? ['clock', t('perf.wait')] : null;
  if (none) return put(el, `<div class="empty">${icon(none[0])}<div>${esc(none[1])}</div></div>`);
  let c = $('.chart', el);
  if (!c) { el.innerHTML = '<div class="chart" tabindex="0" role="img"><svg aria-hidden="true"></svg><div class="tip" hidden></div></div>'; c = $('.chart', el); drawn.delete(el); listen(c); }
  const W = c.clientWidth || 400, H = 178, L = 52, R = 6, B = 22, T = 8, end = (last || points[points.length - 1]).at;
  const { max, lines, limit } = chartScale(points.map(p => p.ms), f && f.target_fps);
  const X = ago => L + (W - L - R) * (1 - ago / SECONDS), Y = ms => T + (H - T - B) * (1 - ms / max);
  const ago = p => (end - p.at) / 1000, mean = points.reduce((n, p) => n + p.ms, 0) / points.length;
  c.setAttribute('aria-label', t('perf.chart.label', { ms: num(mean) }));
  const label = (x, anchor, text) => `<text x="${x}" y="${H - 4}" text-anchor="${anchor}">${esc(text)}</text>`;
  let svg = lines.map(ms => `<line class="${ms ? 'grid' : 'base'}" x1="${L}" x2="${W - R}" y1="${Y(ms)}" y2="${Y(ms)}"/><text x="0" y="${Y(ms) + 4}">${num(ms, ms ? 1 : 0)} ms</text>`).join('');
  if (limit) svg += `<text x="${W - R}" y="${Y(limit) - 6}" text-anchor="end">${tx('perf.limit', { fps: num(f.target_fps, 0) })}</text>`;
  svg += label(L, 'start', t('perf.ago', { n: SECONDS })) + label(X(SECONDS / 2), 'middle', t('perf.ago', { n: SECONDS / 2 })) + label(W - R, 'end', t('perf.latest'));
  svg += `<path class="line" d="${linePath(all.map(p => (p.ms === null ? null : [X(ago(p)), Y(p.ms)])))}"/>`;
  const at = hover === null ? null : points.reduce((a, b) => (Math.abs(ago(b) - hover) < Math.abs(ago(a) - hover) ? b : a)), tip = $('.tip', c);
  if (at) {
    const x = X(ago(at));
    svg += `<line class="cross" x1="${x}" x2="${x}" y1="${T}" y2="${H - B}"/><circle class="dot" r="4.5" cx="${x}" cy="${Y(at.ms)}"/>`;
    tip.innerHTML = `<b>${num(at.ms)} ms</b><span>${num(at.fps)} fps · ${tx('perf.lateN', { n: at.late })}</span><span>${ago(at) < 0.5 ? tx('perf.latest') : tx('perf.ago', { n: Math.round(ago(at)) })}</span>`;
  }
  tip.hidden = !at;
  $('svg', c).setAttribute('viewBox', `0 0 ${W} ${H}`);
  $('svg', c).innerHTML = svg;
  if (at) tip.style.left = `${X(ago(at)) > W / 2 ? X(ago(at)) - tip.offsetWidth - 10 : X(ago(at)) + 10}px`;
  c.dataset.left = L; c.dataset.width = W - L - R;
}
function listen(c) {
  const show = s => { hover = s; drawChart(); };
  c.onpointermove = ev => show(SECONDS * (1 - (ev.clientX - c.getBoundingClientRect().left - c.dataset.left) / c.dataset.width));
  c.onpointerleave = c.onblur = () => show(null);
  c.onfocus = () => show(0);
  c.onkeydown = ev => {
    const step = { ArrowLeft: 1, ArrowRight: -1, PageUp: 10, PageDown: -10 }[ev.key];
    if (!step) return;
    ev.preventDefault();
    show(Math.min(SECONDS, Math.max(0, Math.round(hover || 0) + step)));
  };
}

Object.assign(actions, {
  perfRow(b, ev) { ev.stopPropagation(); chosen = Number(b.dataset.v); hover = null; draw(); $(`.rowbtn[data-v="${chosen}"]`, host).focus(); },
});
