import { BUILTIN, STRINGS } from './strings.js';

let lang = 'en';
const t = (key, vars = {}) => {
  const s = (STRINGS[lang] && STRINGS[lang][key]) ?? STRINGS.en[key] ?? key;
  return s.replace(/\{(\w+)\}/g, (m, k) => (k in vars ? vars[k] : m));
};
function applyStrings() {
  document.documentElement.lang = lang;
  document.querySelectorAll('[data-i18n]').forEach(el => { el.textContent = t(el.dataset.i18n); });
  document.querySelectorAll('[data-i18n-html]').forEach(el => { el.innerHTML = t(el.dataset.i18nHtml); });
  document.querySelectorAll('[data-i18n-title]').forEach(el => { el.title = t(el.dataset.i18nTitle); });
  document.querySelectorAll('[data-i18n-placeholder]').forEach(el => { el.placeholder = t(el.dataset.i18nPlaceholder); });
  document.querySelectorAll('[data-i18n-aria]').forEach(el => { el.setAttribute('aria-label', t(el.dataset.i18nAria)); });
  document.querySelectorAll('.nav-btn').forEach(b => { b.title = t('tab.' + b.dataset.tab); });
}

// ---------- IPC ----------
const pending = new Map();
const listeners = {};
// Not from zero: a slow answer must never meet a request of a newer page.
let seq = Date.now();
window.__nouwall = {
  resolve(id, ok, payload) { const p = pending.get(id); if (!p) return; pending.delete(id); ok ? p.res(payload) : p.rej(new Error(payload)); },
  emit(name, payload) { (listeners[name] || []).forEach(f => f(payload)); },
};
const call = (cmd, args = {}) => new Promise((res, rej) => { const id = ++seq; pending.set(id, { res, rej }); window.ipc.postMessage(JSON.stringify({ id, cmd, args })); });
const on = (name, f) => (listeners[name] ||= []).push(f);

// ---------- helpers ----------
const $ = s => document.querySelector(s);
const $$ = s => [...document.querySelectorAll(s)];
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const icon = (id, cls = 'i') => `<svg class="${cls}"><use href="#i-${id}"/></svg>`;
const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
const KIND_ICON = { shader: 'sparkles', video: 'film', web: 'globe', image: 'sparkles' };
const kindName = k => t('kind.' + k);
const SEV_ICON = { critical: 'octagon', warn: 'alert', info: 'info' };
const TABS = ['library', 'monitors', 'hardware', 'settings', 'about'];
const DEFAULT_DISPLAY = { fit: 'cover', zoom: 1, pan_x: 0, pan_y: 0, resolution: null };
const libUrl = (e, file) => '/lib/' + encodeURIComponent(e.id) + '/' + String(file || e.entry).split('/').map(encodeURIComponent).join('/');
const resLabel = (w, h) => { const s = Math.min(w, h); return s >= 4320 ? '8K' : s >= 2160 ? '4K' : s >= 1440 ? '1440p' : s >= 1080 ? '1080p' : s >= 720 ? '720p' : `${w}×${h}`; };
const setRangeFill = el => el.style.setProperty('--p', ((el.value - el.min) / (el.max - el.min) * 100) + '%');
const store = { get(k) { try { return localStorage.getItem(k); } catch (_) { return null; } }, set(k, v) { try { localStorage.setItem(k, v); } catch (_) {} } };
const builtinText = (e, field) => { const b = BUILTIN[e.id]; const known = b && [b.en[field], b.id[field]]; return known && known.includes(e[field]) ? (b[lang][field] ?? e[field]) : e[field]; };
const titleOf = e => (e ? builtinText(e, 'title') : '');
const descOf = e => builtinText(e, 'description');

let state = null;
let filter = 'all';
let query = '';
let selected = store.get('nouwall.sel');
let draft = null;        // display settings being edited for the selected wallpaper
let draftDirty = false;
let selMonitor = null;   // monitor highlighted on the Monitor tab
let currentTab = 'library';

function toast(text, err = false, ms = 4200) {
  const el = document.createElement('div');
  el.className = 'toast' + (err ? ' err' : '');
  el.innerHTML = icon(err ? 'alert' : 'check') + `<div>${esc(text)}</div>`;
  $('#toasts').append(el);
  setTimeout(() => el.remove(), ms);
}

/** Same math as nouwall_core::Display::place: where a source image lands on a target. */
function place(d, sw, sh, tw, th) {
  const zoom = clamp(+d.zoom || 1, 0.5, 2), px = clamp(+d.pan_x || 0, -1, 1), py = clamp(+d.pan_y || 0, -1, 1);
  let sx, sy;
  if (d.fit === 'contain') sx = sy = Math.min(tw / sw, th / sh);
  else if (d.fit === 'stretch') { sx = tw / sw; sy = th / sh; }
  else if (d.fit === 'center') sx = sy = 1;
  else sx = sy = Math.max(tw / sw, th / sh);
  const w = sw * sx * zoom, h = sh * sy * zoom;
  return { x: (tw - w) / 2 * (1 + px), y: (th - h) / 2 * (1 + py), w, h };
}
function renderSize(d, mw, mh) {
  if (d.resolution && d.resolution < mh) { const h = Math.max(360, d.resolution); return [Math.round(mw * h / mh), h]; }
  return [mw, mh];
}

// ---------- shader preview (WebGL2 for GLSL, WebGPU for WGSL) ----------
const GLSL_HEAD = `#version 300 es
precision highp float; precision highp int;
uniform vec3 iResolution; uniform float iTime; uniform float iTimeDelta; uniform int iFrame; uniform vec4 iMouse; uniform vec4 iDate;
out vec4 nouwall_frag_color;
`;
const GLSL_TAIL = `
void main() { vec4 c = vec4(0.0, 0.0, 0.0, 1.0); mainImage(c, gl_FragCoord.xy); nouwall_frag_color = vec4(c.rgb, 1.0); }`;
const WGSL_HEAD = `
struct NouwallUniforms { resolution: vec3<f32>, time: f32, mouse: vec4<f32>, time_delta: f32, frame: i32, _pad: vec2<f32>, date: vec4<f32>, };
@group(0) @binding(0) var<uniform> u: NouwallUniforms;
@vertex fn nouwall_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}
`;
const WGSL_TAIL = `
@fragment fn nouwall_fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
let c = main_image(vec2<f32>(pos.x, u.resolution.y - pos.y));
return vec4<f32>(c.rgb, 1.0);
}`;
const isWgsl = e => /\.wgsl$/i.test(e.entry);
const srcCache = new Map();
async function shaderSource(e) {
  if (!srcCache.has(e.id)) {
    const r = await fetch(libUrl(e));
    if (!r.ok) throw new Error(t('toast.shaderRead'));
    srcCache.set(e.id, await r.text());
  }
  return srcCache.get(e.id);
}
function dateVec() { const d = new Date(); return [d.getFullYear(), d.getMonth(), d.getDate(), d.getHours() * 3600 + d.getMinutes() * 60 + d.getSeconds() + d.getMilliseconds() / 1000]; }

function glProgram(gl, src) {
  const vs = gl.createShader(gl.VERTEX_SHADER);
  gl.shaderSource(vs, '#version 300 es\nvoid main(){vec2 p=vec2(float((gl_VertexID<<1)&2),float(gl_VertexID&2));gl_Position=vec4(p*2.0-1.0,0.0,1.0);}');
  gl.compileShader(vs);
  const fs = gl.createShader(gl.FRAGMENT_SHADER);
  gl.shaderSource(fs, GLSL_HEAD + src.replace(/^\s*#version.*$/m, '') + GLSL_TAIL);
  gl.compileShader(fs);
  if (!gl.getShaderParameter(fs, gl.COMPILE_STATUS)) throw new Error((gl.getShaderInfoLog(fs) || 'GLSL error').split('\n')[0]);
  const p = gl.createProgram();
  gl.attachShader(p, vs); gl.attachShader(p, fs); gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) || 'link error');
  const loc = n => gl.getUniformLocation(p, n);
  return { p, u: { res: loc('iResolution'), time: loc('iTime'), dt: loc('iTimeDelta'), frame: loc('iFrame'), mouse: loc('iMouse'), date: loc('iDate') } };
}
function glDraw(gl, prog, w, h, time, frame) {
  gl.viewport(0, 0, w, h);
  gl.useProgram(prog.p);
  gl.uniform3f(prog.u.res, w, h, 1); gl.uniform1f(prog.u.time, time); gl.uniform1f(prog.u.dt, 1 / 60);
  gl.uniform1i(prog.u.frame, frame); gl.uniform4f(prog.u.mouse, 0, 0, 0, 0); gl.uniform4fv(prog.u.date, dateVec());
  gl.drawArrays(gl.TRIANGLES, 0, 3);
}

let gpuDevice = null;
async function webgpu() {
  if (gpuDevice) return gpuDevice;
  if (!navigator.gpu) throw new Error('WebGPU is not available in this WebView2');
  const adapter = await navigator.gpu.requestAdapter({ powerPreference: 'low-power' });
  if (!adapter) throw new Error('No WebGPU adapter');
  gpuDevice = await adapter.requestDevice();
  gpuDevice.lost.then(() => { gpuDevice = null; });
  return gpuDevice;
}
async function gpuPipeline(device, src, format) {
  const module = device.createShaderModule({ code: WGSL_HEAD + src + WGSL_TAIL });
  const info = await module.getCompilationInfo();
  const err = info.messages.find(m => m.type === 'error');
  if (err) throw new Error(err.message);
  const pipeline = device.createRenderPipeline({ layout: 'auto', vertex: { module, entryPoint: 'nouwall_vs' }, fragment: { module, entryPoint: 'nouwall_fs', targets: [{ format }] }, primitive: { topology: 'triangle-list' } });
  const buf = device.createBuffer({ size: 64, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
  const group = device.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries: [{ binding: 0, resource: { buffer: buf } }] });
  return { pipeline, buf, group };
}
function gpuUniforms(device, p, w, h, time, frame) {
  const data = new ArrayBuffer(64), f = new Float32Array(data), i = new Int32Array(data);
  f[0] = w; f[1] = h; f[2] = 1; f[3] = time; f[8] = 1 / 60; i[9] = frame; f.set(dateVec(), 12);
  device.queue.writeBuffer(p.buf, 0, data);
}
function gpuPass(device, p, view) {
  const enc = device.createCommandEncoder();
  const pass = enc.beginRenderPass({ colorAttachments: [{ view, loadOp: 'clear', storeOp: 'store', clearValue: { r: 0, g: 0, b: 0, a: 1 } }] });
  pass.setPipeline(p.pipeline); pass.setBindGroup(0, p.group); pass.draw(3); pass.end();
  return enc;
}

/** Live shader on a canvas; returns a stop function. */
async function liveShader(canvas, e, scaleFn) {
  const src = await shaderSource(e);
  let stopped = false, raf = 0, frame = 0;
  const t0 = performance.now() - 4000;
  const size = () => {
    const r = canvas.getBoundingClientRect(), dpr = Math.min(devicePixelRatio || 1, 2), s = scaleFn();
    return [Math.max(1, Math.round(r.width * dpr * s)), Math.max(1, Math.round(r.height * dpr * s))];
  };
  if (isWgsl(e)) {
    const device = await webgpu();
    const ctx = canvas.getContext('webgpu');
    const format = navigator.gpu.getPreferredCanvasFormat();
    ctx.configure({ device, format, alphaMode: 'opaque' });
    const p = await gpuPipeline(device, src, format);
    const loop = () => {
      if (stopped) return;
      const [w, h] = size();
      if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
      gpuUniforms(device, p, w, h, (performance.now() - t0) / 1000, frame++);
      device.queue.submit([gpuPass(device, p, ctx.getCurrentTexture().createView()).finish()]);
      raf = requestAnimationFrame(loop);
    };
    loop();
  } else {
    const gl = canvas.getContext('webgl2', { antialias: false, powerPreference: 'low-power' });
    if (!gl) throw new Error('WebGL2 is not available');
    const prog = glProgram(gl, src);
    const loop = () => {
      if (stopped) return;
      const [w, h] = size();
      if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
      glDraw(gl, prog, w, h, (performance.now() - t0) / 1000, frame++);
      raf = requestAnimationFrame(loop);
    };
    loop();
  }
  return () => { stopped = true; cancelAnimationFrame(raf); };
}

// ---------- thumbnails ----------
const thumbs = new Map();      // id -> data URL (or null when not possible)
const thumbQueue = [];
let thumbBusy = false;
let thumbGl = null;
const TW = 320, TH = 180;
function queueThumb(e) {
  if (thumbs.has(e.id) || thumbQueue.some(x => x.id === e.id) || e.kind === 'web') return;
  thumbQueue.push(e);
  pumpThumbs();
}
async function pumpThumbs() {
  if (thumbBusy) return;
  thumbBusy = true;
  while (thumbQueue.length) {
    const e = thumbQueue.shift();
    let url = null;
    try { url = e.kind === 'video' ? await videoThumb(e) : await shaderThumb(e); } catch (_) { url = null; }
    thumbs.set(e.id, url);
    if (url) $$(`[data-thumb="${CSS.escape(e.id)}"]`).forEach(el => { el.innerHTML = `<img alt="" src="${url}">` + (el.dataset.on ? `<span class="on">${icon('check')}</span>` : ''); });
  }
  thumbBusy = false;
}
function videoThumb(e) {
  return new Promise((res, rej) => {
    const v = document.createElement('video');
    v.muted = true; v.preload = 'auto'; v.src = libUrl(e);
    const done = setTimeout(() => { v.removeAttribute('src'); v.load(); rej(new Error('timeout')); }, 8000);
    v.onloadedmetadata = () => { v.currentTime = Math.min(2, (v.duration || 4) / 3); };
    v.onseeked = () => {
      clearTimeout(done);
      const c = document.createElement('canvas'); c.width = TW; c.height = TH;
      const r = place({ fit: 'cover', zoom: 1 }, v.videoWidth || TW, v.videoHeight || TH, TW, TH);
      c.getContext('2d').drawImage(v, r.x, r.y, r.w, r.h);
      const url = c.toDataURL('image/jpeg', 0.8);
      v.removeAttribute('src'); v.load();
      res(url);
    };
    v.onerror = () => { clearTimeout(done); rej(new Error('video')); };
  });
}
async function shaderThumb(e) {
  const src = await shaderSource(e);
  const time = 6;
  if (isWgsl(e)) {
    const device = await webgpu();
    const p = await gpuPipeline(device, src, 'rgba8unorm');
    const tex = device.createTexture({ size: [TW, TH], format: 'rgba8unorm', usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC });
    const out = device.createBuffer({ size: TW * TH * 4, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
    gpuUniforms(device, p, TW, TH, time, 0);
    const enc = gpuPass(device, p, tex.createView());
    enc.copyTextureToBuffer({ texture: tex }, { buffer: out, bytesPerRow: TW * 4 }, [TW, TH]);
    device.queue.submit([enc.finish()]);
    await out.mapAsync(GPUMapMode.READ);
    const px = new Uint8ClampedArray(out.getMappedRange().slice(0));
    out.unmap(); tex.destroy(); out.destroy();
    const c = document.createElement('canvas'); c.width = TW; c.height = TH;
    c.getContext('2d').putImageData(new ImageData(px, TW, TH), 0, 0);
    return c.toDataURL('image/jpeg', 0.85);
  }
  if (!thumbGl) { const c = document.createElement('canvas'); c.width = TW; c.height = TH; thumbGl = c.getContext('webgl2', { preserveDrawingBuffer: true }); }
  const gl = thumbGl;
  const prog = glProgram(gl, src);
  glDraw(gl, prog, TW, TH, time, 0);
  const url = gl.canvas.toDataURL('image/jpeg', 0.85);
  gl.deleteProgram(prog.p);
  return url;
}
function thumbHtml(e, on) {
  const url = thumbs.get(e.id);
  if (!thumbs.has(e.id)) queueThumb(e);
  const badge = on ? `<span class="on">${icon('check')}</span>` : '';
  return `<div class="thumb ${e.kind}" data-thumb="${esc(e.id)}"${on ? ' data-on="1"' : ''}>${url ? `<img alt="" src="${url}">` : icon(KIND_ICON[e.kind])}${badge}</div>`;
}

// ---------- library ----------
const entry = id => state && state.library.find(e => e.id === id);
const activeIds = () => new Set(state.monitors.map(m => m.wallpaper).filter(Boolean));
const primary = () => state.monitors.find(m => m.primary) || state.monitors[0] || { index: 0, width: 1920, height: 1080, x: 0, y: 0 };
function targetMonitor() {
  const v = $('#targetSel').value;
  return v === 'all' || v === '' ? primary() : state.monitors.find(m => m.index === Number(v)) || primary();
}

function renderList() {
  const active = activeIds();
  const q = query.toLowerCase();
  const lib = state.library.filter(e => (filter === 'all' || e.kind === filter) && (!q || titleOf(e).toLowerCase().includes(q)));
  if (!lib.length) {
    $('#library').innerHTML = `<div class="empty">${icon('layers')}<div>${esc(state.library.length ? t('lib.noMatch') : t('lib.none'))}</div></div>`;
    return;
  }
  $('#library').innerHTML = lib.map(e => {
    const facts = [esc(kindName(e.kind))];
    if (e.video) { facts.push(resLabel(e.video.width, e.video.height)); if (e.video.fps) facts.push(`${e.video.fps} fps`); }
    else if (e.shader_cost) facts.push(esc(t('lib.load', { n: e.shader_cost })));
    else if (e.remote) facts.push(esc(t('lib.online')));
    const w = e.warnings[0];
    const warn = w && w.severity !== 'info' ? `<span class="sep">·</span><span class="w-${w.severity}" title="${esc(w.title)}">${icon(SEV_ICON[w.severity])}</span>` : '';
    return `<button class="item" role="option" data-id="${esc(e.id)}" aria-selected="${e.id === selected}">
      ${thumbHtml(e, active.has(e.id))}
      <div class="meta"><div class="name" title="${esc(titleOf(e))}">${esc(titleOf(e))}</div><div class="facts">${icon(KIND_ICON[e.kind])}${facts.join('<span class="sep">·</span>')}${warn}</div></div>
    </button>`;
  }).join('');
}

function monitorOptions() {
  let o = `<option value="all">${esc(t('lib.allMonitors'))}</option>`;
  if (state.monitors.length > 1) state.monitors.forEach(m => o += `<option value="${m.index}">${esc(t('lib.monitorN', { n: m.index + 1 }))} · ${m.width}×${m.height}</option>`);
  return o;
}

// Stage: rebuilt only when the selected wallpaper changes, so the preview keeps playing across state pushes.
let stageKey = '';
let stopPreview = null;
function renderStage(force = false) {
  const e = entry(selected);
  const key = e ? `${e.id}|${e.entry}|${e.kind}` : '';
  const prevTarget = $('#targetSel').value;
  $('#targetSel').innerHTML = monitorOptions();
  if ([...$('#targetSel').options].some(o => o.value === prevTarget)) $('#targetSel').value = prevTarget;
  $('#controls').hidden = !e;
  if (!e) {
    stopLive();
    stageKey = '';
    $('#viewport').innerHTML = vpMessage('layers', t('lib.pick'));
    $('#stageInfo').innerHTML = '';
    return;
  }
  if (key !== stageKey || force) {
    stageKey = key;
    draft = { ...DEFAULT_DISPLAY, ...(e.display || {}) };
    draftDirty = false;
    buildPreview(e);
  }
  renderInfo(e);
  syncControls();
}

function warnLines(list) {
  return list.map(w => `<div class="warn-line ${w.severity}">${icon(SEV_ICON[w.severity])}<div><b>${esc(w.title)}</b><span>${esc(w.message)}</span></div></div>`).join('');
}

function renderInfo(e) {
  const active = state.monitors.filter(m => m.wallpaper === e.id).map(m => t('lib.monitorN', { n: m.index + 1 }));
  const chips = [`<span class="chip">${icon(KIND_ICON[e.kind])}${esc(kindName(e.kind))}</span>`];
  if (e.video) {
    chips.push(`<span class="chip">${e.video.width}×${e.video.height}</span>`);
    if (e.video.fps) chips.push(`<span class="chip">${e.video.fps} fps</span>`);
    if (e.video.codec) chips.push(`<span class="chip">${esc(e.video.codec.toUpperCase())}</span>`);
  }
  if (e.shader_cost) chips.push(`<span class="chip">${esc(t('lib.load', { n: e.shader_cost }))}</span>`);
  if (e.remote) chips.push(`<span class="chip">${icon('globe')}${esc(t('lib.online'))}</span>`);
  if (active.length) chips.unshift(`<span class="chip ok">${icon('check')}${esc(t('lib.activeOn', { list: active.join(', ') }))}</span>`);
  const desc = descOf(e) || (e.author ? t('lib.by', { name: e.author }) : '');
  $('#stageInfo').innerHTML = `
    <div class="stage-title"><div class="t"><h2>${esc(titleOf(e))}</h2>${desc ? `<p>${esc(desc)}</p>` : ''}</div>
      <button class="btn ghost sm icon danger" id="delBtn" title="${esc(t('lib.delete'))}" aria-label="${esc(t('lib.delete'))}">${icon('trash')}</button></div>
    <div class="badges">${chips.join('')}</div>${warnLines(e.warnings)}`;
  $('#delBtn').onclick = () => askDelete(e.id);
}

function stopLive() { if (stopPreview) { stopPreview(); stopPreview = null; } }

function vpMessage(ic, text) {
  return `<div class="vp-msg">${icon(ic)}<div>${esc(text)}</div></div>`;
}
const vpBadges = () => `<div class="vp-badges"><span class="chip live">${esc(t('lib.live'))}</span><span class="chip" id="vpRes"></span></div>`;

function buildPreview(e) {
  stopLive();
  const vp = $('#viewport');
  vp.innerHTML = '';
  if (e.kind === 'video') {
    const v = document.createElement('video');
    v.muted = true; v.loop = true; v.autoplay = true; v.playsInline = true; v.src = libUrl(e);
    v.onerror = () => { vp.innerHTML = vpMessage('film', t('lib.noVideo')) + vpBadges(); updatePreview(); };
    v.onloadedmetadata = updatePreview;
    vp.append(v);
  } else if (e.kind === 'shader') {
    const c = document.createElement('canvas');
    vp.append(c);
    liveShader(c, e, () => shaderScale()).then(stop => {
      if (stageKey.startsWith(e.id + '|')) stopPreview = stop; else stop();
    }).catch(err => { vp.innerHTML = vpMessage('sparkles', t('lib.noPreview', { msg: err.message })) + vpBadges(); updatePreview(); });
  } else {
    const f = document.createElement('iframe');
    // Opaque origin: a wallpaper page must not reach window.ipc of the settings UI.
    f.setAttribute('sandbox', 'allow-scripts');
    f.setAttribute('referrerpolicy', 'no-referrer');
    f.src = e.remote ? e.entry : libUrl(e);
    vp.append(f);
  }
  vp.insertAdjacentHTML('beforeend', vpBadges());
  updatePreview();
}

function shaderScale() {
  const m = targetMonitor();
  if (draft && draft.resolution) return clamp(draft.resolution / m.height, 0.25, 1);
  return state.tier.budget.render_scale;
}

function updatePreview() {
  const e = entry(selected);
  if (!e || !draft) return;
  const m = targetMonitor();
  const vp = $('#viewport');
  vp.style.aspectRatio = `${m.width} / ${m.height}`;
  const vw = vp.clientWidth || 1, k = vw / m.width;
  const v = vp.querySelector('video');
  if (v && v.videoWidth) {
    const r = place(draft, v.videoWidth, v.videoHeight, m.width, m.height);
    Object.assign(v.style, { left: r.x * k + 'px', top: r.y * k + 'px', width: r.w * k + 'px', height: r.h * k + 'px' });
  }
  const f = vp.querySelector('iframe');
  if (f) {
    const z = clamp(+draft.zoom || 1, 0.5, 2);
    const lw = m.width / z, lh = m.height / z;
    Object.assign(f.style, { left: 0, top: 0, width: lw + 'px', height: lh + 'px', transform: `scale(${vw / lw})` });
  }
  const res = $('#vpRes');
  if (res) {
    if (e.kind === 'shader') { const s = shaderScale(); res.textContent = t('lib.render', { w: Math.round(m.width * s), h: Math.round(m.height * s) }); }
    else if (e.kind === 'video') { const [w, h] = renderSize(draft, m.width, m.height); res.textContent = t('lib.render', { w, h }); }
    else res.textContent = t('lib.webZoom', { w: m.width, h: m.height, n: Math.round((+draft.zoom || 1) * 100) });
  }
}
new ResizeObserver(() => updatePreview()).observe($('#viewport'));

const panText = (v, neg, pos) => v === 0 ? t('pan.center') : t(v < 0 ? neg : pos, { n: Math.abs(v) });
function syncControls() {
  const e = entry(selected);
  if (!e || !draft) return;
  const m = targetMonitor();
  const isWeb = e.kind === 'web', isShader = e.kind === 'shader', isVideo = e.kind === 'video';
  $('#ctlFit').hidden = !isVideo;
  $('#ctlPanX').hidden = $('#ctlPanY').hidden = !isVideo;
  $('#ctlZoom').hidden = isShader;
  $('#ctlRes').hidden = isWeb;
  $$('#fitSeg button').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.fit === draft.fit)));
  $('#fitHint').textContent = t(`fit.${draft.fit}.long`);
  $('#zoomLabel').textContent = t(isWeb ? 'lib.zoom' : 'lib.size');
  $('#zoomHint').textContent = t(isWeb ? 'lib.zoom.hint' : 'lib.size.hint');
  const z = Math.round((+draft.zoom || 1) * 100);
  $('#zoom').value = z; $('#zoomVal').textContent = z + '%';
  const px = Math.round((+draft.pan_x || 0) * 100), py = Math.round((+draft.pan_y || 0) * 100);
  $('#panX').value = px; $('#panXVal').textContent = panText(px, 'pan.left', 'pan.right');
  $('#panY').value = py; $('#panYVal').textContent = panText(py, 'pan.up', 'pan.down');
  $$('#controls input[type=range]').forEach(setRangeFill);
  // Resolution choices up to the monitor height.
  const steps = [2160, 1440, 1080, 900, 720, 540].filter(h => h < m.height);
  const tierPct = Math.round(state.tier.budget.render_scale * 100);
  let opts = `<option value="">${esc(isShader ? t('res.autoTier', { n: tierPct }) : t('res.native', { w: m.width, h: m.height }))}</option>`;
  if (isShader && tierPct < 100) opts += `<option value="${m.height}">${esc(t('res.full', { w: m.width, h: m.height }))}</option>`;
  steps.forEach(h => opts += `<option value="${h}">${h}p · ${Math.round(m.width * h / m.height)}×${h}</option>`);
  $('#resSel').innerHTML = opts;
  const rv = draft.resolution ? String(draft.resolution) : '';
  $('#resSel').value = [...$('#resSel').options].some(o => o.value === rv) ? rv : '';
  if (isShader) {
    const s = shaderScale(), w = Math.round(m.width * s), h = Math.round(m.height * s);
    $('#resVal').textContent = Math.round(s * 100) + '%';
    $('#resHint').textContent = s < 1 ? t('res.shaderScaled', { w, h }) : t('res.shaderFull');
  } else {
    const [w, h] = renderSize(draft, m.width, m.height);
    const saved = Math.round((1 - (w * h) / (m.width * m.height)) * 100);
    $('#resVal').textContent = `${w}×${h}`;
    $('#resHint').textContent = saved > 0 ? t('res.videoScaled', { w, h, n: saved }) : t('res.videoFull');
  }
  $('#dirty').hidden = !draftDirty;
  $('#saveDisp').disabled = !draftDirty;
  updatePreview();
}

const norm = d => ({ fit: d.fit, zoom: +(+d.zoom).toFixed(2), pan_x: +(+d.pan_x).toFixed(2), pan_y: +(+d.pan_y).toFixed(2), resolution: d.resolution || null });
function editDraft(patch) {
  draft = { ...draft, ...patch };
  const e = entry(selected);
  draftDirty = JSON.stringify(norm(draft)) !== JSON.stringify(norm({ ...DEFAULT_DISPLAY, ...(e.display || {}) }));
  syncControls();
}

$$('#fitSeg button').forEach(b => b.onclick = () => editDraft({ fit: b.dataset.fit }));
$('#zoom').oninput = ev => editDraft({ zoom: ev.target.value / 100 });
$('#panX').oninput = ev => editDraft({ pan_x: ev.target.value / 100 });
$('#panY').oninput = ev => editDraft({ pan_y: ev.target.value / 100 });
$('#resSel').onchange = ev => editDraft({ resolution: ev.target.value ? Number(ev.target.value) : null });
$('#targetSel').onchange = () => syncControls();
$('#resetDisp').onclick = () => editDraft({ ...DEFAULT_DISPLAY });

async function saveDisplay() {
  const e = entry(selected);
  const d = norm(draft);
  await call('display', { id: e.id, display: { ...d, resolution: d.resolution || undefined } });
  draftDirty = false;
  syncControls();
}
$('#saveDisp').onclick = async () => { try { await saveDisplay(); toast(t('toast.saved')); } catch (err) { toast(err.message, true); } };
$('#applyBtn').onclick = async () => {
  const e = entry(selected);
  if (!e) return;
  try { if (draftDirty) await saveDisplay(); } catch (err) { return toast(err.message, true); }
  apply(e.id, $('#targetSel').value);
};

$('#library').addEventListener('click', ev => {
  const item = ev.target.closest('.item');
  if (item) select(item.dataset.id);
});
$('#library').addEventListener('dblclick', ev => {
  const item = ev.target.closest('.item');
  if (item) apply(item.dataset.id, $('#targetSel').value);
});
function select(id) {
  if (id === selected) return;
  selected = id;
  store.set('nouwall.sel', id);
  $$('#library .item').forEach(i => i.setAttribute('aria-selected', String(i.dataset.id === id)));
  renderStage();
  if (matchMedia('(max-width: 1080px)').matches) $('#content').scrollTo({ top: 0, behavior: 'smooth' });
}
$('#search').oninput = ev => { query = ev.target.value; renderList(); };
$$('#filterSeg button').forEach(b => b.onclick = () => {
  filter = b.dataset.filter;
  $$('#filterSeg button').forEach(x => x.setAttribute('aria-pressed', String(x === b)));
  renderList();
});

// ---------- monitors ----------
function wallpaperOptions(current) {
  return `<option value="">${esc(t('mon.pick'))}</option>` + state.library.map(e => `<option value="${esc(e.id)}" ${e.id === current ? 'selected' : ''}>${esc(titleOf(e))}</option>`).join('');
}
function renderMonitors() {
  const ms = state.monitors;
  const map = $('#layoutMap');
  if (!ms.length) { map.innerHTML = ''; $('#monitors').innerHTML = `<div class="empty">${icon('monitor')}${esc(t('mon.none'))}</div>`; return; }
  // Diagram drawn to scale inside the map box.
  const minX = Math.min(...ms.map(m => m.x)), minY = Math.min(...ms.map(m => m.y));
  const maxX = Math.max(...ms.map(m => m.x + m.width)), maxY = Math.max(...ms.map(m => m.y + m.height));
  const W = map.clientWidth || 600, H = map.clientHeight || 220, pad = 24;
  const k = Math.min((W - pad * 2) / (maxX - minX), (H - pad * 2) / (maxY - minY));
  const ox = (W - (maxX - minX) * k) / 2, oy = (H - (maxY - minY) * k) / 2;
  map.innerHTML = ms.map(m => {
    const e = entry(m.wallpaper), th = e && thumbs.get(e.id);
    return `<div class="mon-box${selMonitor === m.index ? ' sel' : ''}" data-mon="${m.index}" title="${esc(t('lib.monitorN', { n: m.index + 1 }))}" style="left:${ox + (m.x - minX) * k + 2}px;top:${oy + (m.y - minY) * k + 2}px;width:${m.width * k - 4}px;height:${m.height * k - 4}px;${th ? `background-image:url(${th})` : ''}">
      <span class="num">${m.index + 1}</span><span class="cap">${m.width}×${m.height}${e ? ' · ' + esc(titleOf(e)) : ''}</span></div>`;
  }).join('');
  $('#monitors').innerHTML = ms.map(m => {
    const e = entry(m.wallpaper);
    const status = m.paused ? `<span class="chip warn">${icon('pause')}${esc(t('pause.' + m.paused))}</span>` : `<span class="chip ok">${icon('play')}${esc(t('mon.running'))}</span>`;
    const name = t('lib.monitorN', { n: m.index + 1 }) + (m.primary ? ' · ' + t('mon.primary') : '');
    return `<div class="panel mon-card${selMonitor === m.index ? ' sel' : ''}" data-mon="${m.index}">
      <div class="mon-head"><div class="num">${m.index + 1}</div><div class="t"><h3>${esc(name)}</h3><span title="${esc(m.status || '')}">${esc(m.status || t('mon.noRenderer'))}</span></div>${status}</div>
      <div class="specs">
        <div class="spec"><div class="k">${esc(t('mon.res'))}</div><div class="v">${m.width}×${m.height}</div></div>
        <div class="spec"><div class="k">${esc(t('mon.refresh'))}</div><div class="v">${m.refresh_hz} Hz</div></div>
        <div class="spec wide"><div class="k">${esc(t('mon.device'))}</div><div class="v mono" title="${esc(m.device)}">${esc(m.device || '-')}</div></div>
      </div>
      <div class="mon-wp">
        ${e ? thumbHtml(e, false) : `<div class="thumb">${icon('monitor')}</div>`}
        <div class="t"><b title="${esc(titleOf(e))}">${e ? esc(titleOf(e)) : `<span class="muted">${esc(t('mon.noWallpaper'))}</span>`}</b>
          <select data-assign="${m.index}" aria-label="${esc(name)}">${wallpaperOptions(m.wallpaper)}</select></div>
      </div>
    </div>`;
  }).join('');
}
$('#monitors').addEventListener('change', ev => {
  const s = ev.target.closest('select[data-assign]');
  if (s && s.value) apply(s.value, s.dataset.assign);
});
const pickMonitor = ev => {
  const b = ev.target.closest('[data-mon]');
  if (!b || ev.target.closest('select')) return;
  selMonitor = Number(b.dataset.mon);
  renderMonitors();
};
$('#layoutMap').addEventListener('click', pickMonitor);
$('#monitors').addEventListener('click', pickMonitor);
new ResizeObserver(() => { if (state && currentTab === 'monitors') renderMonitors(); }).observe($('#layoutMap'));

// ---------- hardware ----------
function renderHardware() {
  const hw = state.hardware, tr = state.tier, b = tr.budget, T = tr.tier.toUpperCase();
  $('#tierBig').textContent = T;
  $('#medal').style.setProperty('--deg', { low: '120deg', mid: '240deg', high: '360deg' }[tr.tier] || '120deg');
  $('#tierTitle').textContent = t(tr.overridden ? 'hw.forced' : 'hw.detected', { t: T });
  $('#tierSub').textContent = tr.overridden ? t('hw.autoWas', { t: tr.detected.toUpperCase() }) : t('hw.limitsUsed');
  $('#tierOverride').value = state.config.general.tier_override || '';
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

// ---------- settings ----------
function renderSettings() {
  const g = state.config.general;
  $$('[data-key]').forEach(el => {
    const v = el.dataset.key === 'autostart' ? state.autostart : g[el.dataset.key];
    if (el.type === 'checkbox') el.checked = !!v; else el.value = String(v);
  });
  // Show the rate that is really used; rates above the tier's limit cannot be chosen.
  const limit = state.tier.budget.shader_fps, rates = $$('#fpsSeg button').map(b => Number(b.dataset.fps));
  const used = Math.max(...rates.filter(r => r <= Math.min(g.fps_cap, limit)), rates[0]);
  $$('#fpsSeg button').forEach(b => {
    const fps = Number(b.dataset.fps);
    b.disabled = fps > limit && fps !== rates[0];
    b.title = b.disabled ? t('set.fps.limit', { tier: state.tier.tier.toUpperCase(), n: limit }) : '';
    b.setAttribute('aria-pressed', String(fps === used));
  });
  $$('#langSeg button').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.lang === (g.language || 'auto'))));
  $('#volLabel').textContent = Math.round(g.volume * 100) + '%';
  $$('#tab-settings input[type=range]').forEach(setRangeFill);
}
async function saveSettings(patch = {}) {
  const g = { ...state.config.general };
  $$('[data-key]').forEach(el => {
    const k = el.dataset.key;
    g[k] = el.type === 'checkbox' ? el.checked : el.dataset.type === 'number' ? Number(el.value) : el.value;
  });
  g.tier_override = $('#tierOverride').value || null;
  Object.assign(g, patch);
  try { await call('settings', { general: g }); } catch (err) { toast(err.message, true); refresh(); }
}
$$('[data-key]').forEach(el => el.addEventListener('change', () => saveSettings()));
$('[data-key="volume"]').addEventListener('input', e => { $('#volLabel').textContent = Math.round(e.target.value * 100) + '%'; setRangeFill(e.target); });
$$('#fpsSeg button').forEach(b => b.onclick = () => saveSettings({ fps_cap: Number(b.dataset.fps) }));
$$('#langSeg button').forEach(b => b.onclick = () => saveSettings({ language: b.dataset.lang }));
$('#tierOverride').addEventListener('change', async () => { await saveSettings(); toast(t('toast.tier')); });

// ---------- about ----------
let toldVersion = store.get('nouwall.newer');
function renderAbout() {
  $('#ver').textContent = 'v' + state.version;
  const l = state.latest;
  $('#latest').hidden = !l;
  $('#latest').textContent = l ? t(l.newer ? 'about.newer' : 'about.latest', { v: l.version }) : '';
  $('#openRelease').hidden = !(l && l.newer);
  if (l && l.newer && toldVersion !== l.version) { toldVersion = l.version; store.set('nouwall.newer', l.version); toast(t('toast.newer', { v: l.version })); }
  $('#paths').innerHTML = [['Library', state.paths.library], ['Config', state.paths.config], ['Log', state.paths.log]]
    .map(([k, p]) => `<div class="path"><span class="k">${k}</span><code>${esc(p)}</code><button class="btn ghost sm icon" data-copy="${esc(p)}" title="${esc(t('about.copy'))}" aria-label="${esc(t('about.copyAria', { k }))}">${icon('copy')}</button></div>`).join('');
}
$('#paths').addEventListener('click', async ev => {
  const b = ev.target.closest('[data-copy]');
  if (!b) return;
  try { await navigator.clipboard.writeText(b.dataset.copy); toast(t('toast.copied')); } catch (_) { toast(t('toast.copyFail'), true); }
});

// ---------- render ----------
function setHeader() {
  $('#title').textContent = t('tab.' + currentTab);
  $('#subtitle').textContent = t('sub.' + currentTab);
}
function render() {
  if (!state) return;
  if (state.lang && state.lang !== lang) { lang = state.lang; applyStrings(); }
  setHeader();
  if (!entry(selected)) {
    const p = primary();
    selected = (p && p.wallpaper && entry(p.wallpaper)) ? p.wallpaper : (state.library[0] || {}).id || null;
  }
  $('#tierChip').innerHTML = `${icon('cpu')}Tier ${state.tier.tier.toUpperCase()}`;
  $('#pauseBtn').innerHTML = state.paused ? `${icon('play')}<span>${esc(t('resume'))}</span>` : `${icon('pause')}<span>${esc(t('pause'))}</span>`;
  $('#navFoot').innerHTML = `<div class="gpu" title="${esc(state.hardware.gpu.name)}">${esc(state.hardware.gpu.name)}</div>
    <div class="sub"><span>${esc(t('mon.count', { n: state.monitors.length }))}</span><span class="chip accent" style="height:20px">${state.tier.tier.toUpperCase()}</span></div>
    ${state.attached ? '' : `<div class="sub" style="color:var(--warn)">${esc(t('mon.notAttached'))}</div>`}`;
  renderList(); renderStage(); renderMonitors(); renderHardware(); renderSettings(); renderAbout(); showProblems();
}

let shownProblems = [];
/** Say each problem once, and again only after it went away and came back. */
function showProblems() {
  const now = state.problems || [];
  now.filter(p => !shownProblems.includes(p)).forEach(p => toast(p, true, 12000));
  shownProblems = now;
}

async function refresh() { state = await call('state'); render(); }
on('state', s => {
  const before = entry(selected);
  state = s;
  // Keep unsaved edits; refresh the draft when the stored display changed elsewhere.
  const after = entry(selected);
  if (before && after && !draftDirty && JSON.stringify(before.display) !== JSON.stringify(after.display)) draft = { ...DEFAULT_DISPLAY, ...(after.display || {}) };
  render();
});

// ---------- apply / confirm / delete / import ----------
// Escape closes them, focus stays inside and goes back afterwards. The safe
// choice has the focus, so a stray Enter does no harm.
function openDialog(sel, focus) {
  const d = $(sel);
  if (!d.open) d.showModal();
  $(focus).focus();
}
let pendingApply = null;
function showConfirm(id, monitor, warnings) {
  const e = entry(id);
  pendingApply = { id, monitor };
  const crit = warnings.some(w => w.severity === 'critical');
  $('#confirmTitle span').textContent = t(crit ? 'confirm.crit' : 'confirm.warn');
  $('#confirmLead').textContent = t('confirm.lead', { title: e ? titleOf(e) : id, tier: state ? state.tier.tier.toUpperCase() : '' });
  $('#confirmList').innerHTML = warnLines(warnings);
  openDialog('#confirm', '#confirmCancel');
}
on('confirm', p => showConfirm(p.id, p.monitor, p.warnings));
$('#confirmCancel').onclick = () => $('#confirm').close();
$('#confirm').onclose = () => { pendingApply = null; };
$('#confirmOk').onclick = async () => {
  const p = pendingApply;
  $('#confirm').close();
  if (p) await apply(p.id, p.monitor, true);
};
async function apply(id, monitor, force = false) {
  try {
    const r = await call('apply', { id, monitor: monitor === 'all' || monitor === '' || monitor == null ? 'all' : Number(monitor), force });
    if (!r.applied) return showConfirm(id, monitor, r.warnings);
    const e = entry(id);
    toast(t('toast.applied', { title: e ? titleOf(e) : id }));
  } catch (err) { toast(err.message, true); }
}

let pendingDelete = null;
function askDelete(id) {
  const e = entry(id);
  pendingDelete = id;
  $('#delLead').textContent = t('del.lead', { title: e ? titleOf(e) : id });
  openDialog('#delDlg', '#delCancel');
}
$('#delCancel').onclick = () => $('#delDlg').close();
$('#delDlg').onclose = () => { pendingDelete = null; };
$('#delOk').onclick = async () => {
  const id = pendingDelete;
  $('#delDlg').close();
  if (!id) return;
  try { await call('remove', { id }); thumbs.delete(id); srcCache.delete(id); toast(t('toast.removed')); } catch (err) { toast(err.message, true); }
};

function afterImport(r) {
  if (!r) return;
  const w = r.warnings && r.warnings[0];
  selected = r.id; store.set('nouwall.sel', r.id);
  toast(w ? t('toast.importedWarn', { title: r.title, warn: w.title }) : t('toast.imported', { title: r.title }));
}
const closeMenu = () => { $('#importMenu').hidden = true; $('#importBtn').setAttribute('aria-expanded', 'false'); };
$('#importBtn').onclick = ev => { ev.stopPropagation(); const m = $('#importMenu'); m.hidden = !m.hidden; $('#importBtn').setAttribute('aria-expanded', String(!m.hidden)); };
document.addEventListener('click', ev => { if (!ev.target.closest('.menu-wrap')) closeMenu(); });
async function importWith(cmd) {
  closeMenu();
  $('#importBtn').disabled = true;
  try { afterImport(await call(cmd)); } catch (err) { toast(err.message, true); }
  $('#importBtn').disabled = false;
}
$('#importFile').onclick = () => importWith('import');
$('#importFolder').onclick = () => importWith('import_folder');
$('#importUrl').onclick = () => { closeMenu(); $('#importBtn').focus(); $('#urlErr').textContent = ''; openDialog('#urlDlg', '#urlInput'); };
$('#urlCancel').onclick = () => $('#urlDlg').close();
$('#urlForm').onsubmit = async ev => {
  ev.preventDefault();
  $('#urlErr').textContent = '';
  $('#urlOk').disabled = true;
  try { afterImport(await call('import_url', { url: $('#urlInput').value.trim(), title: $('#urlName').value })); $('#urlDlg').close(); $('#urlForm').reset(); }
  catch (err) { $('#urlErr').textContent = err.message; $('#urlInput').focus(); }
  $('#urlOk').disabled = false;
};

// ---------- navigation ----------
function showTab(tab) {
  currentTab = tab;
  $$('.nav-btn').forEach(b => b.setAttribute('aria-current', String(b.dataset.tab === tab)));
  $$('.content > section').forEach(s => s.hidden = s.id !== 'tab-' + tab);
  setHeader();
  $('#content').scrollTop = 0;
  store.set('nouwall.tab', tab);
  // Only the Library preview animates; stop it elsewhere to save GPU time.
  if (tab === 'library') { if (state) renderStage(true); } else { stopLive(); stageKey = ''; $('#viewport').innerHTML = ''; }
  // Renderer status changes without a state event (loading -> playing); fetch a fresh copy.
  if (tab === 'monitors' && state) { renderMonitors(); refresh().catch(() => {}); }
}
$$('.nav-btn').forEach(b => b.onclick = () => showTab(b.dataset.tab));

document.addEventListener('visibilitychange', () => {
  if (document.hidden) { stopLive(); stageKey = ''; }
  else if (state && currentTab === 'library') renderStage(true);
});

$('#pauseBtn').onclick = () => call('pause', { paused: !state.paused });
$('#rescan').onclick = async () => { state = await call('rescan'); render(); toast(t('toast.rescan')); };
$('#openLib').onclick = () => call('open_library');
$('#openLog').onclick = () => call('open_log');
$('#openRepo').onclick = () => call('open_url', { url: 'https://github.com/BBguss/Nouwall' });
$('#openRelease').onclick = () => call('open_url', { url: state.latest.url });
$('#quit').onclick = () => call('quit');
document.addEventListener('keydown', e => { if (e.key === 'Escape' && !$('#importMenu').hidden) { closeMenu(); $('#importBtn').focus(); } });

applyStrings();
{ const tab = store.get('nouwall.tab'); showTab(TABS.includes(tab) ? tab : 'library'); }
refresh();
