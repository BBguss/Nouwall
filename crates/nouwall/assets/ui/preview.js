// The live preview on the Library screen and the small pictures in the lists.
// Nothing runs while the window is hidden or another screen is open.
import { clamp, cssFilter, kindOf, moved, place, renderSize } from './logic.js';
import { $, $$, KIND_ICON, call, chip, entry, esc, icon, libUrl, quiet, t, titleOf, ui } from './page.js';

// ---------- shaders (WebGL2 for GLSL, WebGPU for WGSL) ----------
const GLSL_HEAD = `#version 300 es
precision highp float; precision highp int;
uniform vec3 iResolution; uniform float iTime; uniform float iTimeDelta; uniform int iFrame; uniform vec4 iMouse; uniform vec4 iDate;
uniform sampler2D iChannel0; uniform sampler2D iChannel1; uniform sampler2D iChannel2; uniform sampler2D iChannel3; uniform vec3 iChannelResolution[4];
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
/** The app fills in the parameter values: the saved ones, or `values`. */
const shaderSource = (e, values) => call('shader', values ? { id: e.id, values } : { id: e.id });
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


/** Draws a shader on a canvas. `load` swaps the source and keeps the old one when the new one fails. */
async function shaderView(canvas, e) {
  if (isWgsl(e)) {
    const device = await webgpu(), format = navigator.gpu.getPreferredCanvasFormat();
    const ctx = canvas.getContext('webgpu');
    ctx.configure({ device, format, alphaMode: 'opaque' });
    let p = null;
    return {
      async load(src) { const next = await gpuPipeline(device, src, format); p?.buf.destroy(); p = next; },
      draw(w, h, time, frame) { gpuUniforms(device, p, w, h, time, frame); device.queue.submit([gpuPass(device, p, ctx.getCurrentTexture().createView()).finish()]); },
      free() { p?.buf.destroy(); ctx.unconfigure(); },
    };
  }
  const gl = canvas.getContext('webgl2', { antialias: false, powerPreference: 'low-power', preserveDrawingBuffer: true });
  if (!gl) throw new Error('WebGL2 is not available');
  let prog = null;
  return {
    async load(src) { const next = glProgram(gl, src); if (prog) gl.deleteProgram(prog.p); prog = next; },
    draw(w, h, time, frame) { glDraw(gl, prog, w, h, time, frame); },
    free() { gl.getExtension('WEBGL_lose_context')?.loseContext(); },
  };
}

// ---------- stage ----------
/** What is on the stage; null while nothing runs. */
let live = null;
let wanted = null;      // { e, draft, monitor } as last asked for
let onStage = true;     // the stage is scrolled into view
const vp = () => $('#viewport');
const visible = () => !document.hidden && onStage && ui.tab === 'library';

const message = (ic, text) => `<div class="vp-msg">${icon(ic)}<div>${esc(text)}</div></div>`;
const badges = () => `<div class="vp-badges">${chip(t('lib.live'), '', 'live')}<span class="chip" id="vpRes"></span></div>`;

function stop() {
  if (!live) return;
  const old = live;
  live = null;
  old.over = true;
  cancelAnimationFrame(old.raf);
  clearTimeout(old.wait);
  old.view?.free();
  $$('video', vp()).forEach(v => { v.removeAttribute('src'); v.load(); });
  vp().innerHTML = '';
}

/** Show a wallpaper with these settings; the picture only starts again when it is another one. */
export function showPreview(e, draft, monitor) {
  const again = live && live.id === e.id && live.entry === e.entry && live.kind === kindOf(e);
  wanted = { e, draft, monitor };
  if (again) { live.e = e; update(); } else restart();
}
export function clearPreview() { wanted = null; stop(); vp().innerHTML = message('layers', t('lib.pick')); }
/** Start or stop after the window, the screen or the wallpaper file changed. */
export function restart() {
  stop();
  if (wanted && visible()) start(wanted.e);
}
export function refreshPreview() {
  if (!visible()) stop(); else if (!live) restart(); else update();
}

function fail(l, ic, text) {
  if (l.over) return;
  l.view?.free(); l.view = null;
  vp().innerHTML = message(ic, text) + badges();
  update();
}

function start(e) {
  const l = live = { e, id: e.id, entry: e.entry, kind: kindOf(e), raf: 0, t0: performance.now(), over: false, picture: 0, values: '' };
  const box = vp();
  box.innerHTML = badges();
  if (e.kind === 'video') {
    const v = l.el = document.createElement('video');
    v.muted = true; v.loop = true; v.playsInline = true; v.preload = 'auto'; v.src = libUrl(e);
    v.onerror = () => fail(l, 'film', t('lib.noVideo'));
    v.onloadedmetadata = () => { update(); if (!quiet.matches) v.play().catch(() => {}); };
    box.prepend(v);
  } else if (e.kind === 'shader') {
    const c = l.el = document.createElement('canvas');
    box.prepend(c);
    shaderView(c, e).then(async view => {
      if (l.over) return view.free();
      l.view = view;
      await loadShader(l);
      if (!l.over) loop(l);
    }).catch(err => fail(l, 'sparkles', t('lib.noPreview', { msg: err.message })));
  } else if (e.kind === 'image') {
    const i = l.el = document.createElement('img');
    i.alt = ''; i.draggable = false; i.onload = update;
    i.onerror = () => fail(l, 'image', t('lib.noImage'));
    box.prepend(i);
    if (e.slideshow) pictures(e).then(p => { l.pictures = p; if (!l.over) { p.files.length ? showPicture(l.picture) : fail(l, 'images', t('slides.none')); } }).catch(err => fail(l, 'images', err.message));
    else i.src = libUrl(e);
  } else {
    const f = l.el = document.createElement('iframe');
    // Opaque origin: a wallpaper page must not reach window.ipc of the settings UI.
    f.setAttribute('sandbox', 'allow-scripts');
    f.setAttribute('referrerpolicy', 'no-referrer');
    f.title = titleOf(e); f.tabIndex = -1;
    f.src = e.remote ? e.entry : libUrl(e);
    box.prepend(f);
  }
  update();
}

async function loadShader(l) {
  const values = JSON.stringify(wanted.draft.values);
  l.values = values;
  await l.view.load(await shaderSource(l.e, JSON.parse(values)));
}
/** Frames for what moves: a shader, a picture with a slow movement, a trimmed video. */
function loop(l) {
  cancelAnimationFrame(l.raf);
  let last = 0, frame = 0;
  const step = now => {
    if (l.over) return;
    const fps = Math.min(30, ui.state.tier.budget.shader_fps || 30);
    if (now - last >= 1000 / fps - 4) { last = now; drawFrame(l, frame++); }
    if (moves(l)) l.raf = requestAnimationFrame(step);
  };
  step(performance.now());
}
const moves = l => !quiet.matches && (l.kind === 'shader' ? !!l.view : l.el instanceof HTMLImageElement && wanted.draft.motion.style !== 'none');
function drawFrame(l, frame) {
  const time = quiet.matches ? 0 : (performance.now() - l.t0) / 1000;
  if (l.kind !== 'shader') return position(l, time);
  if (!l.view) return;
  const c = l.el, r = c.getBoundingClientRect(), dpr = Math.min(devicePixelRatio || 1, 2), s = shaderScale(wanted.draft, wanted.monitor);
  const w = Math.max(1, Math.round(r.width * dpr * s)), h = Math.max(1, Math.round(r.height * dpr * s));
  if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
  l.view.draw(w, h, time + 4, frame);
}
export function shaderScale(draft, monitor) {
  return draft.display.resolution ? clamp(draft.display.resolution / monitor.height, 0.1, 1) : ui.state.tier.budget.render_scale;
}

/** Put the picture where the desktop would put it. */
function position(l, time = 0) {
  const { draft, monitor: m } = wanted, el = l.el, k = (vp().clientWidth || 1) / m.width;
  const [w, h] = [el.videoWidth || el.naturalWidth, el.videoHeight || el.naturalHeight];
  if (!w) return;
  const d = l.e.kind === 'image' && time ? moved(draft.motion, draft.display, time) : draft.display;
  const r = place(d, w, h, m.width, m.height);
  Object.assign(el.style, { left: r.x * k + 'px', top: r.y * k + 'px', width: r.w * k + 'px', height: r.h * k + 'px' });
}

/** Take over the settings that changed. */
function update() {
  if (!wanted) return;
  const { e, draft, monitor: m } = wanted, box = vp(), frameW = box.parentElement.clientWidth;
  if (!frameW) return;
  // A portrait monitor would push everything else off the screen.
  box.style.width = (m.width >= m.height ? frameW : Math.min(frameW, 440 * m.width / m.height)) + 'px';
  box.style.aspectRatio = `${m.width} / ${m.height}`;
  const badge = $('#vpRes');
  if (badge) {
    if (e.kind === 'web') badge.textContent = t('lib.webZoom', { w: m.width, h: m.height, n: Math.round(draft.display.zoom * 100) });
    else {
      const s = shaderScale(draft, m), [w, h] = e.kind === 'shader' ? [Math.round(m.width * s), Math.round(m.height * s)] : renderSize(draft.display, m.width, m.height);
      badge.textContent = t('lib.render', { w, h });
    }
  }
  const l = live;
  if (!l || !l.el || !l.el.isConnected) return;
  if (e.can_adjust) l.el.style.filter = cssFilter(draft.adjust, box.clientHeight);
  if (l.kind === 'web') {
    const lw = m.width / draft.display.zoom;
    Object.assign(l.el.style, { left: 0, top: 0, width: lw + 'px', height: m.height / draft.display.zoom + 'px', transform: `scale(${box.clientWidth / lw})` });
  } else if (l.kind === 'shader') {
    if (l.view && JSON.stringify(draft.values) !== l.values) {
      clearTimeout(l.wait);
      // A slider sends many values; compile when it rests for a moment.
      l.wait = setTimeout(() => loadShader(l).then(() => { if (!l.over && !moves(l)) drawFrame(l, 0); }).catch(err => fail(l, 'sparkles', t('lib.noPreview', { msg: err.message }))), 120);
    } else if (l.view && !moves(l)) drawFrame(l, 0);
  } else {
    if (l.kind === 'video') playPart(l);
    if (moves(l)) loop(l); else position(l);
  }
}

// ---------- video: speed and trim ----------
let onTime = () => {};
/** `f(seconds)` is called while a video plays. */
export const whenPlaying = f => { onTime = f; };
export const videoLength = () => (live && live.kind === 'video' && Number.isFinite(live.el.duration) ? live.el.duration : 0);
function playPart(l) {
  const v = l.el, p = wanted.draft.playback;
  v.playbackRate = clamp(p.speed, 0.25, 4);
  const end = () => wanted.draft.playback.end ?? v.duration;
  const inside = () => { const q = wanted.draft.playback; if (v.currentTime < q.start - 0.25 || v.currentTime > end() - 0.02) v.currentTime = q.start; };
  if (v.readyState) inside();
  if (!v.ontimeupdate) v.ontimeupdate = () => { if (l.over) return; if (!v.seeking) inside(); onTime(v.currentTime); };
}
export function seek(s) { if (live && live.kind === 'video' && live.el.readyState) live.el.currentTime = s; }

// ---------- slideshows ----------
const folders = new Map();     // id -> { files, count, url }
/** Pictures of a slideshow. The app hands out an address for the folder. */
export function pictures(e) {
  if (!folders.has(e.id)) folders.set(e.id, call('pictures', { id: e.id }).catch(err => { folders.delete(e.id); throw err; }));
  return folders.get(e.id);
}
export const pictureUrl = (p, file) => p.url + file.split('/').map(encodeURIComponent).join('/');
export const shownPicture = () => live?.picture || 0;
export function showPicture(n) {
  if (!live?.pictures) return;
  live.picture = clamp(n, 0, live.pictures.files.length - 1);
  live.el.src = pictureUrl(live.pictures, live.pictures.files[live.picture]);
}

// ---------- when to run ----------
document.addEventListener('visibilitychange', () => { refreshPreview(); pumpThumbs(); });
quiet.addEventListener('change', restart);
new ResizeObserver(() => { if (live) update(); }).observe($('#viewport').parentElement);
new IntersectionObserver(list => { onStage = list[list.length - 1].isIntersecting; refreshPreview(); }, { root: $('#content') }).observe($('#viewport').parentElement);
addEventListener('pagehide', stop);

// ---------- small pictures ----------
const thumbs = new Map();      // id -> data URL, or null when there is none
const queue = [];
let busy = false;
const TW = 320, TH = 180;
/** Make the small picture again after the wallpaper changed. */
export function forgetThumb(id) { thumbs.delete(id); folders.delete(id); }
function wantThumb(e) {
  if (!e || thumbs.has(e.id) || queue.some(x => x.id === e.id) || e.kind === 'web') return;
  queue.push(e);
  pumpThumbs();
}
/** Made when they come into view, so a large library does not cost anything at the start. */
const seen = new IntersectionObserver(list => list.forEach(x => { if (x.isIntersecting) { seen.unobserve(x.target); wantThumb(entry(x.target.dataset.thumb)); } }));
let looking = 0;
function watchThumbs() {
  cancelAnimationFrame(looking);
  looking = requestAnimationFrame(() => $$('.thumb[data-thumb]').forEach(el => { if (!thumbs.has(el.dataset.thumb)) seen.observe(el); }));
}
async function pumpThumbs() {
  if (busy) return;
  busy = true;
  while (queue.length && !document.hidden) {
    const e = queue.shift();
    let url = null;
    try { url = await (e.kind === 'video' ? videoThumb(e) : e.kind === 'image' ? imageThumb(libUrl(e)) : shaderThumb(e)); } catch (_) { url = null; }
    thumbs.set(e.id, url);
    if (url) $$(`[data-thumb="${CSS.escape(e.id)}"]`).forEach(el => { $('.i', el)?.remove(); el.insertAdjacentHTML('afterbegin', `<img alt="" src="${url}">`); });
    if (url) $$(`[data-back="${CSS.escape(e.id)}"]`).forEach(el => { el.style.backgroundImage = `url("${url}")`; });
  }
  // Keep no GPU context around for pictures that are done.
  thumbGl?.getExtension('WEBGL_lose_context')?.loseContext();
  thumbGl = null;
  busy = false;
}
/** `source` (w x h pixels) cropped to the size of a small picture. */
function smallCopy(source, w, h) {
  const c = document.createElement('canvas'); c.width = TW; c.height = TH;
  const r = place({ fit: 'cover', zoom: 1 }, w || TW, h || TH, TW, TH);
  c.getContext('2d').drawImage(source, r.x, r.y, r.w, r.h);
  return c.toDataURL('image/jpeg', 0.8);
}
async function imageThumb(url) {
  const i = new Image();
  i.src = url;
  await i.decode();
  return smallCopy(i, i.naturalWidth, i.naturalHeight);
}
const small = new Map();
/** Small copy of one picture of a slideshow; null when it cannot be read. */
export async function smallPicture(url) {
  if (!small.has(url)) small.set(url, await imageThumb(url).catch(() => null));
  return small.get(url);
}
function videoThumb(e) {
  return new Promise((res, rej) => {
    const v = document.createElement('video');
    const end = f => { clearTimeout(limit); v.onerror = null; f(); v.removeAttribute('src'); v.load(); };
    const limit = setTimeout(() => end(() => rej(new Error('timeout'))), 8000);
    v.muted = true; v.preload = 'auto'; v.src = libUrl(e);
    v.onloadedmetadata = () => { v.currentTime = Math.min(2, (v.duration || 4) / 3); };
    v.onseeked = () => end(() => { try { res(smallCopy(v, v.videoWidth, v.videoHeight)); } catch (err) { rej(err); } });
    v.onerror = () => end(() => rej(new Error('video')));
  });
}
let thumbGl = null;
async function shaderThumb(e) {
  const src = await shaderSource(e), time = 6;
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
    out.unmap(); tex.destroy(); out.destroy(); p.buf.destroy();
    const c = document.createElement('canvas'); c.width = TW; c.height = TH;
    c.getContext('2d').putImageData(new ImageData(px, TW, TH), 0, 0);
    return c.toDataURL('image/jpeg', 0.85);
  }
  if (!thumbGl) { const c = document.createElement('canvas'); c.width = TW; c.height = TH; thumbGl = c.getContext('webgl2', { preserveDrawingBuffer: true }); }
  const gl = thumbGl, prog = glProgram(gl, src);
  glDraw(gl, prog, TW, TH, time, 0);
  const url = gl.canvas.toDataURL('image/jpeg', 0.85);
  gl.deleteProgram(prog.p);
  return url;
}
const picture = id => { const url = thumbs.get(id); return url ? `<img alt="" src="${url}">` : ''; };
export function thumbHtml(e, active) {
  if (!e) return `<div class="thumb">${icon('x')}</div>`;
  if (!thumbs.has(e.id)) watchThumbs();
  const kind = kindOf(e);
  return `<div class="thumb ${kind}" data-thumb="${esc(e.id)}">${picture(e.id) || icon(KIND_ICON[kind])}${active ? `<span class="on">${icon('check')}</span>` : ''}</div>`;
}
/** Attributes for an element with the small picture as background; `css` is its other style. */
export function backAttr(e, css = '') {
  if (!e) return `style="${css}"`;
  wantThumb(e);
  const url = thumbs.get(e.id);
  return `data-back="${esc(e.id)}" style="${css}${url ? `;background-image:url('${url}')` : ''}"`;
}
