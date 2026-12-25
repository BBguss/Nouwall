//! Turns the shader a wallpaper author wrote into a complete fragment shader,
//! and checks it without a GPU so mistakes come back as line and message.
//!
//! Bind group 0 holds the Shadertoy values that change every frame. Bind group 1
//! holds everything else: colour adjustments and audio levels (binding 0),
//! parameters (1), channel textures (2..=5) and their samplers (6..=9).

use std::path::Path;

use naga::front::{glsl, wgsl};
use naga::valid::{ModuleInfo, ValidationError};
use naga::{Module, WithSpan};
use serde::{Deserialize, Serialize};

use crate::params::{self, Param, Values};
use crate::shader::{self, Program};
use crate::shader_limits;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShaderLang {
    Glsl,
    Wgsl,
}

/// One problem in a shader, at a position in the author's file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShaderError {
    /// 1-based; 0 when the position is unknown.
    pub line: u32,
    pub column: u32,
    pub message: String,
}

impl ShaderError {
    /// About the whole shader.
    pub fn whole(message: impl Into<String>) -> Self {
        Self { line: 0, column: 0, message: message.into() }
    }
}

impl std::fmt::Display for ShaderError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.line == 0 {
            f.write_str(&self.message)
        } else {
            write!(f, "{}:{}: {}", self.line, self.column, self.message)
        }
    }
}

/// `Extras::adjust` that leaves the colours as they are.
pub const NO_ADJUST: [f32; 4] = [1.0; 4];

/// Layout of the uniform block in bind group 1, binding 0.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Extras {
    /// Brightness, contrast, saturation, and 1 - dim.
    pub adjust: [f32; 4],
    /// Bass, mid, treble and overall level, `0..=1`.
    pub audio: [f32; 4],
    /// Width, height and 1 for each channel; zero when unused.
    pub channel_resolution: [[f32; 4]; 4],
}

impl Extras {
    pub const SIZE: usize = std::mem::size_of::<Self>();

    pub fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(self)
    }
}

/// Layout of the uniform block in bind group 0: the values of one frame.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct FrameUniforms {
    pub resolution: [f32; 3],
    pub time: f32,
    pub mouse: [f32; 4],
    pub time_delta: f32,
    pub frame: i32,
    pub frame_rate: f32,
    pub pad: f32,
    pub date: [f32; 4],
}

impl FrameUniforms {
    pub fn as_bytes(&self) -> &[u8] {
        bytemuck::bytes_of(self)
    }
}

const GLSL_PRELUDE: &str = "#version 450
layout(std140, set = 0, binding = 0) uniform NouwallUniforms {
    vec3 iResolution;
    float iTime;
    vec4 iMouse;
    float iTimeDelta;
    int iFrame;
    float iFrameRate;
    float nouwall_pad;
    vec4 iDate;
};
layout(std140, set = 1, binding = 0) uniform NouwallExtras {
    vec4 nouwall_adjust;
    vec4 iAudio;
    vec3 iChannelResolution[4];
};
layout(set = 1, binding = 2) uniform texture2D nouwall_tex0;
layout(set = 1, binding = 3) uniform texture2D nouwall_tex1;
layout(set = 1, binding = 4) uniform texture2D nouwall_tex2;
layout(set = 1, binding = 5) uniform texture2D nouwall_tex3;
layout(set = 1, binding = 6) uniform sampler nouwall_smp0;
layout(set = 1, binding = 7) uniform sampler nouwall_smp1;
layout(set = 1, binding = 8) uniform sampler nouwall_smp2;
layout(set = 1, binding = 9) uniform sampler nouwall_smp3;
layout(location = 0) out vec4 nouwall_frag_color;
#define iChannel0 sampler2D(nouwall_tex0, nouwall_smp0)
#define iChannel1 sampler2D(nouwall_tex1, nouwall_smp1)
#define iChannel2 sampler2D(nouwall_tex2, nouwall_smp2)
#define iChannel3 sampler2D(nouwall_tex3, nouwall_smp3)
#define iChannelTime float[4](iTime, iTime, iTime, iTime)
#define iSampleRate 44100.0
#define texture2D texture
#define texture2DLod textureLod
";

const GLSL_EPILOGUE: &str = "
vec3 nouwall_adjusted(vec3 c) {
    c = clamp(c, 0.0, 1.0);
    if (nouwall_adjust != vec4(1.0)) {
        c = clamp(c * nouwall_adjust.x, 0.0, 1.0);
        c = clamp((c - 0.5) * nouwall_adjust.y + 0.5, 0.0, 1.0);
        float l = dot(c, vec3(0.213, 0.715, 0.072));
        c = clamp(vec3(l) + (c - vec3(l)) * nouwall_adjust.z, 0.0, 1.0) * nouwall_adjust.w;
    }
    return c;
}
void main() {
    vec2 nouwall_coord = vec2(gl_FragCoord.x, iResolution.y - gl_FragCoord.y);
    vec4 nouwall_c = vec4(0.0, 0.0, 0.0, 1.0);
    mainImage(nouwall_c, nouwall_coord);
    nouwall_frag_color = vec4(nouwall_adjusted(nouwall_c.rgb), 1.0);
}
";

const WGSL_PRELUDE: &str = "
struct NouwallUniforms {
    resolution: vec3<f32>,
    time: f32,
    mouse: vec4<f32>,
    time_delta: f32,
    frame: i32,
    frame_rate: f32,
    _pad: f32,
    date: vec4<f32>,
};
struct NouwallExtras {
    adjust: vec4<f32>,
    audio: vec4<f32>,
    channel_resolution: array<vec4<f32>, 4>,
};
@group(0) @binding(0) var<uniform> u: NouwallUniforms;
@group(1) @binding(0) var<uniform> nouwall: NouwallExtras;
@group(1) @binding(2) var channel0: texture_2d<f32>;
@group(1) @binding(3) var channel1: texture_2d<f32>;
@group(1) @binding(4) var channel2: texture_2d<f32>;
@group(1) @binding(5) var channel3: texture_2d<f32>;
@group(1) @binding(6) var channel0_sampler: sampler;
@group(1) @binding(7) var channel1_sampler: sampler;
@group(1) @binding(8) var channel2_sampler: sampler;
@group(1) @binding(9) var channel3_sampler: sampler;
";

const WGSL_EPILOGUE: &str = "
@fragment
fn nouwall_fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let a = nouwall.adjust;
    let raw = main_image(vec2<f32>(pos.x, u.resolution.y - pos.y)).rgb;
    let zero = vec3<f32>(0.0);
    let one = vec3<f32>(1.0);
    var c = clamp(raw, zero, one);
    if (any(a != vec4<f32>(1.0))) {
        c = clamp(c * a.x, zero, one);
        c = clamp((c - 0.5) * a.y + 0.5, zero, one);
        let l = vec3<f32>(dot(c, vec3<f32>(0.213, 0.715, 0.072)));
        c = clamp(l + (c - l) * a.z, zero, one) * a.w;
    }
    return vec4<f32>(c, 1.0);
}
";

impl ShaderLang {
    /// Everything that is not `.wgsl` is read as GLSL.
    pub fn from_path(path: &Path) -> Self {
        match path.extension().and_then(|e| e.to_str()) {
            Some(e) if e.eq_ignore_ascii_case("wgsl") => ShaderLang::Wgsl,
            _ => ShaderLang::Glsl,
        }
    }

    pub fn entry_point(self) -> &'static str {
        match self {
            ShaderLang::Glsl => "main",
            ShaderLang::Wgsl => "nouwall_fs",
        }
    }
}

/// A complete fragment shader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FullShader {
    pub lang: ShaderLang,
    pub code: String,
    /// Lines in front of the author's first line.
    offset: u32,
    /// Lines in the author's file.
    lines: u32,
}

/// Wrap the author's `source` with the uniforms it can use.
pub fn assemble(lang: ShaderLang, source: &str, params: &[Param]) -> FullShader {
    let (prelude, epilogue) = match lang {
        ShaderLang::Glsl => (GLSL_PRELUDE, GLSL_EPILOGUE),
        ShaderLang::Wgsl => (WGSL_PRELUDE, WGSL_EPILOGUE),
    };
    let head = format!("{prelude}{}", params::declaration(params, lang));
    let mut body = String::with_capacity(source.len());
    for line in source.trim_start_matches('\u{feff}').lines() {
        // The prelude has the one #version line a shader may have.
        if !(lang == ShaderLang::Glsl && line.trim_start().starts_with("#version")) {
            body.push_str(line);
        }
        body.push('\n');
    }
    FullShader { lang, offset: head.matches('\n').count() as u32, lines: body.matches('\n').count() as u32, code: format!("{head}{body}{epilogue}") }
}

/// The author's `source` with its parameters as constants and silent audio
/// levels, for a renderer that only offers the Shadertoy values: the preview in
/// the settings window.
pub fn standalone(lang: ShaderLang, source: &str, params: &[Param], values: &Values) -> String {
    let mut head = params::constants(params, values, lang);
    if reads_audio_levels(source) {
        head += match lang {
            ShaderLang::Glsl => "const vec4 iAudio = vec4(0.0);\n",
            ShaderLang::Wgsl => "struct NouwallExtras { audio: vec4<f32> };\nconst nouwall = NouwallExtras(vec4<f32>(0.0));\n",
        };
    }
    let source = source.trim_start_matches('\u{feff}');
    let version = |l: &&str| lang == ShaderLang::Glsl && l.trim_start().starts_with("#version");
    source.lines().filter(|l| !version(l)).fold(head, |code, l| code + l + "\n")
}

/// Whether the shader reads the audio levels (`iAudio` or `nouwall.audio`).
/// Comments do not count.
pub fn reads_audio_levels(source: &str) -> bool {
    let mut in_block = false;
    for line in source.lines() {
        let mut rest = line;
        let mut code = String::new();
        while !rest.is_empty() {
            if in_block {
                let Some(end) = rest.find("*/") else { break };
                in_block = false;
                rest = &rest[end + 2..];
                continue;
            }
            let line_comment = rest.find("//").unwrap_or(rest.len());
            match rest.find("/*").filter(|b| *b < line_comment) {
                Some(b) => {
                    code.push_str(&rest[..b]);
                    in_block = true;
                    rest = &rest[b + 2..];
                }
                None => {
                    code.push_str(&rest[..line_comment]);
                    break;
                }
            }
        }
        if code.contains("iAudio") || code.contains("nouwall.audio") {
            return true;
        }
    }
    false
}

/// Run `work` where there is room for a shader with everything inside each other:
/// compilers call themselves for every level. Waits for the end.
pub fn with_deep_stack<T: Send>(work: impl FnOnce() -> T + Send) -> Result<T, String> {
    const STACK: usize = 64 << 20;
    std::thread::scope(|s| {
        let thread = std::thread::Builder::new().name("shader".into()).stack_size(STACK).spawn_scoped(s, work);
        thread.map_err(|e| e.to_string())?.join().map_err(|_| crate::tr!("the shader compiler stopped", "compiler shader berhenti"))
    })
}

impl FullShader {
    fn error(&self, at: Option<naga::SourceLocation>, message: String) -> ShaderError {
        let message = message.trim().to_string();
        match at {
            Some(l) if l.line_number > self.offset && l.line_number <= self.offset + self.lines => {
                ShaderError { line: l.line_number - self.offset, column: l.line_position, message }
            }
            _ => ShaderError { line: 0, column: 0, message },
        }
    }

    fn invalid(&self, e: &WithSpan<ValidationError>) -> ShaderError {
        let mut message = e.as_inner().to_string();
        let mut source = std::error::Error::source(e.as_inner());
        while let Some(s) = source {
            message = format!("{message}: {s}");
            source = s.source();
        }
        // The shortest one is closest to the mistake.
        let span = e.spans().map(|(s, _)| *s).filter(naga::Span::is_defined).min_by_key(|s| s.to_range().map_or(0, |r| r.len()));
        self.error(span.map(|s| s.location(&self.code)), message)
    }

    fn parse(&self) -> Result<Module, Vec<ShaderError>> {
        let missing = match self.lang {
            ShaderLang::Glsl if !self.code.contains("void mainImage") => Some("void mainImage(out vec4 fragColor, in vec2 fragCoord)"),
            ShaderLang::Wgsl if !self.code.contains("fn main_image") => Some("fn main_image(frag_coord: vec2<f32>) -> vec4<f32>"),
            _ => None,
        };
        if let Some(signature) = missing {
            return Err(vec![self.error(None, crate::tr!("the function {} is missing", "fungsi {} tidak ada", signature))]);
        }
        match self.lang {
            ShaderLang::Glsl => glsl::Frontend::default()
                .parse(&glsl::Options::from(naga::ShaderStage::Fragment), &self.code)
                .map_err(|e| {
                    let one = |e: &glsl::Error| {
                        let at = e.meta.is_defined().then(|| e.meta.location(&self.code));
                        self.error(at, e.kind.to_string())
                    };
                    e.errors.iter().map(one).collect::<Vec<_>>()
                }),
            ShaderLang::Wgsl => {
                wgsl::parse_str(&self.code).map_err(|e| vec![self.error(e.location(&self.code), e.message().to_string())])
            }
        }
    }

    pub(crate) fn validate(&self, module: &Module) -> Result<ModuleInfo, Vec<ShaderError>> {
        shader::validator().validate(module).map_err(|e| vec![self.invalid(&e)])
    }

    /// Compile and validate on the CPU, up to the point where the Direct3D
    /// compiler takes over.
    pub fn compile(&self) -> Result<Program, Vec<ShaderError>> {
        let compile = || {
            shader_limits::check(self.lang, &self.code).map_err(|(line, message)| {
                let own = line.checked_sub(self.offset).filter(|l| (1..=self.lines).contains(l));
                vec![ShaderError { line: own.unwrap_or(0), column: 0, message }]
            })?;
            Program::new(self, self.parse()?)
        };
        with_deep_stack(compile).unwrap_or_else(|e| Err(vec![ShaderError::whole(e)]))
    }

    pub fn check(&self) -> Result<(), Vec<ShaderError>> {
        self.compile().map(drop)
    }

    /// The first errors as text for the user, with the line they are about.
    pub fn explain(&self, errors: &[ShaderError]) -> String {
        const SHOWN: usize = 3;
        let mut out = String::new();
        for e in errors.iter().take(SHOWN) {
            if !out.is_empty() {
                out.push('\n');
            }
            out += &e.to_string();
            let text = (e.line > 0).then(|| self.code.lines().nth((self.offset + e.line - 1) as usize)).flatten();
            if let Some(text) = text.filter(|t| t.len() <= 200) {
                // Columns count bytes; a marker has to count characters.
                let before = text.char_indices().take_while(|(i, _)| *i + 1 < e.column as usize).count();
                out += &format!("\n    {}\n    {}^", text.replace('\t', " "), " ".repeat(before));
            }
        }
        if errors.len() > SHOWN {
            out += &format!("\n{}", crate::tr!("and {} more", "dan {} lagi", errors.len() - SHOWN));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::collect;

    fn check(lang: ShaderLang, src: &str) -> Result<(), Vec<ShaderError>> {
        assemble(lang, src, &collect(src, &[]).0).check()
    }

    #[test]
    fn shadertoy_style_source_compiles() {
        let src = "#version 300 es
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    fragColor = vec4(0.5 + 0.5 * cos(iTime + uv.xyx + vec3(0, 2, 4)), 1.0);
}";
        assert_eq!(check(ShaderLang::Glsl, src), Ok(()));
    }

    #[test]
    fn channels_compile_in_glsl() {
        let src = "void mainImage(out vec4 c, in vec2 p) {
    vec2 uv = p / iResolution.xy;
    vec3 size = iChannelResolution[1];
    c = texture(iChannel0, uv) + textureLod(iChannel1, uv, 0.0) * size.x;
    c += texelFetch(iChannel2, ivec2(p), 0) + float(textureSize(iChannel3, 0).x);
    c *= iAudio.x + iChannelTime[0];
}";
        assert_eq!(check(ShaderLang::Glsl, src), Ok(()));
        assert!(reads_audio_levels(src));
    }

    #[test]
    fn params_compile_in_both_languages() {
        let decl = "// @param speed float 1 0..2
// @param tint color #ff0000
// @param dots bool true
// @param style choice 0 [A|B]
// @param edge color #00ff00
";
        let glsl = format!("{decl}void mainImage(out vec4 c, in vec2 p) {{
    c = vec4(tint * speed + edge, 1.0);
    if (dots) c.r += 0.1;
    if (style == 1) c.g = 0.0;
}}");
        assert_eq!(check(ShaderLang::Glsl, &glsl), Ok(()));
        let wgsl = format!("{decl}fn main_image(at: vec2<f32>) -> vec4<f32> {{
    var c = p.tint * p.speed + p.edge + textureSample(channel0, channel0_sampler, at / u.resolution.xy).rgb;
    if (p.dots != 0 && p.style == 1) {{ c = c * nouwall.audio.x; }}
    return vec4<f32>(c, 1.0);
}}");
        assert_eq!(check(ShaderLang::Wgsl, &wgsl), Ok(()));
    }

    #[test]
    fn errors_point_into_the_authors_file() {
        let e = check(ShaderLang::Glsl, "// @param a float 1 0..2\nvoid mainImage(out vec4 c, in vec2 p) {\n    c = vec4(missing);\n}").unwrap_err();
        assert_eq!(e[0].line, 3, "{e:?}");
        let e = check(ShaderLang::Glsl, "void mainImage(out vec4 c, in vec2 p) {\n    c = vec4(1.0)\n}").unwrap_err();
        assert_eq!(e[0].line, 3, "{e:?}");
        let e = check(ShaderLang::Wgsl, "fn main_image(p: vec2<f32>) -> vec4<f32> {\n    return vec4<f32>(nope);\n}").unwrap_err();
        assert_eq!((e[0].line, e[0].column > 1), (2, true), "{e:?}");
        assert!(e[0].to_string().starts_with("2:"));
    }

    #[test]
    fn explained_errors_show_the_line() {
        let src = "// \u{e9}\nvoid mainImage(out vec4 c, in vec2 p) {\n\tc = vec4(missing);\n}";
        let s = assemble(ShaderLang::Glsl, src, &[]);
        let text = s.explain(&s.check().unwrap_err());
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("3:") && lines[0].contains("missing"), "{text}");
        assert_eq!(lines[1], "     c = vec4(missing);");
        assert_eq!(lines[1].as_bytes()[lines[2].len() - 1], b'm', "{text}");
        // Type mistakes point to the statement, not to the whole function.
        let wgsl = assemble(ShaderLang::Wgsl, "fn main_image(p: vec2<f32>) -> vec4<f32> {\n  return vec3<f32>(1.0);\n}", &[]);
        assert_eq!(wgsl.check().unwrap_err()[0].line, 2);
    }

    #[test]
    fn odd_text_does_not_break_the_error_message() {
        for src in ["void mainImage(out vec4 c, in vec2 f) { c = vec4(\u{e9}\u{4e2d}); }", "void mainImage \u{1f600}", "void mainImage(\t\t\0", "void mainImage"] {
            let s = assemble(ShaderLang::Glsl, src, &[]);
            assert!(!s.explain(&s.check().unwrap_err()).is_empty(), "{src}");
        }
    }

    #[test]
    fn text_that_would_end_the_compiler_is_refused_with_its_line() {
        let body = |x: &str| format!("void mainImage(out vec4 c, in vec2 p) {{\n    c = vec4({x});\n}}");
        for n in [1_170, 100_000] {
            let deep = body(&format!("{}p.x{}", "(".repeat(n), ")".repeat(n)));
            assert_eq!(check(ShaderLang::Glsl, &deep).unwrap_err()[0].line, 2);
        }
        for n in [16, 24] {
            let macros: String = (1..=n).map(|i| format!("#define A{i} A{0} + A{0}\n", i - 1)).collect();
            let e = check(ShaderLang::Glsl, &format!("#define A0 p.x\n{macros}{}", body(&format!("A{n}")))).unwrap_err();
            assert_eq!(e[0].line, n + 3, "{e:?}");
        }
        let long = body("1.0") + &" ".repeat(300 * 1024);
        let e = check(ShaderLang::Glsl, &long).unwrap_err();
        assert!(e[0].line == 0 && e[0].message.contains("256 KB"), "{e:?}");
        // On the small stack of a test thread.
        let nested = format!("{}p.x{}", "sin(".repeat(900), ")".repeat(900));
        let full = assemble(ShaderLang::Glsl, &body(&nested), &[]);
        assert!(full.compile().unwrap().variants().iter().all(|v| full.compile().unwrap().hlsl(*v).is_ok()));
    }

    #[test]
    fn a_missing_entry_function_is_named() {
        let e = check(ShaderLang::Glsl, "float x = 1.0;").unwrap_err();
        assert!(e[0].line == 0 && e[0].message.contains("mainImage"));
        assert!(check(ShaderLang::Wgsl, "").is_err());
    }

    #[test]
    fn windows_line_ends_and_bom_are_fine() {
        assert_eq!(check(ShaderLang::Glsl, "\u{feff}void mainImage(out vec4 c, in vec2 p) {\r\n c = vec4(1.0);\r\n}\r\n"), Ok(()));
    }

    #[test]
    fn audio_in_comments_does_not_count() {
        assert!(!reads_audio_levels("// iAudio\nfloat a; /* iAudio\n iAudio */ float b; // nouwall.audio"));
        assert!(reads_audio_levels("/* x */ float a = iAudio.x;"));
        assert!(reads_audio_levels("let a = nouwall.audio.x;"));
    }

    #[test]
    fn extras_match_the_block() {
        let e = Extras { adjust: [1.0, 2.0, 3.0, 4.0], audio: [5.0; 4], channel_resolution: [[6.0; 4]; 4] };
        let b = e.as_bytes();
        assert_eq!(f32::from_le_bytes(b[12..16].try_into().unwrap()), 4.0);
        assert_eq!(f32::from_le_bytes(b[92..96].try_into().unwrap()), 6.0);
        assert_eq!(b.len(), 96);
    }
}
