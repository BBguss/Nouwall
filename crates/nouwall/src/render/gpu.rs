//! The Direct3D 11 device behind the wallpapers, and what every renderer needs
//! from it: a surface on a window, textures, and drawing over a whole surface.
//!
//! There is one device per graphics card. It is created when the first
//! wallpaper needs it and released a little after the last one is gone.

use std::cell::{Cell, OnceCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use nouwall_core::memory::VideoMemory;
use nouwall_core::tr;
use windows::core::{Interface, Result, HRESULT};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, HMODULE, HWND, S_FALSE};
use windows::Win32::Graphics::Direct3D::{
    D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

use super::hlsl::{self, Builtin};
use crate::util::from_wide;

/// Format of every surface; the one DWM composes with.
pub const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;

/// How long an unused device stays, so changing wallpapers does not rebuild it.
const KEEP: Duration = Duration::from_secs(5);

fn failed() -> windows::core::Error {
    windows::core::Error::from_hresult(E_FAIL)
}

fn is_loss(code: HRESULT) -> bool {
    [DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_DRIVER_INTERNAL_ERROR].contains(&code)
}

pub struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// Media Foundation uses the same device from its own threads.
    lock: ID3D11Multithread,
    adapter: IDXGIAdapter,
    luid: i64,
    lost: Cell<bool>,
    uploads: Cell<u64>,
    fullscreen: OnceCell<ID3D11VertexShader>,
    pictures: OnceCell<Own>,
    blur: OnceCell<Own>,
    samplers: [OnceCell<ID3D11SamplerState>; 6],
}

/// How a texture is read between and beyond its pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sampler {
    /// Single pixels instead of a smooth mix, for data such as a spectrum.
    pub nearest: bool,
    pub edge: Edge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Edge {
    /// The last pixel goes on.
    #[default]
    Clamp,
    Repeat,
    Mirror,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Bgra8,
    Rgba8,
    /// One byte per pixel, read as red.
    R8,
}

impl PixelFormat {
    fn dxgi(self) -> (DXGI_FORMAT, u32) {
        match self {
            PixelFormat::Bgra8 => (DXGI_FORMAT_B8G8R8A8_UNORM, 4),
            PixelFormat::Rgba8 => (DXGI_FORMAT_R8G8B8A8_UNORM, 4),
            PixelFormat::R8 => (DXGI_FORMAT_R8_UNORM, 1),
        }
    }
}

#[derive(Clone)]
pub struct Texture {
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
    size: (u32, u32),
    format: PixelFormat,
    mips: bool,
}

impl Texture {
    pub fn size(&self) -> (u32, u32) {
        self.size
    }
}

/// One triangle over a whole target.
pub struct Pass<'a> {
    pub shader: &'a ID3D11PixelShader,
    pub constants: [Option<ID3D11Buffer>; 3],
    pub textures: [Option<ID3D11ShaderResourceView>; 4],
    pub samplers: [Option<ID3D11SamplerState>; 4],
}

impl Gpu {
    /// Open the card that drives `display` (`\\.\DISPLAY1`), so frames do not
    /// have to travel between cards. Falls back to the first one.
    fn open(adapter: IDXGIAdapter, luid: i64) -> Result<Rc<Gpu>> {
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
        let create = |flags| {
            let mut device = None;
            // SAFETY: plain creation call; the out pointer lives long enough.
            unsafe {
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    flags,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )
            }?;
            device.ok_or_else(failed)
        };
        // Cards without video support can still draw shaders.
        let device: ID3D11Device = create(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
            .or_else(|_| create(D3D11_CREATE_DEVICE_BGRA_SUPPORT))?;
        let lock: ID3D11Multithread = device.cast()?;
        let context = unsafe {
            let _ = lock.SetMultithreadProtected(true);
            // Frames are never queued (see FrameTimer), so this only has to be
            // large enough for one frame on every monitor.
            device.cast::<IDXGIDevice1>()?.SetMaximumFrameLatency(16)?;
            device.GetImmediateContext()?
        };
        if let Ok(d) = unsafe { adapter.GetDesc() } {
            log::info!("graphics device: {}", from_wide(&d.Description));
        }
        Ok(Rc::new(Gpu {
            device,
            context,
            lock,
            adapter,
            luid,
            lost: Cell::new(false),
            uploads: Cell::new(0),
            fullscreen: OnceCell::new(),
            pictures: OnceCell::new(),
            blur: OnceCell::new(),
            samplers: Default::default(),
        }))
    }

    /// Pictures copied from main memory so far.
    pub fn uploads(&self) -> u64 {
        self.uploads.get()
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    /// True once the device stopped working; everything made with it is useless.
    pub fn is_lost(&self) -> bool {
        self.lost.get()
    }

    /// Notice when an error means that the device is gone.
    pub fn check<T>(&self, result: Result<T>) -> Result<T> {
        if let Err(e) = &result {
            if is_loss(e.code()) || self.removed_reason().is_some() {
                self.lost.set(true);
            }
        }
        result
    }

    fn removed_reason(&self) -> Option<HRESULT> {
        unsafe { self.device.GetDeviceRemovedReason() }.err().map(|e| e.code())
    }

    /// Video memory of this process on this card, `None` before Windows 10.
    pub fn memory(&self) -> Option<VideoMemory> {
        let adapter = self.adapter.cast::<IDXGIAdapter3>().ok()?;
        let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        // SAFETY: fills in one structure of this type.
        unsafe { adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok()?;
        Some(VideoMemory { used: info.CurrentUsage, budget: info.Budget })
    }

    /// Release what the driver keeps for later.
    pub fn trim(&self) {
        if let Ok(d) = self.device.cast::<IDXGIDevice3>() {
            // SAFETY: no state is bound between frames, which Trim asks for.
            unsafe {
                self.context.ClearState();
                d.Trim();
            }
        }
    }

    /// Whether the card runs shaders of version 5, which all of ours are.
    fn runs_shaders(&self) -> bool {
        unsafe { self.device.GetFeatureLevel() }.0 >= D3D_FEATURE_LEVEL_11_0.0
    }

    pub fn pixel_shader(&self, code: &[u8]) -> std::result::Result<ID3D11PixelShader, String> {
        if !self.runs_shaders() {
            return Err(tr!("this graphics card has no Direct3D 11 support for shaders", "kartu grafis ini tidak mendukung shader Direct3D 11"));
        }
        let mut shader = None;
        self.check(unsafe { self.device.CreatePixelShader(code, None, Some(&mut shader)) }).map_err(|e| e.to_string())?;
        shader.ok_or_else(|| failed().to_string())
    }

    /// A buffer for shader constants; `size` is a multiple of 16.
    pub fn constants(&self, size: usize) -> Result<ID3D11Buffer> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut buffer = None;
        self.check(unsafe { self.device.CreateBuffer(&desc, None, Some(&mut buffer)) })?;
        buffer.ok_or_else(failed)
    }

    /// Fill a buffer made by `constants`; `bytes` must be exactly its size.
    pub fn write(&self, buffer: &ID3D11Buffer, bytes: &[u8]) {
        let mut desc = D3D11_BUFFER_DESC::default();
        unsafe { buffer.GetDesc(&mut desc) };
        assert_eq!(desc.ByteWidth as usize, bytes.len());
        // SAFETY: the size was just checked.
        unsafe { self.context.UpdateSubresource(buffer, 0, None, bytes.as_ptr().cast(), 0, 0) };
    }

    /// A texture that shaders can read. `mips` keeps it calm when it is shown
    /// much smaller than it is.
    pub fn texture(&self, size: (u32, u32), format: PixelFormat, mips: bool) -> Result<Texture> {
        self.new_texture(size, format, mips, if mips { D3D11_BIND_RENDER_TARGET.0 } else { 0 })
    }

    fn new_texture(&self, size: (u32, u32), format: PixelFormat, mips: bool, target: i32) -> Result<Texture> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: if mips { 0 } else { 1 },
            ArraySize: 1,
            Format: format.dxgi().0,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | target) as u32,
            MiscFlags: if mips { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 },
            ..Default::default()
        };
        let (mut texture, mut view) = (None, None);
        self.check(unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) })?;
        let texture: ID3D11Texture2D = texture.ok_or_else(failed)?;
        self.check(unsafe { self.device.CreateShaderResourceView(&texture, None, Some(&mut view)) })?;
        Ok(Texture { texture, view: view.ok_or_else(failed)?, size, format, mips })
    }

    /// Replace all pixels; rows are `pitch` bytes apart.
    pub fn upload(&self, t: &Texture, pixels: &[u8], pitch: u32) -> Result<()> {
        let row = u64::from(t.size.0) * u64::from(t.format.dxgi().1);
        let needed = u64::from(pitch) * u64::from(t.size.1.saturating_sub(1)) + row;
        if u64::from(pitch) < row || (pixels.len() as u64) < needed {
            return Err(E_INVALIDARG.into());
        }
        self.uploads.set(self.uploads.get() + 1);
        // SAFETY: the slice covers every row that is read.
        unsafe {
            self.context.UpdateSubresource(&t.texture, 0, None, pixels.as_ptr().cast(), pitch, 0);
            if t.mips {
                self.context.GenerateMips(&t.view);
            }
        }
        Ok(())
    }

    pub fn sampler(&self, kind: Sampler) -> Result<ID3D11SamplerState> {
        let slot = &self.samplers[kind.edge as usize * 2 + usize::from(kind.nearest)];
        if let Some(s) = slot.get() {
            return Ok(s.clone());
        }
        let edge = match kind.edge {
            Edge::Clamp => D3D11_TEXTURE_ADDRESS_CLAMP,
            Edge::Repeat => D3D11_TEXTURE_ADDRESS_WRAP,
            Edge::Mirror => D3D11_TEXTURE_ADDRESS_MIRROR,
        };
        let desc = D3D11_SAMPLER_DESC {
            Filter: if kind.nearest { D3D11_FILTER_MIN_MAG_MIP_POINT } else { D3D11_FILTER_MIN_MAG_MIP_LINEAR },
            AddressU: edge,
            AddressV: edge,
            AddressW: edge,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let mut state = None;
        self.check(unsafe { self.device.CreateSamplerState(&desc, Some(&mut state)) })?;
        let state: ID3D11SamplerState = state.ok_or_else(failed)?;
        Ok(slot.get_or_init(|| state).clone())
    }

    fn vertex_shader(&self) -> std::result::Result<&ID3D11VertexShader, String> {
        if let Some(v) = self.fullscreen.get() {
            return Ok(v);
        }
        let code = hlsl::builtin(Builtin::Fullscreen)?;
        let mut shader = None;
        self.check(unsafe { self.device.CreateVertexShader(&code, None, Some(&mut shader)) }).map_err(|e| e.to_string())?;
        let shader = shader.ok_or_else(|| failed().to_string())?;
        Ok(self.fullscreen.get_or_init(|| shader))
    }

    /// Draw over a part of `target`, given in pixels as x, y, width, height.
    pub fn draw(&self, target: &ID3D11RenderTargetView, area: [f32; 4], pass: &Pass) -> std::result::Result<(), String> {
        let vertex = self.vertex_shader()?;
        let view = D3D11_VIEWPORT { TopLeftX: area[0], TopLeftY: area[1], Width: area[2], Height: area[3], MinDepth: 0.0, MaxDepth: 1.0 };
        let c = &self.context;
        // SAFETY: plain state calls on live objects. The lock keeps the video
        // engine's threads from changing the state in between.
        unsafe {
            self.lock.Enter();
            c.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.OMSetDepthStencilState(None, 0);
            c.RSSetState(None);
            c.RSSetViewports(Some(&[view]));
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(vertex, None);
            c.PSSetShader(pass.shader, None);
            c.PSSetConstantBuffers(0, Some(&pass.constants));
            c.PSSetShaderResources(0, Some(&pass.textures));
            c.PSSetSamplers(0, Some(&pass.samplers));
            c.Draw(3, 0);
            // Leave nothing bound that keeps a surface or texture alive.
            c.OMSetRenderTargets(None, None);
            c.PSSetShaderResources(0, Some(&[None, None, None, None]));
            self.lock.Leave();
        }
        Ok(())
    }

    /// One of the engine's own pixel shaders with a buffer for its constants.
    fn own(&self, slot: &OnceCell<Own>, which: Builtin, size: usize) -> std::result::Result<Own, String> {
        if slot.get().is_none() {
            if !self.runs_shaders() {
                return Err(tr!(
                    "this graphics card does not support Direct3D 11, which pictures and changed colours need",
                    "kartu grafis ini tidak mendukung Direct3D 11, yang diperlukan untuk gambar dan perubahan warna"
                ));
            }
            let shader = self.pixel_shader(&hlsl::builtin(which)?)?;
            let constants = self.constants(size).map_err(|e| e.to_string())?;
            let _ = slot.set((shader, constants));
        }
        slot.get().cloned().ok_or_else(|| failed().to_string())
    }

    /// Draw a picture over a whole target, or two mixed: `share` is how much of the
    /// second one shows. Each comes with its `Placement::map`; outside a picture it
    /// is black. `adjust` is what `Adjust::uniform` returns.
    pub fn draw_pictures(
        &self,
        target: &Target,
        first: (&Texture, [f32; 4]),
        second: Option<(&Texture, [f32; 4])>,
        share: f32,
        adjust: [f32; 4],
    ) -> std::result::Result<(), String> {
        let (shader, constants) = self.own(&self.pictures, Builtin::Pictures, 64)?;
        let map = second.map_or([0.0; 4], |s| s.1);
        self.write(&constants, bytemuck::cast_slice(&[first.1, map, adjust, [share, 0.0, 0.0, 0.0]]));
        let pass = Pass {
            shader: &shader,
            constants: [Some(constants), None, None],
            textures: [Some(first.0.view.clone()), second.map(|s| s.0.view.clone()), None, None],
            samplers: [Some(self.sampler(Sampler::default()).map_err(|e| e.to_string())?), None, None, None],
        };
        self.draw(&target.view, target.area(), &pass)
    }

    /// One direction of a blur: `taps` from `blur::Plan`, `along` is the way from one
    /// pixel of `from` to the next, as a fraction.
    pub fn blur(&self, target: &Target, from: &Texture, taps: &[[f32; 2]; 7], along: [f32; 2]) -> std::result::Result<(), String> {
        let (shader, constants) = self.own(&self.blur, Builtin::Blur, 128)?;
        let mut values = [[0.0; 4]; 8];
        for (v, [distance, weight]) in values.iter_mut().zip(taps) {
            *v = [*distance, *weight, 0.0, 0.0];
        }
        values[7] = [along[0], along[1], 0.0, 0.0];
        self.write(&constants, bytemuck::cast_slice(&values));
        let pass = Pass {
            shader: &shader,
            constants: [Some(constants), None, None],
            textures: [Some(from.view.clone()), None, None, None],
            samplers: [Some(self.sampler(Sampler::default()).map_err(|e| e.to_string())?), None, None, None],
        };
        self.draw(&target.view, target.area(), &pass)
    }

    /// Make all of it black.
    pub fn clear(&self, target: &Target) {
        self.fill(target, [0; 3]);
    }

    pub fn fill(&self, target: &Target, rgb: [u8; 3]) {
        let [r, g, b] = rgb.map(|c| f32::from(c) / 255.0);
        unsafe { self.context.ClearRenderTargetView(&target.view, &[r, g, b, 1.0]) };
    }

    /// A texture to draw into and read afterwards.
    pub fn canvas(&self, size: (u32, u32)) -> Result<(Texture, Target)> {
        let texture = self.new_texture(size, PixelFormat::Bgra8, false, D3D11_BIND_RENDER_TARGET.0)?;
        let mut view = None;
        self.check(unsafe { self.device.CreateRenderTargetView(&texture.texture, None, Some(&mut view)) })?;
        Ok((texture, Target { view: view.ok_or_else(failed)?, size }))
    }
}

type Own = (ID3D11PixelShader, ID3D11Buffer);

/// Something to draw into.
#[derive(Clone)]
pub struct Target {
    pub view: ID3D11RenderTargetView,
    pub size: (u32, u32),
}

impl Target {
    pub fn area(&self) -> [f32; 4] {
        [0.0, 0.0, self.size.0 as f32, self.size.1 as f32]
    }
}

impl Texture {
    pub fn view(&self) -> &ID3D11ShaderResourceView {
        &self.view
    }

    pub fn pixels(&self) -> &ID3D11Texture2D {
        &self.texture
    }
}

/// The devices in use, one per graphics card.
#[derive(Default)]
pub struct GpuPool {
    gpus: Vec<(Rc<Gpu>, Option<Instant>)>,
}

impl GpuPool {
    /// The device of the card that drives `display` (`\\.\DISPLAY1`).
    pub fn get(&mut self, display: &str) -> Result<Rc<Gpu>> {
        let (adapter, luid) = adapter_for(display)?;
        if let Some((gpu, unused)) = self.gpus.iter_mut().find(|(g, _)| g.luid == luid && !g.is_lost()) {
            *unused = None;
            return Ok(gpu.clone());
        }
        let gpu = Gpu::open(adapter, luid)?;
        self.gpus.push((gpu.clone(), None));
        Ok(gpu)
    }

    /// Release devices that nobody used for a while. Returns when to look again.
    pub fn tidy(&mut self, now: Instant) -> Option<Instant> {
        let mut next: Option<Instant> = None;
        self.gpus.retain_mut(|(gpu, unused)| {
            if Rc::strong_count(gpu) > 1 {
                *unused = None;
                return true;
            }
            let until = *unused.get_or_insert(now) + KEEP;
            if now >= until || gpu.is_lost() {
                log::info!("graphics device released");
                return false;
            }
            next = Some(next.map_or(until, |n| n.min(until)));
            true
        });
        next
    }

    /// Look for devices that stopped working without anybody drawing.
    /// Returns whether our own work was the reason.
    pub fn take_lost(&mut self) -> Option<bool> {
        let mut lost = None;
        self.gpus.retain(|(gpu, _)| {
            let reason = gpu.removed_reason();
            if reason.is_none() && !gpu.is_lost() {
                return true;
            }
            gpu.lost.set(true);
            log::error!("graphics device lost: {}", reason.map_or_else(|| "unknown reason".to_string(), |r| r.message()));
            lost = Some(lost == Some(true) || reason == Some(DXGI_ERROR_DEVICE_HUNG));
            false
        });
        lost
    }

    pub fn iter(&self) -> impl Iterator<Item = &Rc<Gpu>> {
        self.gpus.iter().map(|(g, _)| g)
    }
}

fn adapter_for(display: &str) -> Result<(IDXGIAdapter, i64)> {
    // SAFETY: enumeration calls without raw pointers.
    unsafe {
        // A factory keeps the list it was created with, so make a new one.
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut first = None;
        for i in 0.. {
            let Ok(adapter) = factory.EnumAdapters(i) else { break };
            let Ok(desc) = adapter.GetDesc() else { continue };
            let luid = (i64::from(desc.AdapterLuid.HighPart) << 32) | i64::from(desc.AdapterLuid.LowPart);
            for o in 0.. {
                let Ok(output) = adapter.EnumOutputs(o) else { break };
                if output.GetDesc().is_ok_and(|d| from_wide(&d.DeviceName) == display) {
                    return Ok((adapter, luid));
                }
            }
            first.get_or_insert((adapter, luid));
        }
        first.ok_or_else(|| DXGI_ERROR_NOT_FOUND.into())
    }
}

/// The picture of a wallpaper window. DXGI stretches it to the window.
///
/// This is a blt-model swap chain on purpose. DWM may promote a flip-model one
/// that covers a monitor to a hardware overlay plane (independent flip), and on
/// some drivers (Intel Gen9) the taskbar above it blinks out whenever DWM
/// switches planes. A blt-model swap chain is always composed by DWM.
pub struct Surface {
    // Released in this order, see Drop.
    buffer: Option<(ID3D11Texture2D, ID3D11RenderTargetView)>,
    swapchain: Option<IDXGISwapChain1>,
    size: (u32, u32),
    gpu: Rc<Gpu>,
}

impl Surface {
    pub fn new(gpu: &Rc<Gpu>, hwnd: HWND, size: (u32, u32)) -> Result<Self> {
        let size = (size.0.max(1), size.1.max(1));
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0,
            Height: size.1,
            Format: FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 1,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let swapchain = gpu.check(unsafe {
            let factory: IDXGIFactory2 = gpu.adapter.GetParent()?;
            let sc = factory.CreateSwapChainForHwnd(&gpu.device, hwnd, &desc, None, None);
            let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_WINDOW_CHANGES);
            sc
        })?;
        let mut s = Self { buffer: None, swapchain: Some(swapchain), size, gpu: gpu.clone() };
        s.open_buffer()?;
        Ok(s)
    }

    fn swapchain(&self) -> Result<&IDXGISwapChain1> {
        self.swapchain.as_ref().ok_or_else(failed)
    }

    /// With DISCARD there is one buffer that stays the same until a resize.
    fn open_buffer(&mut self) -> Result<()> {
        let gpu = &self.gpu;
        let texture: ID3D11Texture2D = gpu.check(unsafe { self.swapchain()?.GetBuffer(0) })?;
        let mut view = None;
        gpu.check(unsafe { gpu.device.CreateRenderTargetView(&texture, None, Some(&mut view)) })?;
        self.buffer = Some((texture, view.ok_or_else(failed)?));
        Ok(())
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn resize(&mut self, size: (u32, u32)) -> Result<()> {
        let size = (size.0.max(1), size.1.max(1));
        if size == self.size && self.buffer.is_some() {
            return Ok(());
        }
        self.buffer = None;
        let resized = unsafe { self.swapchain()?.ResizeBuffers(0, size.0, size.1, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)) };
        if self.gpu.check(resized).is_ok() {
            self.size = size;
        }
        self.open_buffer()
    }

    pub fn texture(&self) -> Result<&ID3D11Texture2D> {
        self.buffer.as_ref().map(|b| &b.0).ok_or_else(failed)
    }

    pub fn view(&self) -> Result<&ID3D11RenderTargetView> {
        self.buffer.as_ref().map(|b| &b.1).ok_or_else(failed)
    }

    pub fn target(&self) -> Result<Target> {
        Ok(Target { view: self.view()?.clone(), size: self.size })
    }


    /// Hand the picture to DWM. Does not wait: DWM composes these windows at its
    /// own pace anyway.
    pub fn present(&self) -> Result<()> {
        self.gpu.check(unsafe { self.swapchain()?.Present(0, DXGI_PRESENT(0)).ok() })
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.buffer = None;
        self.swapchain = None;
        // Direct3D frees objects late; the window may be destroyed right after.
        unsafe {
            self.gpu.context.ClearState();
            self.gpu.context.Flush();
        }
    }
}

pub enum Finished {
    NotYet,
    /// Time the GPU needed, when it could be measured.
    Yes(Option<Duration>),
}

/// Measures one frame at a time on the GPU and tells when it is done, so the
/// app thread never has to wait for the GPU.
pub struct FrameTimer {
    period: ID3D11Query,
    start: ID3D11Query,
    end: ID3D11Query,
    running: bool,
}

impl FrameTimer {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let query = |kind| {
            let desc = D3D11_QUERY_DESC { Query: kind, MiscFlags: 0 };
            let mut q = None;
            gpu.check(unsafe { gpu.device.CreateQuery(&desc, Some(&mut q)) })?;
            q.ok_or_else(failed)
        };
        Ok(Self {
            period: query(D3D11_QUERY_TIMESTAMP_DISJOINT)?,
            start: query(D3D11_QUERY_TIMESTAMP)?,
            end: query(D3D11_QUERY_TIMESTAMP)?,
            running: false,
        })
    }

    pub fn begin(&mut self, gpu: &Gpu) {
        unsafe {
            gpu.context.Begin(&self.period);
            gpu.context.End(&self.start);
        }
    }

    pub fn end(&mut self, gpu: &Gpu) {
        unsafe {
            gpu.context.End(&self.end);
            gpu.context.End(&self.period);
        }
        self.running = true;
    }

    pub fn finished(&mut self, gpu: &Gpu) -> Finished {
        if !self.running {
            return Finished::Yes(None);
        }
        let period = match read::<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>(gpu, &self.period) {
            Ok(None) => return Finished::NotYet,
            Ok(Some(p)) => p,
            Err(_) => {
                self.running = false;
                return Finished::Yes(None);
            }
        };
        self.running = false;
        let ticks = match (read::<u64>(gpu, &self.start), read::<u64>(gpu, &self.end)) {
            (Ok(Some(a)), Ok(Some(b))) if !period.Disjoint.as_bool() && period.Frequency > 0 => b.checked_sub(a),
            _ => None,
        };
        Finished::Yes(ticks.map(|t| Duration::from_secs_f64(t as f64 / period.Frequency as f64)))
    }
}

/// The result of a query, or `None` while the GPU is not there yet.
fn read<T: Default>(gpu: &Gpu, query: &ID3D11Query) -> Result<Option<T>> {
    let mut out = T::default();
    // SAFETY: `out` has the size that is passed. The wrapper in the windows crate
    // cannot tell S_FALSE (not ready) from S_OK, so call the method directly.
    let hr = unsafe {
        (Interface::vtable(&gpu.context).GetData)(
            gpu.context.as_raw(),
            query.as_raw(),
            (&raw mut out).cast(),
            std::mem::size_of::<T>() as u32,
            D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
        )
    };
    if hr == S_FALSE {
        return Ok(None);
    }
    gpu.check(hr.ok()).map(|()| Some(out))
}
