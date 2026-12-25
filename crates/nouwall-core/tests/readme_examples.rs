//! The examples in the README files must work as they are written.

use nouwall_core::{params, Config, Manifest};

const README: &str = include_str!("../../../README.md");
const README_ID: &str = include_str!("../../../README.id.md");

/// Code blocks of one language.
fn blocks<'a>(text: &'a str, language: &str) -> Vec<&'a str> {
    text.split("\n```").filter_map(|b| b.strip_prefix(language)?.strip_prefix('\n')).collect()
}

#[test]
fn config_examples_load() {
    for (text, count) in [(README, 2), (README_ID, 1)] {
        let examples: Vec<&str> = blocks(text, "toml").into_iter().filter(|b| !b.starts_with("title =")).collect();
        assert_eq!(examples.len(), count);
        for example in examples {
            let mut config: Config = toml::from_str(example).unwrap_or_else(|e| panic!("{e}\n{example}"));
            assert_eq!(config.rule_problems(), Vec::<String>::new());
            // Nothing in the example is a name that does not exist. Hotkeys are
            // only written when they differ from the default.
            config.hotkeys.enabled = !config.hotkeys.enabled;
            let written = toml::to_string(&config).unwrap();
            for line in example.lines().filter(|l| l.contains('=') && !l.starts_with('#')) {
                let key = line.split('=').next().unwrap().trim();
                assert!(written.contains(&format!("{key} =")), "{key} is not a setting");
            }
        }
    }
}

#[test]
fn wallpaper_example_loads() {
    let example = blocks(README, "toml").into_iter().find(|b| b.starts_with("title =")).unwrap();
    let manifest: Manifest = toml::from_str(example).unwrap();
    assert_eq!(manifest.display.resolution, Some(1080));
}

#[test]
fn parameter_example_is_valid() {
    let example = blocks(README, "glsl").into_iter().find(|b| b.contains("@param")).unwrap();
    let (found, errors) = params::collect(example, &[]);
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(found.len(), 4);
}
