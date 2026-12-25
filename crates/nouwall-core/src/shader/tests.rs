use super::*;

mod examples;

const AURORA: &str = include_str!("../../../nouwall/assets/shaders/aurora.glsl");
const BLOBS: &str = include_str!("../../../nouwall/assets/shaders/glass-blobs.glsl");
const STARFIELD: &str = include_str!("../../../nouwall/assets/shaders/starfield.wgsl");

/// Translate and write every variant; none may contain anything that shader
/// model 5.0 does not know.
fn all_variants(lang: Language, source: &str, params: &[Param]) -> Program {
    let p = translate(lang, source, params).unwrap_or_else(|e| panic!("{e}\n{source}"));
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
    all_variants(Language::Glsl, body, &[])
}

fn first(p: &Program) -> String {
    p.hlsl(VARIANTS[0]).unwrap().code
}

#[test]
fn built_in_shaders_translate() {
    assert!(glsl(AURORA).reads().animated());
    let blobs = glsl(BLOBS).reads();
    assert!(blobs.time && blobs.mouse && !blobs.date);
    assert!(all_variants(Language::Wgsl, STARFIELD, &[]).reads().animated());
}

#[test]
fn typical_shadertoy_code_translates() {
    for (name, source) in examples::CONSTRUCTS {
        translate(Language::Glsl, source, &[]).unwrap_or_else(|e| panic!("{name}: {e}"));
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
    let wgsl = "fn main_image(f: vec2<f32>) -> vec4<f32> { return textureSample(tex1, smp1, f / u.resolution.xy); }";
    let p = all_variants(Language::Wgsl, wgsl, &[]);
    assert_eq!(p.reads().channels, [false, true, false, false]);
    assert!(first(&p).contains(": register(s1);"));
}

#[test]
fn lookups_in_loops_can_use_the_top_mip() {
    let p = glsl(examples::TEXTURE_IN_LOOP);
    let auto = first(&p);
    assert!(auto.contains(".Sample(") && auto.contains(".SampleBias("), "{auto}");
    let top = p.hlsl(Variant { bound_loops: false, top_mip: true }).unwrap().code;
    assert!(!top.contains(".Sample(") && !top.contains(".SampleBias("), "{top}");
    assert!(top.contains(".SampleLevel(") && !top.contains("SampleLevelZero"), "{top}");
    assert_eq!(level_zero("x = t.SampleLevelZero(s, f(a, b[1])); y = t.SampleLevelZero(s, uv, int2(1, 2));"), "x = t.SampleLevel(s, f(a, b[1]), 0.0); y = t.SampleLevel(s, uv, 0.0, int2(1, 2));");
}

#[test]
fn parameters_are_plain_names() {
    let params: Vec<Param> = [("speed", ParamKind::Float), ("steps", ParamKind::Int), ("offset", ParamKind::Vec2), ("tint", ParamKind::Vec3), ("glow", ParamKind::Vec4)]
        .map(|(n, kind)| Param { name: n.into(), kind })
        .into();
    let p = all_variants(Language::Glsl, "void mainImage(out vec4 c, in vec2 f) { float speed2 = speed; c = vec4(tint * speed2, float(steps)) + glow + offset.xyxy; }", &params);
    assert!(p.reads().params && !p.reads().animated());
    assert!(first(&p).contains(": register(b1)"));
    // A local variable may use the same name.
    all_variants(Language::Glsl, "void mainImage(out vec4 c, in vec2 f) { float speed = 2.; c = vec4(speed); }", &params);
    let p = all_variants(Language::Wgsl, "fn main_image(f: vec2<f32>) -> vec4<f32> { return vec4<f32>(p.tint * p.speed, f32(p.steps)) + p.glow + p.offset.xyxy; }", &params);
    assert!(p.reads().params);
    for bad in ["", "1a", "a b", "gl_x", "nouwall_x", "a__b", "x;"] {
        let params = [Param { name: bad.into(), kind: ParamKind::Float }];
        assert!(translate(Language::Glsl, AURORA, &params).is_err(), "{bad}");
    }
}

#[test]
fn only_real_uses_count() {
    let still = glsl("float unused() { return iTime + iMouse.x + iDate.w; }\nvoid mainImage(out vec4 c, in vec2 f) { c = vec4(f / iResolution.xy, 0, 1); }");
    assert_eq!(still.reads(), Reads::default());
    let through = glsl("float clock() { return iDate.w; }\nvoid mainImage(out vec4 c, in vec2 f) { c = vec4(clock()); }").reads();
    assert_eq!(through, Reads { date: true, ..Default::default() });
    assert_eq!(glsl("void mainImage(out vec4 c, in vec2 f) { c = vec4(iMouse.xy, 0, 1); }").reads(), Reads { mouse: true, ..Default::default() });
    assert!(glsl("void mainImage(out vec4 c, in vec2 f) { c = vec4(iFrame); }").reads().time);
    let whole = all_variants(Language::Wgsl, "fn main_image(f: vec2<f32>) -> vec4<f32> { let all = u; return vec4<f32>(all.resolution, 1.0); }", &[]).reads();
    assert!(whole.time && whole.date && whole.mouse);
}

#[test]
fn errors_point_into_the_users_file() {
    let e = translate(Language::Glsl, "// title\nvoid mainImage(out vec4 c, in vec2 f) {\n    c = vec4(foo(1.0));\n}\n", &[]).err().unwrap();
    assert_eq!(e.line, Some(3), "{e}");
    assert!(e.message.contains("foo"), "{e}");
    let snippet = e.snippet.clone().unwrap();
    assert!(snippet.starts_with("3 |     c = vec4(foo(1.0));\n  | "), "{snippet}");
    let marker = snippet.lines().nth(1).unwrap();
    assert_eq!(marker.find('^').unwrap() - 4, 13, "{snippet}");

    let e = translate(Language::Wgsl, "fn main_image(f: vec2<f32>) -> vec4<f32> {\n  let x = 1.0\n  return vec4<f32>(x);\n}\n", &[]).err().unwrap();
    assert!(matches!(e.line, Some(2 | 3)), "{e}");
    // Type errors are found by the validator.
    let e = translate(Language::Wgsl, "fn main_image(f: vec2<f32>) -> vec4<f32> {\n  return vec3<f32>(1.0);\n}\n", &[]).err().unwrap();
    assert_eq!(e.line, Some(2), "{e}");
}

#[test]
fn a_file_without_an_entry_function_says_so() {
    for (lang, source, name) in [(Language::Glsl, "float x() { return 1.; }", "mainImage"), (Language::Wgsl, "fn x() -> f32 { return 1.0; }", "main_image"), (Language::Glsl, "", "mainImage")] {
        let e = translate(lang, source, &[]).err().unwrap();
        assert!(e.message.contains(name) && e.line.is_none(), "{e}");
    }
}

#[test]
fn odd_text_does_not_break_the_error_message() {
    for source in ["void mainImage(out vec4 c, in vec2 f) { c = vec4(\u{e9}\u{4e2d}); }", "mainImage \u{1f600}", "void mainImage(\t\t\0", "\u{feff}void mainImage(out vec4 c, in vec2 f) { c = vec4(1) }"] {
        assert!(translate(Language::Glsl, source, &[]).is_err(), "{source}");
    }
    glsl("\u{feff}// kata \u{e9}\nvoid mainImage(out vec4 c, in vec2 f) { c = vec4(1); }");
}

#[test]
fn uniform_layout_matches_the_shader_block() {
    assert_eq!(std::mem::size_of::<Uniforms>(), 192);
    let p = translate(Language::Glsl, AURORA, &[]).unwrap();
    let (_, block) = p.module.global_variables.iter().find(|(_, v)| v.binding.is_some_and(|b| b.binding == 0)).unwrap();
    let naga::TypeInner::Struct { members, span } = &p.module.types[block.ty].inner else { panic!() };
    let offsets: Vec<u32> = members.iter().map(|m| m.offset).collect();
    let f = |x: usize| x as u32;
    use std::mem::offset_of;
    let expected = [
        f(offset_of!(Uniforms, resolution)),
        f(offset_of!(Uniforms, time)),
        f(offset_of!(Uniforms, mouse)),
        f(offset_of!(Uniforms, time_delta)),
        f(offset_of!(Uniforms, frame)),
        f(offset_of!(Uniforms, frame_rate)),
        f(offset_of!(Uniforms, pad)),
        f(offset_of!(Uniforms, date)),
        f(offset_of!(Uniforms, channel_time)),
        f(offset_of!(Uniforms, channel_resolution)),
        f(offset_of!(Uniforms, color)),
    ];
    assert_eq!(offsets, expected);
    assert_eq!(*span, 192);
}
