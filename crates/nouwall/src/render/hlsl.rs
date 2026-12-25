//! Turns shader text into Direct3D bytecode with the compiler that ships with
//! Windows. Compiled shaders are kept on disk, so a wallpaper compiles once.
//!
//! Everything here may take long and runs on a worker thread.

use std::collections::HashSet;
use std::ffi::{c_void, CString};
use std::sync::{Condvar, Mutex, PoisonError};

use nouwall_core::cache::{content_key, DiskCache};
use nouwall_core::shader::{Hlsl, Reads};
use nouwall_core::shader_source::FullShader;
use nouwall_core::tr;
use windows::core::{s, w, HRESULT, PCSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCOMPILE_ENABLE_STRICTNESS;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

use crate::paths;

const PIXEL: &str = "ps_5_0";
const VERTEX: &str = "vs_5_0";

type D3DCompile = unsafe extern "system" fn(
    source: *const c_void,
    size: usize,
    name: PCSTR,
    defines: *const c_void,
    include: *mut c_void,
    entry: PCSTR,
    target: PCSTR,
    flags: u32,
    effect_flags: u32,
    code: *mut Option<ID3DBlob>,
    messages: *mut Option<ID3DBlob>,
) -> HRESULT;

/// The compiler takes several MB, so it is only loaded while it is needed.
struct Compiler {
    library: HMODULE,
    compile: D3DCompile,
}

impl Compiler {
    fn load() -> Result<Self, String> {
        unsafe {
            let library = LoadLibraryExW(w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                .map_err(|e| format!("d3dcompiler_47.dll: {e}"))?;
            match GetProcAddress(library, s!("D3DCompile")) {
                // SAFETY: this is the documented signature of D3DCompile; a blob
                // pointer that may be null has the layout of Option<ID3DBlob>.
                Some(f) => Ok(Self { library, compile: std::mem::transmute::<unsafe extern "system" fn() -> isize, D3DCompile>(f) }),
                None => {
                    let _ = FreeLibrary(library);
                    Err("d3dcompiler_47.dll has no D3DCompile".into())
                }
            }
        }
    }

    fn run(&self, code: &str, entry: &str, target: &str) -> Result<Vec<u8>, String> {
        let entry = CString::new(entry).map_err(|e| e.to_string())?;
        let target = CString::new(target).map_err(|e| e.to_string())?;
        let (mut out, mut messages) = (None, None);
        // SAFETY: every pointer is valid for the call; the blobs are released
        // before the library is.
        let hr = unsafe {
            (self.compile)(
                code.as_ptr().cast(),
                code.len(),
                PCSTR::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                PCSTR(entry.as_ptr().cast()),
                PCSTR(target.as_ptr().cast()),
                D3DCOMPILE_ENABLE_STRICTNESS,
                0,
                &mut out,
                &mut messages,
            )
        };
        match out {
            Some(blob) if hr.is_ok() => Ok(blob_bytes(&blob)),
            _ => {
                let text = messages.map(|m| String::from_utf8_lossy(&blob_bytes(&m)).into_owned()).unwrap_or_default();
                Err(first_error(&text).unwrap_or_else(|| hr.message()))
            }
        }
    }
}

impl Drop for Compiler {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.library);
        }
    }
}

fn blob_bytes(blob: &ID3DBlob) -> Vec<u8> {
    // SAFETY: the blob owns this many bytes for as long as it lives.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize()) }.to_vec()
}

/// The first error without its position, which belongs to generated code.
fn first_error(text: &str) -> Option<String> {
    let line = text.lines().find(|l| l.contains("error"))?;
    let start = line.find("error").unwrap_or(0);
    Some(line[start..].trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string())
}

fn cache() -> DiskCache {
    DiskCache::new(paths::shader_cache_dir(), 64, 8 * 1024 * 1024)
}

static WORKING: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static DONE: Condvar = Condvar::new();

/// Lets one thread compile a shader while others wait for the same one, for
/// instance when it starts on two monitors.
struct Turn(String);

impl Turn {
    fn take(key: &str) -> Self {
        let mut busy = WORKING.lock().unwrap_or_else(PoisonError::into_inner);
        while !busy.get_or_insert_default().insert(key.to_string()) {
            busy = DONE.wait(busy).unwrap_or_else(PoisonError::into_inner);
        }
        Turn(key.to_string())
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some(busy) = WORKING.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            busy.remove(&self.0);
        }
        DONE.notify_all();
    }
}

/// Bytecode from the cache, or from the first candidate that compiles.
fn bytecode(target: &str, candidates: &mut dyn Iterator<Item = Result<Hlsl, String>>) -> Result<(String, Vec<u8>), String> {
    let first = candidates.next().ok_or("nothing to compile")??;
    let key = content_key(&[target.as_bytes(), &D3DCOMPILE_ENABLE_STRICTNESS.to_le_bytes(), first.entry.as_bytes(), first.code.as_bytes()]);
    let _turn = Turn::take(&key);
    let cache = cache();
    if let Some(code) = cache.get(&key).filter(|c| c.starts_with(b"DXBC")) {
        return Ok((key, code));
    }
    let compiler = Compiler::load()?;
    let mut problem = match compiler.run(&first.code, &first.entry, target) {
        Ok(code) => return Ok(keep(&cache, key, code)),
        Err(e) => e,
    };
    log::debug!("shader needs another form: {problem}");
    for next in candidates {
        let next = next?;
        match compiler.run(&next.code, &next.entry, target) {
            Ok(code) => return Ok(keep(&cache, key, code)),
            Err(e) => log::debug!("shader needs another form: {e}"),
        }
    }
    problem.truncate(problem.char_indices().nth(400).map_or(problem.len(), |(i, _)| i));
    Err(problem)
}

fn keep(cache: &DiskCache, key: String, code: Vec<u8>) -> (String, Vec<u8>) {
    if let Err(e) = cache.put(&key, &code) {
        log::warn!("shader cache: {e}");
    }
    (key, code)
}

/// Throw away cached bytecode that the driver does not accept.
pub fn forget(key: &str) {
    cache().remove(key);
}

pub struct Compiled {
    pub key: String,
    pub code: Vec<u8>,
    pub reads: Reads,
}

/// Check and compile a wallpaper shader.
pub fn wallpaper(source: &FullShader) -> Result<Compiled, String> {
    let program = source.compile().map_err(|e| source.explain(&e))?;
    let mut candidates = program.variants().into_iter().map(|v| program.hlsl(v));
    let (key, code) = bytecode(PIXEL, &mut candidates)
        .map_err(|e| tr!("the shader compiler of Windows reports: {e}", "compiler shader Windows melaporkan: {e}"))?;
    Ok(Compiled { key, code, reads: program.reads() })
}

const FULLSCREEN: &str = "
struct Vertex { float4 position : SV_Position; float2 uv : TEXCOORD0; };
Vertex fullscreen(uint i : SV_VertexID) {
    Vertex v;
    v.uv = float2((i << 1) & 2, i & 2);
    v.position = float4(v.uv.x * 2.0 - 1.0, 1.0 - v.uv.y * 2.0, 0.0, 1.0);
    return v;
}";

const PICTURES: &str = "
cbuffer Pictures : register(b0) { float4 map0; float4 map1; float4 adjust; float4 share; };
Texture2D picture0 : register(t0);
Texture2D picture1 : register(t1);
SamplerState between : register(s0);
struct Vertex { float4 position : SV_Position; float2 uv : TEXCOORD0; };
float3 look(Texture2D picture, float4 map, float2 uv) {
    float2 p = map.xy + uv * map.zw;
    float4 c = picture.Sample(between, p);
    float2 inside = step(0.0, p) * step(p, 1.0);
    return c.rgb * c.a * inside.x * inside.y;
}
float4 draw(Vertex v) : SV_Target {
    float3 c = lerp(look(picture0, map0, v.uv), look(picture1, map1, v.uv), share.x);
    if (all(adjust == 1.0)) return float4(c, 1.0);
    c = saturate(c * adjust.x);
    c = saturate((c - 0.5) * adjust.y + 0.5);
    float l = dot(c, float3(0.213, 0.715, 0.072));
    return float4(saturate(l + (c - l) * adjust.z) * adjust.w, 1.0);
}";

const BLUR: &str = "
cbuffer Blur : register(b0) { float4 taps[7]; float4 along; };
Texture2D picture : register(t0);
SamplerState between : register(s0);
struct Vertex { float4 position : SV_Position; float2 uv : TEXCOORD0; };
float4 draw(Vertex v) : SV_Target {
    float3 sum = picture.Sample(between, v.uv).rgb * taps[0].y;
    [unroll] for (int i = 1; i < 7; i++) {
        float2 d = along.xy * taps[i].x;
        sum += (picture.Sample(between, v.uv + d).rgb + picture.Sample(between, v.uv - d).rgb) * taps[i].y;
    }
    return float4(sum, 1.0);
}";

/// The engine's own shaders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    /// One triangle that covers the target.
    Fullscreen,
    /// Two pictures mixed, with colour adjustments, see `Gpu::draw_pictures`.
    Pictures,
    /// One direction of a blur, see `Gpu::blur`.
    Blur,
}

pub fn builtin(which: Builtin) -> Result<Vec<u8>, String> {
    let (code, entry, target) = match which {
        Builtin::Fullscreen => (FULLSCREEN, "fullscreen", VERTEX),
        Builtin::Pictures => (PICTURES, "draw", PIXEL),
        Builtin::Blur => (BLUR, "draw", PIXEL),
    };
    let one = Hlsl { code: code.into(), entry: entry.into() };
    bytecode(target, &mut std::iter::once(Ok(one))).map(|(_, code)| code)
}

#[cfg(test)]
mod tests {
    use nouwall_core::shader_source::assemble;
    use nouwall_core::ShaderLang;

    use super::*;

    mod examples {
        include!("../../../nouwall-core/src/shader/tests/examples.rs");
    }

    #[test]
    fn error_text_has_no_position() {
        let text = "C:\\x\\Shader@0x01(12,5-10): warning X1: a\nC:\\x\\Shader@0x01(13,5): error X3004: undeclared identifier 'q'\n\0";
        assert_eq!(first_error(text).as_deref(), Some("error X3004: undeclared identifier 'q'"));
        assert_eq!(first_error(""), None);
    }

    /// Runs only where Windows and its compiler are available (CI).
    #[test]
    fn generated_code_is_accepted_by_the_compiler() {
        let compiler = Compiler::load().unwrap();
        compiler.run(FULLSCREEN, "fullscreen", VERTEX).unwrap();
        compiler.run(PICTURES, "draw", PIXEL).unwrap();
        compiler.run(BLUR, "draw", PIXEL).unwrap();
        let own = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/shaders")).unwrap();
        let own = own.map(|f| f.unwrap().path()).map(|p| (ShaderLang::from_path(&p), std::fs::read_to_string(p).unwrap()));
        let tests = examples::CONSTRUCTS.iter().map(|(_, s)| *s).chain([examples::TEXTURES, examples::TEXTURE_IN_LOOP]);
        for (lang, source) in own.chain(tests.map(|s| (ShaderLang::Glsl, s.to_string()))) {
            let (params, _) = nouwall_core::params::collect(&source, &[]);
            let program = assemble(lang, &source, &params).compile().unwrap();
            let results = program.variants().map(|v| {
                let h = program.hlsl(v).unwrap();
                compiler.run(&h.code, &h.entry, PIXEL).map(|code| code.len())
            });
            assert!(results.iter().any(Result::is_ok), "{results:?}\n{source}");
        }
    }
}
