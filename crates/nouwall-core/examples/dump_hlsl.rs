//! Write the HLSL of the built-in shaders and of the test shaders to a folder,
//! for `scripts/check-hlsl.ps1` on a Windows computer without Rust:
//! `cargo run -p nouwall-core --example dump_hlsl -- <folder>`

use std::path::Path;

use nouwall_core::params;
use nouwall_core::shader_source::{assemble, ShaderLang};

mod examples {
    include!("../src/shader/tests/examples.rs");
}

fn main() {
    let out = std::env::args().nth(1).expect("usage: dump_hlsl <folder>");
    let out = Path::new(&out);
    std::fs::create_dir_all(out).unwrap();
    let mut shaders = Vec::new();
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nouwall/assets/shaders");
    for file in std::fs::read_dir(own).unwrap() {
        let path = file.unwrap().path();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        shaders.push((name, ShaderLang::from_path(&path), std::fs::read_to_string(&path).unwrap()));
    }
    let tests = examples::CONSTRUCTS.iter().copied();
    let tests = tests.chain([("textures", examples::TEXTURES), ("texture in loop", examples::TEXTURE_IN_LOOP)]);
    shaders.extend(tests.map(|(name, s)| (format!("test-{}", name.replace(' ', "-")), ShaderLang::Glsl, s.to_string())));
    shaders.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, lang, source) in shaders {
        let (list, _) = params::collect(&source, &[]);
        let program = assemble(lang, &source, &list).compile().unwrap_or_else(|e| panic!("{name}: {e:?}"));
        for (i, variant) in program.variants().into_iter().enumerate() {
            let hlsl = program.hlsl(variant).unwrap_or_else(|e| panic!("{name}: {e}"));
            // The first line tells the script what to compile.
            std::fs::write(out.join(format!("{name}.{i}.hlsl")), format!("// ps_5_0 {}\n{}", hlsl.entry, hlsl.code)).unwrap();
        }
        println!("{name}");
    }
}
