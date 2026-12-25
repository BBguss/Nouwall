//! The settings window runs WGSL wallpapers in WebGPU, with a frame of its own in
//! `preview.js`. It has to offer everything the desktop offers.

use std::path::Path;

use naga::valid::{Capabilities, ValidationFlags, Validator};
use nouwall_core::shader_source::{standalone, ShaderLang};
use nouwall_core::{params, Values};

/// The text of `const NAME = \`...\`;` in the script.
fn constant<'a>(script: &'a str, name: &str) -> &'a str {
    let rest = script.split_once(&format!("const {name} = `")).expect(name).1;
    rest.split_once("`;").expect(name).0
}

#[test]
fn wgsl_wallpapers_compile_in_the_preview() {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nouwall/assets");
    let script = std::fs::read_to_string(assets.join("ui/preview.js")).unwrap();
    let (head, tail) = (constant(&script, "WGSL_HEAD"), constant(&script, "WGSL_TAIL"));
    let everything = "fn main_image(at: vec2<f32>) -> vec4<f32> {
        var c = textureSample(channel0, channel0_sampler, at / u.resolution.xy) + textureSample(channel1, channel1_sampler, at);
        c += textureLoad(channel2, vec2<i32>(0, 0), 0) + textureSampleLevel(channel3, channel3_sampler, at, 0.0);
        c += nouwall.audio * u.time + u.mouse + u.date;
        return c * u.frame_rate * u.time_delta * f32(u.frame);
    }";
    let mut shaders = vec![("everything".to_string(), everything.to_string())];
    for file in std::fs::read_dir(assets.join("shaders")).unwrap() {
        let path = file.unwrap().path();
        if ShaderLang::from_path(&path) == ShaderLang::Wgsl {
            shaders.push((path.display().to_string(), std::fs::read_to_string(&path).unwrap()));
        }
    }
    assert!(shaders.len() > 1);
    for (name, source) in shaders {
        let (list, _) = params::collect(&source, &[]);
        let code = format!("{head}{}{tail}", standalone(ShaderLang::Wgsl, &source, &list, &Values::new()));
        let module = naga::front::wgsl::parse_str(&code).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&code)));
        let checked = Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&module);
        checked.unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&code)));
        let points: Vec<&str> = module.entry_points.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(points, ["nouwall_vs", "nouwall_fs"], "{name}");
    }
}
