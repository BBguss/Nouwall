// The settings page: loads the screens, keeps them up to date and handles navigation.
import { resLabel } from './logic.js';
import { $, $$, actions, applyStrings, call, entry, esc, icon, on, run, store, t, titleOf, toast, ui, wallpaperOptions } from './page.js';
import { backAttr, refreshPreview, thumbHtml } from './preview.js';
import { renderLibrary } from './library.js';
import { renderMonitors } from './monitors.js';
import { renderPlaylists } from './playlists.js';
import { renderSettings, saveGeneral } from './prefs.js';

const TABS = ['library', 'playlists', 'monitors', 'hardware', 'settings', 'about'];

// ---------- hardware ----------
function renderHardware() {
  const hw = ui.state.hardware, tr = ui.state.tier, b = tr.budget, T = tr.tier.toUpperCase();
  $('#tierBig').textContent = T;
  $('#medal').style.setProperty('--deg', { low: '120deg', mid: '240deg', high: '360deg' }[tr.tier] || '120deg');
  $('#tierTitle').textContent = t(tr.overridden ? 'hw.forced' : 'hw.detected', { t: T });
  $('#tierSub').textContent = tr.overridden ? t('hw.autoWas', { t: tr.detected.toUpperCase() }) : t('hw.limitsUsed');
  $('#tierOverride').value = ui.state.config.general.tier_override || '';
  $('#tiles').innerHTML = [
    [t('hw.maxVideo'), resLabel(b.max_video_width, b.max_video_height), `${b.max_video_width}×${b.max_video_height} · ${b.max_video_fps} fps`],
    [t('hw.shader'), `${b.shader_fps} fps`, t('hw.fpsCap')],
    [t('hw.scale'), `${Math.round(b.render_scale * 100)}%`, t('hw.scaleSub')],
    [t('hw.cost'), `${b.max_shader_cost}/5`, t('hw.costSub')],
  ].map(([k, v, s]) => `<div class="tile"><div class="k">${esc(k)}</div><div class="v">${esc(v)}</div><div class="s">${esc(s)}</div></div>`).join('');
  $('#tierReasons').innerHTML = tr.reasons.map(r => `<li>${icon('check')}<span>${esc(r)}</span></li>`).join('') || `<li class="muted">${esc(t('hw.noReasons'))}</li>`;
  const kind = t('gpu.' + hw.gpu.kind);
  const pct = hw.battery_percent != null ? t('hw.batteryPct', { n: hw.battery_percent }) : '';
  const power = hw.power === 'battery' ? t('hw.battery', { p: hw.battery_percent != null ? ' ' + hw.battery_percent + '%' : '' })
    : hw.power === 'ac' ? t('hw.ac', { p: pct }) : t('hw.unknown');
  const kv = [
    [t('hw.gpu'), hw.gpu.name], [t('hw.kind'), `${kind} · VRAM ${hw.gpu.dedicated_vram_mb} MB`], [t('hw.cpu'), t('hw.threads', { n: hw.logical_cpus })],
    [t('hw.ram'), `${(hw.ram_mb / 1024).toFixed(1)} GB`], [t('hw.power'), power], [t('hw.windows'), t('hw.build', { n: hw.os_build })],
    [t('hw.monitors'), hw.monitors.map(m => `${m.width}×${m.height} @ ${m.refresh_hz} Hz`).join(', ')],
  ];
  $('#hwKv').innerHTML = kv.map(([k, v]) => `<div><dt>${esc(k)}</dt><dd>${esc(v)}</dd></div>`).join('');
  const names = { h264: 'H.264', hevc: 'HEVC', vp9: 'VP9', av1: 'AV1' };
  const sizes = [[1920, 1080], [2560, 1440], [3840, 2160], [7680, 4320]];
  $('#decode').innerHTML = Object.keys(names).map(c => {
    const d = hw.decode.find(x => x.codec === c);
    const cells = sizes.map(([w, h]) => {
      const ok = d && Math.max(d.max_width, d.max_height) >= w && Math.min(d.max_width, d.max_height) >= h;
      return `<td class="${ok ? 'yes' : 'no'}" title="${esc(t(ok ? 'hw.supported' : 'hw.unsupported'))}">${icon(ok ? 'check' : 'x')}</td>`;
    }).join('');
    return `<tr><td><b>${names[c]}</b><small>${esc(d ? t('hw.upTo', { w: d.max_width, h: d.max_height }) : t('hw.cpuDecode'))}</small></td>${cells}</tr>`;
  }).join('');
}

$('#tierOverride').addEventListener('change', async ev => { if (await saveGeneral({ tier_override: ev.target.value || null })) toast(t('toast.tier')); });

// ---------- about ----------
let toldVersion = store.get('nouwall.newer');
function renderAbout() {
  $('#ver').textContent = 'v' + ui.state.version;
  const l = ui.state.latest;
  $('#latest').hidden = !l;
  $('#latest').textContent = l ? t(l.newer ? 'about.newer' : 'about.latest', { v: l.version }) : '';
  $('#openRelease').hidden = !(l && l.newer);
  $('#paths').innerHTML = [['Library', ui.state.paths.library], ['Config', ui.state.paths.config], ['Log', ui.state.paths.log]]
    .map(([k, p]) => `<div class="path"><span class="k">${k}</span><code>${esc(p)}</code><button class="btn ghost sm icon" data-copy="${esc(p)}" title="${esc(t('about.copy'))}" aria-label="${esc(t('about.copyAria', { k }))}">${icon('copy')}</button></div>`).join('');
}
/** Say once that there is a newer version. */
function tellVersion() {
  const l = ui.state.latest;
  if (l && l.newer && toldVersion !== l.version) { toldVersion = l.version; store.set('nouwall.newer', l.version); toast(t('toast.newer', { v: l.version })); }
}
$('#paths').addEventListener('click', async ev => {
  const b = ev.target.closest('[data-copy]');
  if (!b) return;
  try { await navigator.clipboard.writeText(b.dataset.copy); toast(t('toast.copied')); } catch (_) { toast(t('toast.copyFail'), true); }
});

// ---------- render ----------
function setHeader() {
  $('#title').textContent = t('tab.' + ui.tab);
  $('#subtitle').textContent = t('sub.' + ui.tab);
}
const SCREENS = { library: renderLibrary, playlists: renderPlaylists, monitors: renderMonitors, hardware: renderHardware, settings: renderSettings, about: renderAbout };
function render() {
  if (!ui.state) return;
  if (ui.state.lang && ui.state.lang !== ui.lang) { ui.lang = ui.state.lang; applyStrings(); }
  nouwallTheme.set(ui.state.config.general.appearance);
  setHeader();
  const tier = ui.state.tier.tier.toUpperCase(), gpu = ui.state.hardware.gpu.name;
  $('#tierChip').innerHTML = `${icon('cpu')}Tier ${tier}`;
  $('#pauseBtn').innerHTML = `${icon(ui.state.paused ? 'play' : 'pause')}<span>${esc(t(ui.state.paused ? 'resume' : 'pause'))}</span>`;
  $('#navFoot').innerHTML = `<div class="gpu" title="${esc(gpu)}">${esc(gpu)}</div>
    <div class="sub"><span>${esc(t('mon.count', { n: ui.state.monitors.length }))}</span><span class="chip accent" style="height:20px">${tier}</span></div>
    ${ui.state.attached ? '' : `<div class="sub" style="color:var(--warn)">${esc(t('mon.notAttached'))}</div>`}`;
  // Only the open screen is drawn; the others are when they are opened.
  if (SCREENS[ui.tab]) SCREENS[ui.tab]();
  showProblems(); tellVersion();
}

let shownProblems = [];
/** Say each problem once, and again only after it went away and came back. */
function showProblems() {
  const now = ui.state.problems || [];
  now.filter(p => !shownProblems.includes(p)).forEach(p => toast(p, true, 12000));
  shownProblems = now;
}

async function refresh() { ui.state = await call('state'); render(); }
on('state', s => { ui.state = s; render(); });

// ---------- navigation ----------
function showTab(tab) {
  ui.tab = tab;
  $$('.nav-btn').forEach(b => b.setAttribute('aria-current', String(b.dataset.tab === tab)));
  $$('.content > section').forEach(s => { s.hidden = s.id !== 'tab-' + tab; });
  $('#content').scrollTop = 0;
  store.set('nouwall.tab', tab);
  setHeader(); render();
  // Only the preview on the Library screen moves; it stops on every other one.
  refreshPreview();
  // Renderer status changes without a state event (loading -> playing); fetch a fresh copy.
  if (tab === 'monitors' && ui.state) refresh().catch(() => {});
}
Object.assign(actions, {
  tab(b) { showTab(b.dataset.tab); },
  pause() { run('pause', { paused: !ui.state.paused }); },
  async rescan() { if (await run('rescan')) toast(t('toast.rescan')); },
  openLibrary() { run('open_library'); },
  openLog() { run('open_log'); },
  openRepo() { run('open_url', { url: 'https://github.com/BBguss/Nouwall' }); },
  openRelease() { run('open_url', { url: ui.state.latest.url }); },
  quit() { run('quit'); },
});
document.addEventListener('click', ev => {
  const b = ev.target.closest('[data-a]');
  if (b && ui.state && actions[b.dataset.a]) actions[b.dataset.a](b, ev);
});

// The title bar is not part of the page.
nouwallTheme.onChange(light => call('look', { light }).catch(() => {}));
ui.selected = store.get('nouwall.sel');
applyStrings();
{ const tab = store.get('nouwall.tab'); showTab(TABS.includes(tab) ? tab : 'library'); }
refresh().catch(err => toast(err.message, true));
