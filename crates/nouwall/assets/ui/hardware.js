// The Hardware screen: a tab for what this device can do, one for how wallpapers run.
import { resLabel } from './logic.js';
import { $, actions, esc, icon, redraw, segHtml, store, t, toast, tx, ui } from './page.js';
import { renderPerformance, stopPerformance } from './performance.js';
import { saveGeneral } from './prefs.js';

let tab = store.get('nouwall.hwTab') === 'perf' ? 'perf' : 'device';
const box = $('#tab-hardware');
const CODECS = { h264: 'H.264', hevc: 'HEVC', vp9: 'VP9', av1: 'AV1' };
const SIZES = [['1080p', 1920, 1080], ['1440p', 2560, 1440], ['4K', 3840, 2160], ['8K', 7680, 4320]];

export function renderHardware() {
  const seg = segHtml('data-a="hwTab"', t('hw.tabs'), [['device', t('hw.device')], ['perf', t('hw.performance')]], tab, 'page-seg');
  if (tab === 'perf') {
    // The measurements change every second; only the parts with numbers are drawn again.
    if (!$('#perf', box) || box.dataset.lang !== ui.lang) box.innerHTML = seg + '<div id="perf"></div>';
    box.dataset.lang = ui.lang;
    return renderPerformance($('#perf', box));
  }
  stopPerformance();
  redraw(box, seg + deviceHtml());
}

const head = (ic, title, text, extra = '') => `<div class="panel-h"><div class="ico">${icon(ic)}</div><div class="t"><h2>${esc(title)}</h2>${text ? `<p>${esc(text)}</p>` : ''}</div>${extra}</div>`;
const tile = (k, v, s) => `<div class="tile"><div class="k">${esc(k)}</div><div class="v">${esc(v)}</div><div class="s">${esc(s)}</div></div>`;

function deviceHtml() {
  const hw = ui.state.hardware, tr = ui.state.tier, b = tr.budget, T = tr.tier.toUpperCase(), set = ui.state.config.general.tier_override || '';
  const deg = { low: 120, mid: 240, high: 360 }[tr.tier] || 120;
  const battery = hw.battery_percent;
  const power = hw.power === 'battery' ? t('hw.battery', { p: battery != null ? ` ${battery}%` : '' })
    : hw.power === 'ac' ? t('hw.ac', { p: battery != null ? t('hw.batteryPct', { n: battery }) : '' }) : t('hw.unknown');
  const facts = [
    [t('hw.gpu'), hw.gpu.name], [t('hw.kind'), `${t('gpu.' + hw.gpu.kind)} · VRAM ${hw.gpu.dedicated_vram_mb} MB`], [t('hw.cpu'), t('hw.threads', { n: hw.logical_cpus })],
    [t('hw.ram'), `${(hw.ram_mb / 1024).toFixed(1)} GB`], [t('hw.power'), power], [t('hw.windows'), t('hw.build', { n: hw.os_build })],
    [t('hw.monitors'), hw.monitors.map(m => `${m.width}×${m.height} @ ${m.refresh_hz} Hz`).join(', ')],
  ];
  return `<div class="stack"><div class="panel"><div class="hw-hero">
      <div class="medal" style="--deg:${deg}deg"><b>${esc(T)}</b><span>tier</span></div>
      <div class="t"><div class="hw-title"><div><h2>${tx(tr.overridden ? 'hw.forced' : 'hw.detected', { t: T })}</h2><div class="muted">${tr.overridden ? tx('hw.autoWas', { t: tr.detected.toUpperCase() }) : tx('hw.limitsUsed')}</div></div>
          <select id="tierOverride" aria-label="${tx('hw.override')}">${[['', 'hw.auto'], ['low', 'hw.forceLow'], ['mid', 'hw.forceMid'], ['high', 'hw.forceHigh']].map(([v, k]) => `<option value="${v}"${v === set ? ' selected' : ''}>${tx(k)}</option>`).join('')}</select></div>
        <div class="tiles">${tile(t('hw.maxVideo'), resLabel(b.max_video_width, b.max_video_height), `${b.max_video_width}×${b.max_video_height} · ${b.max_video_fps} fps`)}${tile(t('hw.shader'), `${b.shader_fps} fps`, t('hw.fpsCap'))}${tile(t('hw.scale'), `${Math.round(b.render_scale * 100)}%`, t('hw.scaleSub'))}${tile(t('hw.cost'), `${b.max_shader_cost}/5`, t('hw.costSub'))}</div></div></div></div>
    <div class="two"><div class="panel">${head('cpu', t('hw.device'), t('hw.device.sub'), `<button type="button" class="btn sm" data-a="rescan">${icon('refresh')}${tx('hw.rescan')}</button>`)}<dl class="kv">${facts.map(([k, v]) => `<div><dt>${esc(k)}</dt><dd>${esc(v)}</dd></div>`).join('')}</dl></div>
      <div class="panel">${head('film', t('hw.decoders'), t('hw.decoders.sub'))}<div class="tbl-wrap"><table class="matrix"><thead><tr><th scope="col">Codec</th>${SIZES.map(s => `<th scope="col">${s[0]}</th>`).join('')}</tr></thead><tbody>${Object.keys(CODECS).map(c => decoderRow(c, hw.decode.find(d => d.codec === c))).join('')}</tbody></table></div></div></div>
    <div class="panel">${head('info', t('hw.reasons'), '')}<ul class="reasons">${tr.reasons.map(r => `<li>${icon('check')}<span>${esc(r)}</span></li>`).join('') || `<li class="muted">${tx('hw.noReasons')}</li>`}</ul></div></div>`;
}
function decoderRow(codec, d) {
  const cell = ([, w, h]) => {
    const yes = d && Math.max(d.max_width, d.max_height) >= w && Math.min(d.max_width, d.max_height) >= h, text = tx(yes ? 'hw.supported' : 'hw.unsupported');
    return `<td class="${yes ? 'yes' : 'no'}" title="${text}">${icon(yes ? 'check' : 'x')}<span class="sr">${text}</span></td>`;
  };
  return `<tr><td><b>${CODECS[codec]}</b><small>${d ? tx('hw.upTo', { w: d.max_width, h: d.max_height }) : tx('hw.cpuDecode')}</small></td>${SIZES.map(cell).join('')}</tr>`;
}

Object.assign(actions, {
  hwTab(b) { tab = b.dataset.v; store.set('nouwall.hwTab', tab); box.innerHTML = ''; renderHardware(); $(`[data-a="hwTab"][data-v="${tab}"]`, box).focus(); },
});
box.addEventListener('change', async ev => {
  if (ev.target.id === 'tierOverride' && await saveGeneral({ tier_override: ev.target.value || null })) toast(t('toast.tier'));
});
