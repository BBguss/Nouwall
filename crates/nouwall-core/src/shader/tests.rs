use super::*;
use crate::params::{self, Param};
use crate::shader_source::{assemble, Extras, FrameUniforms, ShaderLang};

mod examples;

const VARIANTS: [Variant; 4] = [
    Variant { bound_loops: false, top_mip: false },
    Variant { bound_loops: true, top_mip: false },
    Variant { bound_loops: false, top_mip: true },
    Variant { bound_loops: true, top_mip: true },
];

const AURORA: &str = include_str!("../../../nouwall/assets/shaders/aurora.glsl");
const BLOBS: &str = include_str!("../../../nouwall/assets/shaders/glass-blobs.glsl");
const STARFIELD: &str = include_str!("../../../nouwall/assets/shaders/starfield.wgsl");

/// Translate and write every variant; none may contain anything that shader
/// model 5.0 does not know.
fn all_variants(lang: ShaderLang, source: &str, params: &[Param]) -> Program {
    let full = assemble(lang, source, params);
    let p = full.compile().unwrap_or_else(|e| panic!("{}\n{source}", full.explain(&e)));
    for v in VARIANTS {
        let h = p.hlsl(v).unwrap_or_else(|e| panic!("{e}\n{source}"));
        for word in ["nagaSamplerHeap", "nagaGroup", "space", "ConstantBuffer<", "StructuredBuffer"] {
            assert!(!h.code.contains(word), "{word} in\n{}", h.code);
        }
        assert!(h.code.contains(&format!("{}(", h.entry)), "{}", h.code);
        assert!(h.code.contains(": register(b0)"), "{}", h.code);
        assert_eq!(h.code.contains("loop_bound"), v.bound_loops && h.code.contains("while(true)"), "{}", h.code);
    }
    p
}

fn glsl(body: &str) -> Program {
    all_variants(ShaderLang::Glsl, body, &[])
}

fn first(p: &Program) -> String {
    p.hlsl(VARIANTS[0]).unwrap().code
}

#[test]
fn built_in_shaders_translate() {
    assert!(glsl(AURORA).reads().animated());
    let blobs = glsl(BLOBS).reads();
    assert!(blobs.time && blobs.mouse && !blobs.date);
    assert!(all_variants(ShaderLang::Wgsl, STARFIELD, &[]).reads().animated());
}

#[test]
fn typical_shadertoy_code_translates() {
    for (name, source) in examples::CONSTRUCTS {
        println!("{name}");
        glsl(source);
    }
}

#[test]
fn channels_become_textures_with_their_own_registers() {
    let p = glsl(examples::TEXTURES);
    assert_eq!(p.reads(), Reads { channels: [true, false, true, false], ..Default::default() });
    let code = first(&p);
    for line in [": register(t0);", ": register(t2);", ": register(s0);", ": register(s2);"] {
        assert!(code.contains(line), "{line} missing in\n{code}");
    }
    assert!(!code.contains("register(t1)") && !code.contains("register(s3)"), "{code}");
    let wgsl = "fn main_image(f: vec2<f32>) -> vec4<f32> { return textureSample(channel1, channel1_sampler, f / u.resolution.xy); }";
    let p = all_variants(ShaderLang::Wgsl, wgsl, &[]);
    assert_eq!(p.reads().channels, [false, true, false, false]);
    assert!(first(&p).contains(": register(s1);"));
}

#[test]
fn lookups_in_loops_use_the_top_mip() {
    let p = glsl(examples::TEXTURE_IN_LOOP);
    // The compiler of Windows took 33 s to refuse the forms without it.
    assert!(p.variants().iter().all(|v| v.top_mip) && !p.variants()[0].bound_loops);
    let auto = first(&p);
    assert!(auto.contains(".Sample(") && auto.contains(".SampleBias("), "{auto}");
    let top = p.hlsl(Variant { bound_loops: false, top_mip: true }).unwrap().code;
    assert!(!top.contains(".Sample(") && !top.contains(".SampleBias("), "{top}");
    assert!(top.contains(".SampleLevel(") && !top.contains("SampleLevelZero"), "{top}");
    assert_eq!(level_zero("x = t.SampleLevelZero(s, f(a, b[1])); y = t.SampleLevelZero(s, uv, int2(1, 2));"), "x = t.SampleLevel(s, f(a, b[1]), 0.0); y = t.SampleLevel(s, uv, 0.0, int2(1, 2));");
}

#[test]
fn only_lookups_in_loops_lose_their_mips() {
    // One before the loop, one in a function that a loop calls through another.
    let p = glsl("vec4 far(vec2 p) { return texture(iChannel1, p); }
vec4 near(vec2 p) { return far(p) * 2.0; }
void mainImage(out vec4 c, in vec2 f) { c = texture(iChannel0, f); for (int i = 0; i < int(f.x); i++) { if (c.x > 1.0) c += near(f); } }");
    assert!(p.variants()[0].top_mip);
    let code = p.hlsl(p.variants()[0]).unwrap().code;
    assert_eq!((code.matches(".Sample(").count(), code.matches(".SampleLevel(").count()), (1, 1), "{code}");
    // Loops and lookups that have nothing to do with each other.
    let p = glsl("void mainImage(out vec4 c, in vec2 f) { float s = 0.0; for (int i = 0; i < int(f.x); i++) s += 0.1; c = texture(iChannel0, f) * s; }");
    assert!(p.variants().iter().all(|v| !v.top_mip));
    assert!(!glsl(examples::TEXTURES).variants()[0].top_mip);
}

#[test]
fn parameters_get_their_own_register() {
    let (params, errors) = params::collect("// @param speed float 1.5 0.1..3.0\n// @param tint color #ff8000\n// @param rain bool true\n// @param look choice 0 [A|B]", &[]);
    assert!(errors.is_empty() && params.len() == 4, "{errors:?}");
    let p = all_variants(ShaderLang::Glsl, "void mainImage(out vec4 c, in vec2 f) { c = vec4(tint * speed, rain ? 1.0 : float(look)); }", &params);
    assert_eq!(p.reads(), Reads { params: true, ..Default::default() });
    assert!(first(&p).contains(": register(b2)"));
    let p = all_variants(ShaderLang::Wgsl, "fn main_image(f: vec2<f32>) -> vec4<f32> { return vec4<f32>(p.tint * p.speed, f32(p.rain + p.look)); }", &params);
    assert!(p.reads().params);
    // Declared but not used.
    assert!(!all_variants(ShaderLang::Glsl, AURORA, &params).reads().params);
}

#[test]
fn only_real_uses_count() {
    let still = glsl("float unused() { return iTime + iMouse.x + iDate.w; }\nvoid mainImage(out vec4 c, in vec2 f) { c = vec4(f / iResolution.xy, 0, 1); }");
    assert_eq!(still.reads(), Reads::default());
    let through = glsl("float clock() { return iDate.w; }\nvoid mainImage(out vec4 c, in vec2 f) { c = vec4(clock()); }").reads();
    assert_eq!(through, Reads { date: true, ..Default::default() });
    assert_eq!(glsl("void mainImage(out vec4 c, in vec2 f) { c = vec4(iMouse.xy, 0, 1); }").reads(), Reads { mouse: true, ..Default::default() });
    assert!(glsl("void mainImage(out vec4 c, in vec2 f) { c = vec4(iFrame); }").reads().time);
    let whole = all_variants(ShaderLang::Wgsl, "fn main_image(f: vec2<f32>) -> vec4<f32> { let all = u; let more = nouwall; return vec4<f32>(all.resolution, 1.0); }", &[]).reads();
    assert!(whole.time && whole.date && whole.mouse && whole.audio);
    // The colour adjustment reads the same block as the sound levels.
    assert_eq!(glsl("void mainImage(out vec4 c, in vec2 f) { c = vec4(iAudio.x); }").reads(), Reads { audio: true, ..Default::default() });
    assert_eq!(glsl("void mainImage(out vec4 c, in vec2 f) { c = vec4(iChannelResolution[1], 1); }").reads(), Reads::default());
}

/// Offsets of the members of a uniform block, and its size.
fn block(p: &Program, at: ResourceBinding) -> (Vec<usize>, usize) {
    let (_, block) = p.module.global_variables.iter().find(|(_, v)| v.binding == Some(at)).unwrap();
    let naga::TypeInner::Struct { members, span } = &p.module.types[block.ty].inner else { panic!() };
    (members.iter().map(|m| m.offset as usize).collect(), *span as usize)
}

#[test]
fn buffer_layouts_match_the_shader_blocks() {
    use std::mem::{offset_of, size_of};
    let frame = vec![
        offset_of!(FrameUniforms, resolution),
        offset_of!(FrameUniforms, time),
        offset_of!(FrameUniforms, mouse),
        offset_of!(FrameUniforms, time_delta),
        offset_of!(FrameUniforms, frame),
        offset_of!(FrameUniforms, frame_rate),
        offset_of!(FrameUniforms, pad),
        offset_of!(FrameUniforms, date),
    ];
    let extras = vec![offset_of!(Extras, adjust), offset_of!(Extras, audio), offset_of!(Extras, channel_resolution)];
    for p in [glsl(AURORA), all_variants(ShaderLang::Wgsl, STARFIELD, &[])] {
        assert_eq!(block(&p, BUFFERS[0]), (frame.clone(), size_of::<FrameUniforms>()));
        assert_eq!(block(&p, BUFFERS[1]), (extras.clone(), Extras::SIZE));
    }
}
