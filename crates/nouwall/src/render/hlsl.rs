//! Turns shader text into Direct3D bytecode with the compiler that ships with
//! Windows. Wallpapers go through a process of their own, see `compile`; only the
//! engine's own small shaders are compiled right here.

use std::ffi::{c_void, CString};

use nouwall_core::cache::content_key;
use nouwall_core::child;
use nouwall_core::shader::Hlsl;
use nouwall_core::shader_job::{read_request, to_bytes, Answer, Compiled};
use nouwall_core::shader_source::{with_deep_stack, FullShader};
use nouwall_core::{tr, ShaderError};
use windows::core::{s, w, HRESULT, PCSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCOMPILE_ENABLE_STRICTNESS;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

use super::compile::cache;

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

/// Bytecode of the first candidate that compiles.
fn first_that_works(target: &str, candidates: impl IntoIterator<Item = Result<Hlsl, String>>) -> Result<Vec<u8>, String> {
    let compiler = Compiler::load()?;
    let mut problem = None;
    for candidate in candidates {
        let candidate = candidate?;
        match compiler.run(&candidate.code, &candidate.entry, target) {
            Ok(code) => return Ok(code),
            // The first form is the closest to what the author wrote.
            Err(e) => problem = problem.or(Some(e)),
        }
    }
    let mut problem = problem.unwrap_or_default();
    problem.truncate(problem.char_indices().nth(400).map_or(problem.len(), |(i, _)| i));
    Err(problem)
}

/// Check and compile a wallpaper shader.
fn wallpaper(source: &FullShader) -> Answer {
    let program = source.compile()?;
    let code = first_that_works(PIXEL, program.variants().into_iter().map(|v| program.hlsl(v))).map_err(|e| {
        vec![ShaderError::whole(tr!("the shader compiler of Windows reports: {e}", "compiler shader Windows melaporkan: {e}"))]
    })?;
    Ok(Compiled { code, reads: program.reads() })
}

/// The process that `compile` starts: one shader from stdin, the answer to stdout.
pub fn serve() -> i32 {
    let Some(source) = child::receive(&mut std::io::stdin()).ok().and_then(|b| read_request(&b)) else { return 1 };
    let answer = with_deep_stack(|| wallpaper(&source)).unwrap_or_else(|e| Err(vec![ShaderError::whole(e)]));
    i32::from(child::send(&mut std::io::stdout(), &to_bytes(&answer)).is_err())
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
    let key = content_key(&[target.as_bytes(), &D3DCOMPILE_ENABLE_STRICTNESS.to_le_bytes(), entry.as_bytes(), code.as_bytes()]);
    if let Some(code) = cache().get(&key).filter(|c| c.starts_with(b"DXBC")) {
        return Ok(code);
    }
    let code = first_that_works(target, [Ok(Hlsl { code: code.into(), entry: entry.into() })])?;
    let _ = cache().put(&key, &code).inspect_err(|e| log::warn!("shader cache: {e}"));
    Ok(code)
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
