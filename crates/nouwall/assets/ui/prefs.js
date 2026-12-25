// The Settings screen: a tab for the general settings, one for power and app rules.
import { hotkeyOf, hotkeyText, moveItem, programName, ruleActive } from './logic.js';
import { $, actions, call, chip, dialog, emptyHtml, entry, icon, on, openMenu, redraw, run, segHtml, setRangeFill, settingRow, store, switchHtml, t, titleOf, toast, tx, ui, wallpaperOptions, esc } from './page.js';

let tab = store.get('nouwall.setTab') === 'rules' ? 'rules' : 'general';
const FPS = [15, 24, 30, 60, 120, 144];
const box = $('#tab-settings');

/** The next time the screen is drawn it shows the app rules. */
export function openSettings(name) { tab = name; }

export function renderSettings() {
  redraw(box, segHtml('data-a="setTab"', t('set.tabs'), [['general', t('set.general')], ['rules', t('set.rules')]], tab, 'page-seg') + (tab === 'rules' ? rulesTab() : generalTab()));
  const volume = $('[data-set="volume"]', box);
  if (volume) setRangeFill(volume);
}

const panel = (ic, title, text, body, extra = '') => `<div class="panel"><div class="panel-h"><div class="ico">${icon(ic)}</div><div class="t"><h2>${esc(title)}</h2>${text ? `<p>${esc(text)}</p>` : ''}</div>${extra}</div>${body}</div>`;
const row = (key, label) => settingRow(t('set.' + label), t(`set.${label}.sub`), switchHtml(`data-set="${key}"`, t('set.' + label), value(key)));
const value = key => (key === 'autostart' ? ui.state.autostart : ui.state.config.general[key]);

// ---------- general ----------
function generalTab() {
  const g = ui.state.config.general, volume = Math.round(g.volume * 100);
  // Show the rate that is really used; rates above the tier's limit cannot be chosen.
  const limit = ui.state.tier.budget.shader_fps, used = Math.max(FPS[0], ...FPS.filter(r => r <= Math.min(g.fps_cap, limit)));
  const over = FPS.some(r => r > limit);
  return `<div class="settings-grid"><div class="stack">
    ${panel('volume', t('set.audio'), t('set.audio.sub'), `<div class="rows">${row('mute', 'mute')}<div class="srow"><div class="t"><b>${tx('set.volume')}</b><span id="volLabel">${volume}%</span></div><div class="ctrl"><input type="range" min="0" max="1" step="0.05" value="${g.volume}" data-set="volume" aria-label="${tx('set.volume')}"></div></div>${row('sound_reaction', 'sound')}</div>`)}
    ${hotkeysPanel()}
    ${panel('sparkles', t('set.fps'), over ? t('set.fps.limit', { tier: ui.state.tier.tier.toUpperCase(), n: limit }) : t('set.fps.sub'), segHtml('data-a="setFps"', t('set.fps'), FPS.map(r => [r, String(r), r > limit && r !== FPS[0]]), used, 'full'))}
  </div><div class="stack">
    ${panel('sun', t('set.appearance'), t('set.appearance.sub'), segHtml('data-a="setLook"', t('set.appearance'), ['dark', 'light', 'auto'].map(k => [k, t('look.' + k)]), g.appearance, 'full'))}
    ${panel('globe', t('set.language'), t('set.language.sub'), segHtml('data-a="setLang"', t('set.language'), [['auto', t('set.language.auto')], ['en', 'English'], ['id', 'Bahasa Indonesia']], g.language || 'auto', 'full lang-seg'))}
    ${panel('cog', t('set.behaviour'), '', `<div class="rows">${row('autostart', 'autostart')}${row('crossfade', 'crossfade')}${row('suppress_warnings', 'suppress')}${row('check_updates', 'updates')}</div>`)}
    ${panel('image', t('set.still'), t('set.still.sub'), `<div class="rows">${row('still_on_quit', 'stillQuit')}${settingRow(t('set.stillNow'), t('set.stillNow.sub'), `${ui.state.still ? `<button type="button" class="btn ghost sm" data-a="still" data-v="still_restore">${tx('set.stillBack')}</button>` : ''}<button type="button" class="btn sm" data-a="still" data-v="still_save">${tx('set.stillUse')}</button>`)}</div>`)}
  </div></div>`;
}

// ---------- hotkeys ----------
const KEYS = ['next', 'previous', 'pause'];
let recording = null;         // the action whose new keys are being pressed
let refused = '';
function hotkeysPanel() {
  const h = ui.state.config.hotkeys, problems = ui.state.page.hotkey_problems;
  const line = k => {
    const problem = h.enabled && problems.find(p => p.action === k), rec = recording === k;
    return `<div class="srow"><div class="t"><b>${tx('key.' + k)}</b>${rec ? `<span role="status">${esc(refused || t('key.how'))}</span>` : problem ? `<span class="bad">${esc(problem.message)}</span>` : ''}</div><div class="ctrl"><button type="button" class="btn sm key${rec ? ' rec' : ''}" data-a="key" data-v="${k}" title="${tx('key.hint')}" aria-label="${tx('key.set', { action: t('key.' + k), keys: hotkeyText(h[k]) || t('key.none') })}"${h.enabled ? '' : ' disabled'}>${rec ? tx('key.press') : esc(hotkeyText(h[k]) || t('key.none'))}</button></div></div>`;
  };
  return panel('keyboard', t('set.hotkeys'), t('set.hotkeys.sub'), `<div class="rows${h.enabled ? '' : ' off'}">${KEYS.map(line).join('')}</div>`, switchHtml('data-hotkeys', t('set.hotkeys'), h.enabled));
}
function saveHotkeys(patch) {
  Object.assign(ui.state.config.hotkeys, patch);
  return run('hotkeys', { hotkeys: ui.state.config.hotkeys });
}
function stopRecording(patch) {
  const k = recording;
  recording = null; refused = '';
  if (patch) saveHotkeys(patch);
  renderSettings();
  $(`[data-a="key"][data-v="${k}"]`, box)?.focus();
}
box.addEventListener('keydown', ev => {
  if (!recording || !ev.target.closest('.key') || ev.key === 'Tab') return;
  ev.preventDefault(); ev.stopPropagation();
  if (ev.key === 'Escape') return stopRecording();
  const plain = !ev.ctrlKey && !ev.altKey && !ev.metaKey && !ev.shiftKey;
  if (plain && (ev.key === 'Backspace' || ev.key === 'Delete')) return stopRecording({ [recording]: '' });
  const { keys, why } = hotkeyOf(ev), h = ui.state.config.hotkeys;
  if (!keys && !why) return;  // only Ctrl, Alt, Shift or Win so far
  const twin = keys && KEYS.find(k => k !== recording && hotkeyText(h[k]) === hotkeyText(keys));
  if (keys && !twin) return stopRecording({ [recording]: keys });
  refused = twin ? t('key.taken', { keys: hotkeyText(keys), action: t('key.' + twin) }) : t('key.bad.' + why);
  renderSettings();
});
box.addEventListener('focusout', ev => {
  // Drawing the screen again also takes the focus away for a moment.
  if (recording && ev.target.closest('.key')) setTimeout(() => { if (recording && !(document.activeElement && document.activeElement.closest('.key.rec'))) { recording = null; refused = ''; renderSettings(); } }, 0);
});

// ---------- power and app rules ----------
const rules = () => ui.state.config.app_rule || [];
const WHEN = ['running', 'focused'], ACTIONS = ['pause', 'mute', 'switch'];
const options = (list, current) => list.map(([v, text]) => `<option value="${esc(v)}"${String(v) === String(current) ? ' selected' : ''}>${esc(text)}</option>`).join('');
const whenOptions = v => options(WHEN.map(k => [k, t('rule.when.' + k)]), v);
const actionOptions = v => options(ACTIONS.map(k => [k, t('rule.do.' + k)]), v);
const whereOptions = v => options([['all', t('rule.everywhere')], ...ui.state.monitors.map(m => [m.index, t('lib.monitorN', { n: m.index + 1 })])], v);

function ruleHtml(r, n) {
  const name = r.program || t('rule.noProgram'), field = (key, label, html) => `<select data-rule="${key}" data-n="${n}" aria-label="${esc(label + ', ' + name)}">${html}</select>`;
  return `<div class="rule${r.enabled ? '' : ' is-off'}"><div class="r1"><div class="ico">${icon('app')}</div><div class="t"><b title="${esc(name)}">${esc(name)}</b></div>
      ${ruleActive(r, rules(), ui.state.monitors) ? chip(t('rule.active'), 'play', 'ok') : ''}${switchHtml(`data-rule="enabled" data-n="${n}"`, t('rule.on', { program: name }), r.enabled)}
      <button type="button" class="btn ghost sm icon" data-a="ruleMenu" data-n="${n}" aria-haspopup="menu" aria-label="${tx('rule.more', { program: name })}" title="${tx('lib.more')}">${icon('more', 'dots')}</button></div>
    <div class="r2">${field('when', t('rule.when'), whenOptions(r.when))}${field('action', t('rule.do'), actionOptions(r.action))}${r.action === 'switch' ? field('wallpaper', t('rule.show'), wallpaperOptions(r.wallpaper, t('mon.pick'))) : ''}${ui.state.monitors.length > 1 || r.monitor !== 'all' ? field('monitor', t('rule.where'), whereOptions(r.monitor)) : ''}</div></div>`;
}
function rulesTab() {
  const list = rules(), g = ui.state.config.general;
  const body = list.length ? list.map(ruleHtml).join('') + `<p class="hint">${tx('rule.order')}</p>` : emptyHtml('app', '', t('rule.none'));
  return `<div class="settings-grid"><div class="stack">${panel('app', t('rule.title'), t('rule.title.sub'), body, `<button type="button" class="btn sm" data-a="ruleAdd">${icon('plus')}${tx('rule.add')}</button>`)}</div>
    <div class="stack">${panel('zap', t('set.power'), t('set.power.sub'), `<div class="rows">${row('pause_on_fullscreen', 'fullscreen')}${g.pause_on_fullscreen && (ui.state.monitors.length > 1 || g.pause_others) ? row('pause_others', 'others') : ''}${row('pause_on_maximized', 'maximized')}${row('pause_on_battery', 'battery')}${row('battery_saver', 'saver')}${row('auto_downgrade', 'downgrade')}</div>`)}</div></div>`;
}

// ---------- saving ----------
/** Settings are used at once. The state is changed first, so that two quick
 *  changes do not undo each other. */
export async function saveGeneral(patch) {
  const g = ui.state.config.general;
  Object.assign(g, patch);
  if ('autostart' in patch) ui.state.autostart = patch.autostart;
  return run('settings', { general: { ...g, autostart: ui.state.autostart } });
}
async function saveRules(list, done) {
  ui.state.config.app_rule = list;
  const ok = await run('app_rules', { rules: list }, done);
  renderSettings();
  return ok;
}
const changeRule = (n, patch) => saveRules(rules().map((r, i) => (i === n ? { ...r, ...patch } : r)));

async function addRule() {
  const open = await call('programs').catch(() => []), used = new Set(rules().map(r => programName(r.program)));
  const names = open.filter(p => !used.has(p));
  dialog({
    ic: 'app', title: t('rule.addTitle'), ok: t('rule.add'),
    body: `<div class="field"><label for="rApp">${tx('rule.program')}</label><input id="rApp" list="rApps" spellcheck="false" autocomplete="off" placeholder="game.exe" aria-describedby="rAppHint"><datalist id="rApps">${names.map(n => `<option value="${esc(n)}"></option>`).join('')}</datalist><p class="hint" id="rAppHint">${tx('rule.program.hint')}</p></div>
      <div class="field"><label for="rWhen">${tx('rule.when')}</label><select id="rWhen">${whenOptions('running')}</select></div>
      <div class="field"><label for="rDo">${tx('rule.do')}</label><select id="rDo">${actionOptions('pause')}</select></div>
      <div class="field" id="rShowField" hidden><label for="rShow">${tx('rule.show')}</label><select id="rShow">${wallpaperOptions('', t('mon.pick'))}</select></div>`,
    setup(d) { $('#rDo', d).onchange = ev => { $('#rShowField', d).hidden = ev.target.value !== 'switch'; }; },
    async onOk(d) {
      const program = programName($('#rApp', d).value), action = $('#rDo', d).value, wallpaper = $('#rShow', d).value;
      if (!program) throw new Error(t('rule.needProgram'));
      if (action === 'switch' && !wallpaper) throw new Error(t('rule.needWallpaper'));
      const rule = { enabled: true, program, action, when: $('#rWhen', d).value, monitor: 'all', ...(action === 'switch' ? { wallpaper } : {}) };
      await call('app_rules', { rules: [...rules(), rule] });
      toast(t('rule.added', { program }));
    },
  });
}

Object.assign(actions, {
  setTab(b) { tab = b.dataset.v; store.set('nouwall.setTab', tab); renderSettings(); },
  setFps(b) { saveGeneral({ fps_cap: Number(b.dataset.v) }); },
  setLang(b) { saveGeneral({ language: b.dataset.v }); },
  setLook(b) { saveGeneral({ appearance: b.dataset.v }); nouwallTheme.set(b.dataset.v); renderSettings(); },
  key(b) { recording = recording === b.dataset.v ? null : b.dataset.v; refused = ''; renderSettings(); $(`[data-a="key"][data-v="${b.dataset.v}"]`, box).focus(); },
  still(b) { run(b.dataset.v, {}, t(b.dataset.v === 'still_save' ? 'set.stillSaved' : 'set.stillRestored')); },
  ruleAdd: addRule,
  ruleMenu(b) {
    const n = Number(b.dataset.n), list = rules(), name = list[n].program;
    openMenu(b, [
      n > 0 && ['up', t('rule.up'), () => saveRules(moveItem(list, n, n - 1))],
      n < list.length - 1 && ['chevron', t('rule.down'), () => saveRules(moveItem(list, n, n + 1))],
      list.length > 1 && null,
      ['trash', t('rule.remove'), () => saveRules(list.filter((_, i) => i !== n), t('rule.removed', { program: name })), { danger: true }],
    ].filter(x => x !== false), t('rule.more', { program: name }));
  },
});

box.addEventListener('change', ev => {
  const el = ev.target, { set, rule, n } = el.dataset;
  if ('hotkeys' in el.dataset) return saveHotkeys({ enabled: el.checked });
  if (set) return saveGeneral({ [set]: el.type === 'checkbox' ? el.checked : Number(el.value) });
  if (!rule) return;
  const k = Number(n), r = rules()[k];
  if (rule === 'enabled') changeRule(k, { enabled: el.checked });
  else if (rule === 'monitor') { const { device, ...rest } = r; saveRules(rules().map((x, i) => (i === k ? { ...rest, monitor: el.value === 'all' ? 'all' : Number(el.value) } : x))); }
  else if (rule === 'wallpaper') { if (el.value) changeRule(k, { wallpaper: el.value }); }
  // A rule that shows another wallpaper needs one; the first in the list is a start.
  else changeRule(k, { [rule]: el.value, ...(el.value === 'switch' && !entry(r.wallpaper) && ui.state.library[0] ? { wallpaper: ui.state.library[0].id } : {}) });
});
box.addEventListener('input', ev => {
  if (ev.target.dataset.set !== 'volume') return;
  $('#volLabel').textContent = Math.round(ev.target.value * 100) + '%';
  setRangeFill(ev.target);
});
