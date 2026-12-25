// The settings page: loads the screens, keeps them up to date and handles navigation.
import { $, $$, actions, applyStrings, busy, call, entry, esc, icon, on, onFree, run, store, t, toast, ui } from './page.js';
import { gate, replaced } from './logic.js';
import { look } from './pace.js';
import { forgetThumb, refreshPreview } from './preview.js';
import { renderLibrary, select } from './library.js';
import { renderHardware } from './hardware.js';
import { renderMonitors } from './monitors.js';
import { renderPlaylists } from './playlists.js';
import { openSettings, renderSettings } from './prefs.js';
import { forgetEdits } from './tune.js';

const TABS = ['library', 'playlists', 'monitors', 'hardware', 'settings', 'about'];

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

/** Use a new state of the app. */
function take(s) {
  // Later changes of the window come as events; a state may have waited for a while.
  if (!ui.state && s.page.window) look(s.page.window);
  // What was kept for a wallpaper must not reach a new one that got its id.
  if (ui.state) for (const id of replaced(ui.state.library, s.library)) { forgetThumb(id); forgetEdits(id); }
  ui.state = s;
  if (s.open) goTo(s.open); else render();
}
const states = gate(() => !!ui.state && busy(), take, () => refresh().catch(() => {}));
async function refresh() { states.offer(await call('state')); }
on('state', states.offer);
on('window', look);
on('open', place => { if (ui.state) goTo(place); });
onFree(states.check);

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
/** Where `nouwallctl settings` was told to go. */
function goTo({ screen, wallpaper }) {
  showTab(screen);
  if (entry(wallpaper)) select(wallpaper);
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
  toRules() { openSettings('rules'); showTab('settings'); },
  toGeneral() { openSettings('general'); showTab('settings'); },
  openWallpaper(b) { showTab('library'); select(b.dataset.v); },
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
