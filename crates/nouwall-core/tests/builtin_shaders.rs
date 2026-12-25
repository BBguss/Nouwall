//! Every shader that ships with nouwall must compile and declare its parameters
//! correctly. Checked here without a GPU.

use std::path::Path;

use nouwall_core::shader_source::{assemble, reads_audio_levels, standalone, ShaderLang};
use nouwall_core::{params, ParamValue, Values};

#[test]
fn built_in_shaders_compile() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nouwall/assets/shaders");
    let mut seen = 0;
    for file in std::fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let source = std::fs::read_to_string(&path).unwrap();
        let (list, errors) = params::collect(&source, &[]);
        assert!(errors.is_empty(), "{name}: {errors:?}");
        for p in &list {
            assert!(!p.label.is_empty() && !p.label_id.is_empty(), "{name}: {} needs both labels", p.name);
        }
        let full = assemble(ShaderLang::from_path(&path), &source, &list);
        if let Err(e) = full.check() {
            panic!("{name}: {e:?}");
        }
        assert_eq!(reads_audio_levels(&source), name == "strings.glsl", "{name}");
        // With constants instead of uniforms, as the preview runs it. `assemble`
        // already has the audio levels, so those constants are left out.
        let alone = standalone(full.lang, &source, &list, &Values::new());
        let alone: Vec<&str> = alone.lines().filter(|l| !l.starts_with("const vec4 iAudio")).collect();
        if let Err(e) = assemble(full.lang, &alone.join("\n"), &[]).check() {
            panic!("{name} with constants: {e:?}");
        }
        // Saved values of the wrong kind fall back to the defaults.
        let odd: Values = list.iter().map(|p| (p.name.clone(), ParamValue::Text("?".into()))).collect();
        assert_eq!(params::pack(&list, &odd), params::pack(&list, &Values::new()), "{name}");
        seen += 1;
    }
    assert_eq!(seen, 9);
}
