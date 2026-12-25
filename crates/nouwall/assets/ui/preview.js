// The live preview on the Library screen and the small pictures in the lists.
// Nothing runs while nobody can look at the window or another screen is open.
import { clamp, cssFilter, kindOf, moved, place, renderSize, shownAdjust } from './logic.js';
import { $, $$, KIND_ICON, call, chip, entry, esc, icon, libUrl, quiet, t, titleOf, ui } from './page.js';
import { awake, frames, onAwake, touch } from './pace.js';

// ---------- shaders (WebGL2 for GLSL, WebGPU for WGSL) ----------
const GLSL_HEAD = `#version 300 es
precision highp float; precision highp int;
uniform vec3 iResolution; uniform float iTime; uniform float iTimeDelta; uniform int iFrame; uniform float iFrameRate; uniform vec4 iMouse; uniform vec4 iDate;
uniform sampler2D iChannel0; uniform sampler2D iChannel1; uniform sampler2D iChannel2; uniform sampler2D iChannel3; uniform vec3 iChannelResolution[4];
out vec4 nouwall_frag_color;
#define iChannelTime float[4](iTime, iTime, iTime, iTime)
#define iSampleRate 44100.0
#define texture2D texture
#define texture2DLod textureLod
`;
const GLSL_TAIL = `
void main() { vec4 c = vec4(0.0, 0.0, 0.0, 1.0); mainImage(c, gl_FragCoord.xy); nouwall_frag_color = vec4(c.rgb, 1.0); }`;
const WGSL_HEAD = `
struct NouwallUniforms { resolution: vec3<f32>, time: f32, mouse: vec4<f32>, time_delta: f32, frame: i32, frame_rate: f32, _pad: f32, date: vec4<f32>, };
@group(0) @binding(0) var<uniform> u: NouwallUniforms;
@group(1) @binding(2) var channel0: texture_2d<f32>; @group(1) @binding(6) var channel0_sampler: sampler;
@group(1) @binding(3) var channel1: texture_2d<f32>; @group(1) @binding(7) var channel1_sampler: sampler;
@group(1) @binding(4) var channel2: texture_2d<f32>; @group(1) @binding(8) var channel2_sampler: sampler;
@group(1) @binding(5) var channel3: texture_2d<f32>; @group(1) @binding(9) var channel3_sampler: sampler;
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
/** Pictures larger than this are made smaller; the preview does not need more. */
const LONGEST = 2048;
/** What the shader reads as `iChannel0`..`3`: pictures, or the sound, which is silent here. */
function channelsOf(e, src) {
  return Promise.all([0, 1, 2, 3].map(async i => {
    const c = (e.channels || [])[i];
    if (!c || !new RegExp(`\\b(iC|c)hannel${i}(_sampler)?\\b`).test(src)) return null;
    // The middle of a waveform is silence.
    if (!c.file) return { ...c, wrap: 'clamp', width: 512, height: 2, bytes: new Uint8Array(1024).fill(128, 512) };
    try {
      const r = await fetch(libUrl(e, c.file));
      if (!r.ok) return null;
      const file = await r.blob(), how = { ...(c.flip && { imageOrientation: 'flipY' }), premultiplyAlpha: 'none', colorSpaceConversion: 'none' };
      let bitmap = await createImageBitmap(file, how);
      const s = LONGEST / Math.max(bitmap.width, bitmap.height);
      if (s < 1) {
        const [w, h] = [bitmap.width, bitmap.height].map(n => Math.max(1, Math.round(n * s)));
        bitmap.close();
        bitmap = await createImageBitmap(file, { ...how, resizeWidth: w, resizeHeight: h });
      }
      return { ...c, width: bitmap.width, height: bitmap.height, bitmap };
    } catch (_) { return null; }  // Black, as on the desktop.
  }));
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
  gl.useProgram(p);
  gl.uniform1f(loc('iFrameRate'), 60);
  for (let i = 0; i < 4; i++) gl.uniform1i(loc('iChannel' + i), i);
  return { p, u: { res: loc('iResolution'), time: loc('iTime'), dt: loc('iTimeDelta'), frame: loc('iFrame'), mouse: loc('iMouse'), date: loc('iDate'), sizes: loc('iChannelResolution') } };
}
/** Put the channels on texture units 0 to 3. */
function glTextures(gl, channels) {
  const sizes = new Float32Array(12), wraps = { repeat: gl.REPEAT, clamp: gl.CLAMP_TO_EDGE, mirror: gl.MIRRORED_REPEAT };
  const textures = channels.map((c, i) => {
    if (!c) return null;
    const x = gl.createTexture(), smooth = c.filter !== 'nearest', set = (k, v) => gl.texParameteri(gl.TEXTURE_2D, k, v);
    gl.activeTexture(gl.TEXTURE0 + i);
    gl.bindTexture(gl.TEXTURE_2D, x);
    if (c.bitmap) { gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, gl.RGBA, gl.UNSIGNED_BYTE, c.bitmap); c.bitmap.close(); }
    else gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, c.width, c.height, 0, gl.RED, gl.UNSIGNED_BYTE, c.bytes);
    const mips = smooth && c.bitmap;
    if (mips) gl.generateMipmap(gl.TEXTURE_2D);
    set(gl.TEXTURE_MIN_FILTER, mips ? gl.LINEAR_MIPMAP_LINEAR : smooth ? gl.LINEAR : gl.NEAREST);
    set(gl.TEXTURE_MAG_FILTER, smooth ? gl.LINEAR : gl.NEAREST);
    set(gl.TEXTURE_WRAP_S, wraps[c.wrap]); set(gl.TEXTURE_WRAP_T, wraps[c.wrap]);
    sizes.set([c.width, c.height, 1], i * 3);
    return x;
  });
  return { sizes, free() { textures.forEach(x => gl.deleteTexture(x)); } };
}
function glDraw(gl, prog, w, h, time, frame, sizes) {
  gl.viewport(0, 0, w, h);
  gl.useProgram(prog.p);
  if (prog.u.sizes) gl.uniform3fv(prog.u.sizes, sizes);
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
  gpuDevice.lost.then(() => { gpuDevice = null; if (live && isWgsl(live.e)) lost(live); });
  return gpuDevice;
}
/** Textures and samplers of the four channels, as bind group 1. A channel without input is black. */
function gpuTextures(device, channels) {
  const both = [0, 1, 2, 3], visibility = GPUShaderStage.FRAGMENT, wraps = { repeat: 'repeat', clamp: 'clamp-to-edge', mirror: 'mirror-repeat' };
  const layout = device.createBindGroupLayout({ entries: [...both.map(i => ({ binding: 2 + i, visibility, texture: {} })), ...both.map(i => ({ binding: 6 + i, visibility, sampler: {} }))] });
  const textures = channels.map(c => {
    const size = c ? [c.width, c.height] : [1, 1];
    const x = device.createTexture({ size, format: c && !c.bitmap ? 'r8unorm' : 'rgba8unorm', usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT });
    if (c?.bitmap) { device.queue.copyExternalImageToTexture({ source: c.bitmap }, { texture: x }, size); c.bitmap.close(); }
    else if (c) device.queue.writeTexture({ texture: x }, c.bytes, { bytesPerRow: c.width }, size);
    return x;
  });
  const samplers = channels.map(c => {
    const filter = c?.filter === 'nearest' ? 'nearest' : 'linear', edge = wraps[c?.wrap || 'repeat'];
    return device.createSampler({ magFilter: filter, minFilter: filter, addressModeU: edge, addressModeV: edge });
  });
  const group = device.createBindGroup({ layout, entries: [...textures.map((x, i) => ({ binding: 2 + i, resource: x.createView() })), ...samplers.map((x, i) => ({ binding: 6 + i, resource: x }))] });
  return { layout, group, free() { textures.forEach(x => x.destroy()); } };
}
async function gpuPipeline(device, src, format, inputs) {
  const module = device.createShaderModule({ code: WGSL_HEAD + src + WGSL_TAIL });
  const info = await module.getCompilationInfo();
  const err = info.messages.find(m => m.type === 'error');
  if (err) throw new Error(err.message);
  const uniforms = device.createBindGroupLayout({ entries: [{ binding: 0, visibility: GPUShaderStage.FRAGMENT, buffer: {} }] });
  const layout = device.createPipelineLayout({ bindGroupLayouts: [uniforms, inputs.layout] });
  const pipeline = device.createRenderPipeline({ layout, vertex: { module, entryPoint: 'nouwall_vs' }, fragment: { module, entryPoint: 'nouwall_fs', targets: [{ format }] }, primitive: { topology: 'triangle-list' } });
  const buf = device.createBuffer({ size: 64, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
  const group = device.createBindGroup({ layout: uniforms, entries: [{ binding: 0, resource: { buffer: buf } }] });
  return { pipeline, buf, group, inputs: inputs.group };
}
function gpuUniforms(device, p, w, h, time, frame) {
  const data = new ArrayBuffer(64), f = new Float32Array(data), i = new Int32Array(data);
  f[0] = w; f[1] = h; f[2] = 1; f[3] = time; f[8] = 1 / 60; i[9] = frame; f[10] = 60; f.set(dateVec(), 12);
  device.queue.writeBuffer(p.buf, 0, data);
}
function gpuPass(device, p, view) {
  const enc = device.createCommandEncoder();
  const pass = enc.beginRenderPass({ colorAttachments: [{ view, loadOp: 'clear', storeOp: 'store', clearValue: { r: 0, g: 0, b: 0, a: 1 } }] });
  pass.setPipeline(p.pipeline); pass.setBindGroup(0, p.group); pass.setBindGroup(1, p.inputs); pass.draw(3); pass.end();
  return enc;
}


/**
 * Draws a shader on a canvas, and nothing before the first one is loaded. `load` swaps the source and
 * keeps the old one when the new one fails, or when `old()` says that a newer one was asked for.
 */
async function shaderView(canvas, e) {
  if (isWgsl(e)) {
    const device = await webgpu(), format = navigator.gpu.getPreferredCanvasFormat();
    const ctx = canvas.getContext('webgpu');
    ctx.configure({ device, format, alphaMode: 'opaque' });
    let p = null, channels = null, inputs = null;
    return {
      async load(src, old) {
        inputs = await (channels ||= channelsOf(e, src).then(c => gpuTextures(device, c)));
        const next = await gpuPipeline(device, src, format, inputs);
        if (old()) return next.buf.destroy();
        p?.buf.destroy(); p = next;
      },
      draw(w, h, time, frame) { if (!p) return; gpuUniforms(device, p, w, h, time, frame); device.queue.submit([gpuPass(device, p, ctx.getCurrentTexture().createView()).finish()]); },
      free() { p?.buf.destroy(); inputs?.free(); ctx.unconfigure(); },
    };
  }
  const gl = canvas.getContext('webgl2', { antialias: false, powerPreference: 'low-power' });
  if (!gl) throw new Error('WebGL2 is not available');
  let prog = null, channels = null, inputs = null;
  return {
    async load(src, old) {
      inputs = await (channels ||= channelsOf(e, src).then(c => glTextures(gl, c)));
      if (old()) return;
      const next = glProgram(gl, src);
      if (prog) gl.deleteProgram(prog.p);
      prog = next;
    },
    draw(w, h, time, frame) { if (prog) glDraw(gl, prog, w, h, time, frame, inputs.sizes); },
    free() { gl.getExtension('WEBGL_lose_context')?.loseContext(); },
  };
}

// ---------- stage ----------
/** Frames a second of what moves. The ones of a web page are counted in frames.js. */
const FPS = 20;
/** What is on the stage; null while it is empty. */
let live = null;
let wanted = null;      // { e, draft, monitor } as last asked for
let onStage = true;     // the stage is scrolled into view
const vp = () => $('#viewport');
const visible = () => !document.hidden && onStage && ui.tab === 'library';

const message = (ic, text) => `<div class="vp-msg">${icon(ic)}<div>${esc(text)}</div></div>`;
const badges = () => '<div class="vp-badges"><span class="chip" id="vpLive"></span><span class="chip" id="vpRes"></span></div>';

function stop() {
  if (!live) return;
  const old = live;
  live = null;
  old.over = true;
  old.halt?.();
  clearTimeout(old.wait);
  old.view?.free();
  $$('video', vp()).forEach(v => { v.removeAttribute('src'); v.load(); });
  vp().innerHTML = '';
}

const filesOf = e => JSON.stringify([e.channels, e.reloaded, e.added]);
/** Show a wallpaper with these settings; the picture only starts again when it is another one. */
export function showPreview(e, draft, monitor) {
  const same = live && live.id === e.id && live.entry === e.entry && live.kind === kindOf(e), again = same && live.files === filesOf(e);
  // The shader was edited.
  const edited = same && !again;
  if (edited) forgetThumb(e.id);
  wanted = { e, draft, monitor };
  if (again && live.subfolders === draft.slideshow?.subfolders) { live.e = e; update(); } else restart();
  // The program it was edited with is in front, and this window next to it.
  if (edited) touch();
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
  l.halt?.(); l.halt = null;
  vp().innerHTML = message(ic, text) + badges();
  update();
}

const MINUTE = 60000;
let lostAt = -MINUTE;
/** The graphics driver was reset, and what was on the stage is gone. */
function lost(l) {
  if (l.over || !l.view) return;
  const again = performance.now() - lostAt < MINUTE;
  lostAt = performance.now();
  fail(l, 'sparkles', t('lib.noPreview', { msg: t('lib.reset') }));
  // A shader that is too much for the driver must not reset it over and over.
  if (!again) l.wait = setTimeout(restart, 1000);
}

function start(e) {
  const l = live = { e, id: e.id, entry: e.entry, kind: kindOf(e), files: filesOf(e), halt: null, time: 0, frame: 0, over: false, picture: 0, values: '', subfolders: wanted.draft.slideshow?.subfolders };
  const box = vp();
  box.innerHTML = badges();
  if (e.kind === 'video') {
    const v = l.el = document.createElement('video');
    v.muted = true; v.loop = true; v.playsInline = true; v.preload = 'auto'; v.src = libUrl(e);
    v.onerror = () => fail(l, 'film', t('lib.noVideo'));
    v.onloadedmetadata = update;
    box.prepend(v);
  } else if (e.kind === 'shader') {
    const c = l.el = document.createElement('canvas');
    c.addEventListener('webglcontextlost', () => lost(l));
    box.prepend(c);
    shaderView(c, e).then(async view => {
      if (l.over) return view.free();
      l.view = view;
      await loadShader(l);
      if (!l.over) go(l);
    }).catch(err => fail(l, 'sparkles', t('lib.noPreview', { msg: err.message })));
  } else if (e.kind === 'image') {
    const i = l.el = document.createElement('img');
    i.alt = ''; i.draggable = false; i.onload = update;
    i.onerror = () => fail(l, 'image', t('lib.noImage'));
    box.prepend(i);
    if (e.slideshow) pictures(e, l.subfolders).then(p => { l.pictures = p; if (!l.over) { p.files.length ? showPicture(l.picture) : fail(l, 'images', t('slides.none')); } }).catch(err => fail(l, 'images', err.message));
    else i.src = libUrl(e);
  } else if (!awake()) {
    // Nothing can hold a page still from outside, so it is taken away.
    box.innerHTML = message('pause', t('lib.resting')) + badges();
  } else {
    update();
    const f = l.el = document.createElement('iframe'), size = pageSize();
    // Tells frames.js how many pixels there are for one of the page.
    f.name = `nouwall-preview ${(size.scale * devicePixelRatio).toFixed(3)}`;
    // Opaque origin: a wallpaper page must not reach window.ipc of the settings UI.
    f.setAttribute('sandbox', 'allow-scripts');
    f.setAttribute('referrerpolicy', 'no-referrer');
    f.title = titleOf(e); f.tabIndex = -1;
    f.src = e.remote ? e.entry : libUrl(e);
    box.prepend(f);
  }
  update();
}

/** Answers may come in another order than they were asked for; the last values count. */
async function loadShader(l) {
  const values = l.values = JSON.stringify(wanted.draft.values), old = () => l.over || !l.view || l.values !== values;
  try {
    const src = await shaderSource(l.e, JSON.parse(values));
    if (!old()) await l.view.load(src, old);
  } catch (err) { if (!old()) throw err; }
}
/** Whether this kind of wallpaper moves at all. */
const canMove = l => !quiet.matches && (l.e.kind !== 'image' || wanted.draft.motion.style !== 'none');
/** Whether the page has to draw it again and again. A video or a web page does that by itself. */
const needsFrames = l => awake() && canMove(l) && (l.e.kind === 'image' || !!l.view);
/** Draw what is on the stage: once, or from now on, or no longer. The time of a wallpaper stands still in between. */
function go(l) {
  if (!needsFrames(l)) { l.halt?.(); l.halt = null; return drawFrame(l); }
  if (l.halt) return;
  const began = performance.now() - l.time * 1000;
  l.halt = frames(() => { l.time = (performance.now() - began) / 1000; drawFrame(l); }, Math.min(FPS, ui.state.tier.budget.shader_fps || FPS));
}
function drawFrame(l) {
  if (l.kind !== 'shader') return position(l);
  if (!l.view) return;
  const c = l.el, r = c.getBoundingClientRect(), dpr = Math.min(devicePixelRatio || 1, 2), s = shaderScale(wanted.draft, wanted.monitor);
  const w = Math.max(1, Math.round(r.width * dpr * s)), h = Math.max(1, Math.round(r.height * dpr * s));
  if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
  l.view.draw(w, h, l.time + 4, l.frame++);
}
export function shaderScale(draft, monitor) {
  return draft.display.resolution ? clamp(draft.display.resolution / monitor.height, 0.1, 1) : ui.state.tier.budget.render_scale;
}

/** Put the picture where the desktop would put it. */
function position(l) {
  const { draft, monitor: m } = wanted, el = l.el, k = (vp().clientWidth || 1) / m.width;
  const [w, h] = [el.videoWidth || el.naturalWidth, el.videoHeight || el.naturalHeight];
  if (!w) return;
  const at = d => place(d, w, h, m.width, m.height), r = at(draft.display), moves = l.e.kind === 'image' && canMove(l);
  Object.assign(el.style, { left: r.x * k + 'px', top: r.y * k + 'px', width: r.w * k + 'px', height: r.h * k + 'px' });
  // Shifting a finished picture is cheap; with another size it would be drawn again for every frame.
  const now = moves ? at(moved(draft.motion, draft.display, l.time)) : r;
  el.style.willChange = moves ? 'transform' : '';
  el.style.transform = moves ? `translate(${(now.x - r.x) * k}px, ${(now.y - r.y) * k}px) scale(${now.w / r.w}, ${now.h / r.h})` : '';
}
/** Size of a web page on its monitor, in its own pixels, and how much smaller it is shown here. */
function pageSize() {
  const { draft, monitor: m } = wanted, of = (ui.state.page.monitors[m.index] || {}).scale || 1, w = m.width / of / draft.display.zoom;
  return { w, h: m.height / of / draft.display.zoom, scale: vp().clientWidth / w };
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
  const l = live, rests = l && canMove(l) && !awake();
  if (badge) {
    $('#vpLive').textContent = t(rests ? 'lib.paused' : 'lib.live');
    $('#vpLive').classList.toggle('live', !rests);
  }
  if (!l || !l.el || !l.el.isConnected) return;
  if (e.can_adjust) l.el.style.filter = cssFilter(shownAdjust(e, draft.adjust), box.clientHeight);
  if (l.kind === 'web') {
    const { w, h, scale } = pageSize();
    Object.assign(l.el.style, { left: 0, top: 0, width: w + 'px', height: h + 'px', transform: `scale(${scale})` });
  } else if (l.kind === 'shader') {
    if (l.view && JSON.stringify(draft.values) !== l.values) {
      clearTimeout(l.wait);
      // A slider sends many values; compile when it rests for a moment.
      l.wait = setTimeout(() => loadShader(l).then(() => { if (!l.over) go(l); }).catch(err => fail(l, 'sparkles', t('lib.noPreview', { msg: err.message }))), 120);
    } else go(l);
  } else {
    if (l.kind === 'video') playPart(l);
    go(l);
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
  if (!awake()) v.pause(); else if (v.readyState && v.paused && !quiet.matches) v.play().catch(() => {});
  if (!v.ontimeupdate) v.ontimeupdate = () => { if (l.over) return; if (!v.seeking) inside(); onTime(v.currentTime); };
}
export function seek(s) { if (live && live.kind === 'video' && live.el.readyState) live.el.currentTime = s; }

// ---------- slideshows ----------
const folders = new Map();     // id -> { subfolders, list }
/** Pictures of a slideshow: { files, folder, url }. The app hands out an address for the folder. */
export function pictures(e, subfolders) {
  const old = folders.get(e.id);
  if (old && old.subfolders === subfolders) return old.list;
  const list = call('pictures', { id: e.id, subfolders }).catch(err => { if (folders.get(e.id)?.list === list) folders.delete(e.id); throw err; });
  folders.set(e.id, { subfolders, list });
  return list;
}
const pictureUrl = (p, file) => p.url + file.split('/').map(encodeURIComponent).join('/');
export const shownPicture = () => live?.picture || 0;
export function showPicture(n) {
  if (!live?.pictures) return;
  live.picture = clamp(n, 0, live.pictures.files.length - 1);
  live.el.src = pictureUrl(live.pictures, live.pictures.files[live.picture]);
}

// ---------- when to run ----------
document.addEventListener('visibilitychange', () => { refreshPreview(); pumpThumbs(); });
// The last frame stays, except of a web page.
onAwake(() => { if (live?.kind === 'web') restart(); else refreshPreview(); });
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
let small = { of: null, made: new Map() };
/** Small copy of one picture of a slideshow, null when it cannot be read. Only the ones of the last slideshow are kept. */
export async function smallPicture(p, file) {
  if (small.of !== p) small = { of: p, made: new Map() };
  const { made } = small;
  if (!made.has(file)) made.set(file, await imageThumb(pictureUrl(p, file)).catch(() => null));
  return made.get(file);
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
    const device = await webgpu(), inputs = gpuTextures(device, await channelsOf(e, src));
    const p = await gpuPipeline(device, src, 'rgba8unorm', inputs);
    const tex = device.createTexture({ size: [TW, TH], format: 'rgba8unorm', usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC });
    const out = device.createBuffer({ size: TW * TH * 4, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
    gpuUniforms(device, p, TW, TH, time, 0);
    const enc = gpuPass(device, p, tex.createView());
    enc.copyTextureToBuffer({ texture: tex }, { buffer: out, bytesPerRow: TW * 4 }, [TW, TH]);
    device.queue.submit([enc.finish()]);
    await out.mapAsync(GPUMapMode.READ);
    const px = new Uint8ClampedArray(out.getMappedRange().slice(0));
    out.unmap(); tex.destroy(); out.destroy(); p.buf.destroy(); inputs.free();
    const c = document.createElement('canvas'); c.width = TW; c.height = TH;
    c.getContext('2d').putImageData(new ImageData(px, TW, TH), 0, 0);
    return c.toDataURL('image/jpeg', 0.85);
  }
  if (!thumbGl || thumbGl.isContextLost()) { const c = document.createElement('canvas'); c.width = TW; c.height = TH; thumbGl = c.getContext('webgl2', { preserveDrawingBuffer: true }); }
  const gl = thumbGl, prog = glProgram(gl, src), inputs = glTextures(gl, await channelsOf(e, src));
  glDraw(gl, prog, TW, TH, time, 0, inputs.sizes);
  const url = gl.canvas.toDataURL('image/jpeg', 0.85);
  inputs.free(); gl.deleteProgram(prog.p);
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
