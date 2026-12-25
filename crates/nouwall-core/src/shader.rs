//! Turns wallpaper shaders into HLSL for Direct3D 11 (shader model 5.0).
//!
//! GLSL files use the Shadertoy convention (`void mainImage(out vec4 fragColor,
//! in vec2 fragCoord)` with `iResolution`, `iTime`, `iChannel0`, ...). WGSL files
//! define `fn main_image(frag_coord: vec2<f32>) -> vec4<f32>` and read the same
//! values from `u`, channels from `tex0`/`smp0` and parameters from `p`.
//!
//! naga does the parsing, checking and translation. Compiling the HLSL needs
//! Windows and lives in the app crate.

use std::borrow::Cow;
use std::fmt;

use bytemuck::{Pod, Zeroable};
use naga::back::hlsl;
use naga::valid::{Capabilities, ModuleInfo, ValidationFlags, Validator};
use naga::{Expression, Handle, Module, SampleLevel, ShaderStage};

use crate::tr;

/// Textures a shader can read (`iChannel0` to `iChannel3`): registers t0-t3 and s0-s3.
pub const CHANNELS: usize = 4;

/// Rows of a colour matrix: each output channel is `dot(vec4(rgb, 1), row)`.
pub type ColorMatrix = [[f32; 4]; 3];

pub const COLOR_IDENTITY: ColorMatrix = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

/// Constant buffer b0, the same layout in GLSL (std140), WGSL and HLSL.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Uniforms {
    pub resolution: [f32; 3],
    pub time: f32,
    pub mouse: [f32; 4],
    pub time_delta: f32,
    pub frame: i32,
    pub frame_rate: f32,
    pub pad: f32,
    pub date: [f32; 4],
    pub channel_time: [f32; 4],
    /// Width, height and depth of each channel; the fourth value is unused.
    pub channel_resolution: [[f32; 4]; CHANNELS],
    /// Applied to the finished colour.
    pub color: ColorMatrix,
}

impl Uniforms {
    pub fn bytes(&self) -> &[u8] {
        bytemuck::bytes_of(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Glsl,
    Wgsl,
}

impl Language {
    pub fn from_path(path: &std::path::Path) -> Language {
        match path.extension().and_then(|e| e.to_str()) {
            Some(e) if e.eq_ignore_ascii_case("wgsl") => Language::Wgsl,
            _ => Language::Glsl,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    Float,
    Int,
    Vec2,
    Vec3,
    Vec4,
}

/// A value the user can change. In GLSL it is a global with this name, in WGSL
/// a member of `p`. Each one takes a 16-byte slot of constant buffer b1, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub kind: ParamKind,
}

/// What a shader actually reads. Decides when a new frame is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reads {
    /// Time, frame counter or frame rate.
    pub time: bool,
    pub date: bool,
    pub mouse: bool,
    pub channels: [bool; CHANNELS],
    pub params: bool,
}

impl Reads {
    /// The picture changes by itself, without any input.
    pub fn animated(&self) -> bool {
        self.time || self.date
    }
}

/// How to work around limits of the HLSL compiler, tried in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variant {
    /// Count iterations so the compiler does not try to prove that a loop ends.
    pub bound_loops: bool,
    /// Sample textures at full size: automatic mip levels are not allowed in
    /// loops the compiler cannot unroll.
    pub top_mip: bool,
}

pub const VARIANTS: [Variant; 4] = [
    Variant { bound_loops: false, top_mip: false },
    Variant { bound_loops: true, top_mip: false },
    Variant { bound_loops: false, top_mip: true },
    Variant { bound_loops: true, top_mip: true },
];

/// A problem in the shader, with the place in the user's own file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShaderError {
    pub message: String,
    /// 1-based line in the wallpaper file.
    pub line: Option<u32>,
    /// The line itself with a marker below the problem.
    pub snippet: Option<String>,
}

impl ShaderError {
    fn plain(message: impl Into<String>) -> Self {
        Self { message: message.into(), line: None, snippet: None }
    }
}

impl fmt::Display for ShaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(line) = self.line {
            write!(f, "{}: ", tr!("line {line}", "baris {line}"))?;
        }
        f.write_str(&self.message)?;
        if let Some(s) = &self.snippet {
            write!(f, "\n{s}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ShaderError {}

/// A checked shader, ready to be written as HLSL.
pub struct Program {
    module: Module,
    info: ModuleInfo,
    reads: Reads,
}

const GLSL_UNIFORMS: &str = "#version 450
layout(std140, set = 0, binding = 0) uniform NouwallUniforms {
    vec3 iResolution;
    float iTime;
    vec4 iMouse;
    float iTimeDelta;
    int iFrame;
    float iFrameRate;
    float nouwall_pad;
    vec4 iDate;
    vec4 iChannelTime;
    vec4 iChannelResolution[4];
    vec4 nouwall_color[3];
};
layout(location = 0) out vec4 nouwall_frag_color;
";

/// After the declarations: `texture2D` is also the name of a type.
const GLSL_MACROS: &str = "#define iSampleRate 44100.0
#define texture2D texture
#define texture2DLod textureLod
";

const GLSL_EPILOGUE: &str = "
void main() {
    vec2 nouwall_coord = vec2(gl_FragCoord.x, iResolution.y - gl_FragCoord.y);
    vec4 nouwall_c = vec4(0.0, 0.0, 0.0, 1.0);
    mainImage(nouwall_c, nouwall_coord);
    vec4 nouwall_o = vec4(nouwall_c.rgb, 1.0);
    nouwall_frag_color = vec4(dot(nouwall_o, nouwall_color[0]), dot(nouwall_o, nouwall_color[1]), dot(nouwall_o, nouwall_color[2]), 1.0);
}
";

const WGSL_UNIFORMS: &str = "struct NouwallUniforms {
    resolution: vec3<f32>,
    time: f32,
    mouse: vec4<f32>,
    time_delta: f32,
    frame: i32,
    frame_rate: f32,
    _pad: f32,
    date: vec4<f32>,
    channel_time: vec4<f32>,
    channel_resolution: array<vec4<f32>, 4>,
    nouwall_color: array<vec4<f32>, 3>,
};
@group(0) @binding(0) var<uniform> u: NouwallUniforms;
";

const WGSL_EPILOGUE: &str = "
@fragment
fn nouwall_fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = vec4<f32>(main_image(vec2<f32>(pos.x, u.resolution.y - pos.y)).rgb, 1.0);
    return vec4<f32>(dot(c, u.nouwall_color[0]), dot(c, u.nouwall_color[1]), dot(c, u.nouwall_color[2]), 1.0);
}
";

const PARAMS_BINDING: u32 = 1;
const TEXTURES: u32 = 2;
const SAMPLERS: u32 = TEXTURES + CHANNELS as u32;

fn glsl_prelude(params: &[Param]) -> String {
    let mut s = GLSL_UNIFORMS.to_string();
    if !params.is_empty() {
        s += "layout(std140, set = 0, binding = 1) uniform NouwallParams {\n";
        for (i, p) in params.iter().enumerate() {
            let (ty, pads) = match p.kind {
                ParamKind::Float => ("float", 3),
                ParamKind::Int => ("int", 3),
                ParamKind::Vec2 => ("vec2", 2),
                ParamKind::Vec3 => ("vec3", 1),
                ParamKind::Vec4 => ("vec4", 0),
            };
            s += &format!("    {ty} {};\n", p.name);
            for n in 0..pads {
                s += &format!("    float nouwall_pad{i}_{n};\n");
            }
        }
        s += "};\n";
    }
    for c in 0..CHANNELS as u32 {
        s += &format!(
            "layout(set = 0, binding = {}) uniform texture2D nouwall_tex{c};\nlayout(set = 0, binding = {}) uniform sampler nouwall_smp{c};\n#define iChannel{c} sampler2D(nouwall_tex{c}, nouwall_smp{c})\n",
            TEXTURES + c,
            SAMPLERS + c
        );
    }
    s + GLSL_MACROS
}

fn wgsl_prelude(params: &[Param]) -> String {
    let mut s = WGSL_UNIFORMS.to_string();
    if !params.is_empty() {
        s += "struct NouwallParams {\n";
        for p in params {
            let ty = match p.kind {
                ParamKind::Float => "f32",
                ParamKind::Int => "i32",
                ParamKind::Vec2 => "vec2<f32>",
                ParamKind::Vec3 => "vec3<f32>",
                ParamKind::Vec4 => "vec4<f32>",
            };
            s += &format!("    @align(16) {}: {ty},\n", p.name);
        }
        s += "};\n@group(0) @binding(1) var<uniform> p: NouwallParams;\n";
    }
    for c in 0..CHANNELS as u32 {
        s += &format!(
            "@group(0) @binding({}) var tex{c}: texture_2d<f32>;\n@group(0) @binding({}) var smp{c}: sampler;\n",
            TEXTURES + c,
            SAMPLERS + c
        );
    }
    s
}

/// True for names that can be used for a parameter in both languages.
pub fn valid_param_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.contains("__")
        && !name.starts_with("nouwall")
        && !name.starts_with("gl_")
        && name.len() <= 64
}

/// Where the user's code sits inside the text given to naga.
struct Source<'a> {
    full: String,
    user: &'a str,
    user_start: usize,
}

impl<'a> Source<'a> {
    fn new(prelude: String, user: &'a str, epilogue: &str) -> Self {
        let user_start = prelude.len() + 1;
        Self { full: format!("{prelude}\n{user}\n{epilogue}"), user, user_start }
    }

    fn error(&self, message: String, span: Option<std::ops::Range<usize>>) -> ShaderError {
        let place = span.and_then(|r| {
            let start = r.start.checked_sub(self.user_start).filter(|s| *s < self.user.len())?;
            Some((start, r.end.saturating_sub(r.start)))
        });
        let Some((start, len)) = place else { return ShaderError::plain(message) };
        // Byte offsets from naga can point into a multi-byte character.
        let start = (0..=start).rev().find(|i| self.user.is_char_boundary(*i)).unwrap_or(0);
        let before = &self.user[..start];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let text = self.user[line_start..].lines().next().unwrap_or("");
        const MAX: usize = 160;
        let column = self.user[line_start..start].chars().count();
        let snippet = (column < MAX).then(|| {
            let shown: String = text.chars().take(MAX).map(|c| if c.is_control() { ' ' } else { c }).collect();
            let marks = len.clamp(1, shown.chars().count().saturating_sub(column).max(1));
            let number = line.to_string();
            let gap = " ".repeat(number.len());
            format!("{number} | {shown}\n{gap} | {}{}", " ".repeat(column), "^".repeat(marks))
        });
        ShaderError { message, line: Some(line as u32), snippet }
    }
}

fn has_function(module: &Module, name: &str) -> bool {
    module.functions.iter().any(|(_, f)| f.name.as_deref() == Some(name))
}

fn no_entry(lang: Language) -> ShaderError {
    let name = match lang {
        Language::Glsl => "void mainImage(out vec4 fragColor, in vec2 fragCoord)",
        Language::Wgsl => "fn main_image(frag_coord: vec2<f32>) -> vec4<f32>",
    };
    ShaderError::plain(tr!("the shader has no {}", "shader tidak punya {}", name))
}

fn parse(lang: Language, src: &Source) -> Result<Module, ShaderError> {
    match lang {
        Language::Glsl => {
            let options = naga::front::glsl::Options::from(ShaderStage::Fragment);
            naga::front::glsl::Frontend::default().parse(&options, &src.full).map_err(|e| {
                if !src.user.contains("mainImage") {
                    return no_entry(lang);
                }
                match e.errors.first() {
                    Some(e) => src.error(e.kind.to_string(), e.meta.to_range()),
                    None => ShaderError::plain("unknown error"),
                }
            })
        }
        Language::Wgsl => naga::front::wgsl::parse_str(&src.full).map_err(|e| {
            if !src.user.contains("main_image") {
                return no_entry(lang);
            }
            let span = e.labels().next().and_then(|(s, _)| s.to_range());
            src.error(e.message().to_string(), span)
        }),
    }
}

fn check(module: &Module, src: &Source) -> Result<ModuleInfo, ShaderError> {
    Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(module).map_err(|e| {
        let mut message = e.as_inner().to_string();
        let mut cause: &dyn std::error::Error = e.as_inner();
        while let Some(next) = cause.source() {
            message += &format!(": {next}");
            cause = next;
        }
        // The narrowest one is the closest to the mistake.
        let span = e.spans().filter_map(|(s, _)| s.to_range()).min_by_key(|r| r.len());
        src.error(message, span)
    })
}

/// Check a wallpaper shader. Errors point into `source`.
pub fn translate(lang: Language, source: &str, params: &[Param]) -> Result<Program, ShaderError> {
    if let Some(p) = params.iter().find(|p| !valid_param_name(&p.name)) {
        return Err(ShaderError::plain(tr!("\"{}\" cannot be used as a parameter name", "\"{}\" tidak bisa dipakai sebagai nama parameter", p.name)));
    }
    // A byte order mark is not valid shader text, but editors write it.
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let src = match lang {
        Language::Glsl => Source::new(glsl_prelude(params), source, GLSL_EPILOGUE),
        Language::Wgsl => Source::new(wgsl_prelude(params), source, WGSL_EPILOGUE),
    };
    let mut module = parse(lang, &src)?;
    check(&module, &src)?;
    if lang == Language::Glsl && !has_function(&module, "mainImage") {
        return Err(no_entry(lang));
    }
    // What is left afterwards is really used, which is what `reads` needs.
    naga::compact::compact(&mut module, naga::compact::KeepUnused::No);
    let info = check(&module, &src)?;
    let reads = reads(&module);
    Ok(Program { module, info, reads })
}

/// Look up which inputs are left in a compacted module.
fn reads(module: &Module) -> Reads {
    let mut r = Reads::default();
    let bound = |b: u32| module.global_variables.iter().find(|(_, v)| v.binding.is_some_and(|x| x.binding == b)).map(|(h, _)| h);
    r.params = bound(PARAMS_BINDING).is_some();
    for (c, used) in r.channels.iter_mut().enumerate() {
        *used = bound(TEXTURES + c as u32).is_some();
    }
    let Some(uniforms) = bound(0) else { return r };
    let members: Vec<&str> = match &module.types[module.global_variables[uniforms].ty].inner {
        naga::TypeInner::Struct { members, .. } => members.iter().map(|m| m.name.as_deref().unwrap_or("")).collect(),
        _ => Vec::new(),
    };
    let mut read = |name: &str| match name {
        "iTime" | "iTimeDelta" | "iFrame" | "iFrameRate" | "iChannelTime" | "time" | "time_delta" | "frame" | "frame_rate" | "channel_time" => r.time = true,
        "iDate" | "date" => r.date = true,
        "iMouse" | "mouse" => r.mouse = true,
        _ => {}
    };
    let functions = module.functions.iter().map(|(_, f)| f).chain(module.entry_points.iter().map(|e| &e.function));
    for f in functions {
        let is_uniforms = |h: Handle<Expression>| matches!(f.expressions[h], Expression::GlobalVariable(g) if g == uniforms);
        for (_, e) in f.expressions.iter() {
            match *e {
                Expression::AccessIndex { base, index } if is_uniforms(base) => read(members.get(index as usize).copied().unwrap_or("")),
                // The whole block at once.
                Expression::Load { pointer } if is_uniforms(pointer) => members.iter().for_each(|m| read(m)),
                _ => {}
            }
        }
    }
    r
}

/// HLSL text and the name of its entry function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hlsl {
    pub code: String,
    pub entry: String,
}

impl Program {
    pub fn reads(&self) -> Reads {
        self.reads
    }

    /// Write the shader for `ps_5_0`.
    pub fn hlsl(&self, variant: Variant) -> Result<Hlsl, ShaderError> {
        let internal = |e: &dyn fmt::Display| ShaderError::plain(tr!("cannot translate the shader: {e}", "shader tidak bisa diterjemahkan: {e}"));
        let (module, info) = if variant.top_mip {
            let module = with_top_mip(self.module.clone());
            let info = Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&module).map_err(|e| internal(e.as_inner()))?;
            (Cow::Owned(module), Cow::Owned(info))
        } else {
            (Cow::Borrowed(&self.module), Cow::Borrowed(&self.info))
        };
        let mut options = hlsl::Options {
            shader_model: hlsl::ShaderModel::V5_0,
            fake_missing_bindings: false,
            restrict_indexing: true,
            force_loop_bounding: variant.bound_loops,
            ..Default::default()
        };
        let mut bind = |binding: u32, register: u32| {
            let target = hlsl::BindTarget { space: 0, register, ..Default::default() };
            options.binding_map.insert(naga::ResourceBinding { group: 0, binding }, target);
        };
        bind(0, 0);
        bind(PARAMS_BINDING, 1);
        for c in 0..CHANNELS as u32 {
            bind(TEXTURES + c, c);
            bind(SAMPLERS + c, c);
        }
        options.sampler_buffer_binding_map.insert(hlsl::SamplerIndexBufferKey { group: 0 }, hlsl::BindTarget::default());
        let mut code = String::new();
        let pipeline = hlsl::PipelineOptions::default();
        let written = hlsl::Writer::new(&mut code, &options, &pipeline).write(&module, &info, None).map_err(|e| internal(&e))?;
        let entry = match written.entry_point_names.into_iter().next() {
            Some(Ok(name)) => name,
            Some(Err(e)) => return Err(internal(&e)),
            None => return Err(internal(&"no entry point")),
        };
        let code = plain_samplers(&code);
        Ok(Hlsl { code: if variant.top_mip { level_zero(&code) } else { code }, entry })
    }
}

/// Replace automatic mip selection by the full-size level everywhere.
fn with_top_mip(mut module: Module) -> Module {
    let fix = |f: &mut naga::Function| {
        for (_, e) in f.expressions.iter_mut() {
            if let Expression::ImageSample { level, .. } = e {
                if matches!(level, SampleLevel::Auto | SampleLevel::Bias(_)) {
                    *level = SampleLevel::Zero;
                }
            }
        }
    };
    module.functions.iter_mut().for_each(|(_, f)| fix(f));
    module.entry_points.iter_mut().for_each(|e| fix(&mut e.function));
    module
}

/// naga looks samplers up in a Direct3D 12 heap. Shader model 5.0 has neither
/// heaps nor register spaces, so bind each sampler to its own register.
fn plain_samplers(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    for line in code.lines() {
        let heap = ["SamplerState nagaSamplerHeap[", "SamplerComparisonState nagaComparisonSamplerHeap[", "StructuredBuffer<uint> nagaGroup"];
        if heap.iter().any(|h| line.starts_with(h)) {
            continue;
        }
        let sampler = line.strip_prefix("static const SamplerState ").and_then(|rest| {
            let (name, value) = rest.split_once(" = nagaSamplerHeap[")?;
            let register = value.trim_end_matches([']', ';']).rsplit('[').next()?;
            Some(format!("SamplerState {name} : register(s{register});"))
        });
        out.push_str(sampler.as_deref().unwrap_or(line));
        out.push('\n');
    }
    out
}

/// naga writes `SampleLevelZero(s, uv)`, which only exists for comparisons.
/// Make it `SampleLevel(s, uv, 0.0)`, with an offset staying the last argument.
fn level_zero(code: &str) -> String {
    let mut parts = code.split(".SampleLevelZero(");
    let mut out = parts.next().unwrap_or("").to_string();
    for part in parts {
        let (mut depth, mut commas) = (0, 0);
        let end = part.find(|c| {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                ',' if depth == 0 => commas += 1,
                _ => {}
            }
            depth < 0 || commas == 2
        });
        let end = end.unwrap_or(part.len());
        out += ".SampleLevel(";
        out += &part[..end];
        out += ", 0.0";
        out += &part[end..];
    }
    out
}

#[cfg(test)]
mod tests;
