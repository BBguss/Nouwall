//! Built-in sample wallpapers, installed once into the library. Samples the
//! user deletes stay deleted (`nouwall_core::samples`). Release zips may also
//! ship a `samples\` folder next to the executable (e.g. a demo video).

use std::fs;

use nouwall_core::samples::Samples;
use nouwall_core::{Config, Kind, Library, Manifest, MonitorTarget};

use crate::{commands, paths};

struct Sample {
    id: &'static str,
    title: &'static str,
    kind: Kind,
    file: &'static str,
    bytes: &'static [u8],
    description: &'static str,
    cost: Option<u8>,
}

const SAMPLES: &[Sample] = &[
    Sample {
        id: "aurora",
        title: "Aurora",
        kind: Kind::Shader,
        file: "aurora.glsl",
        bytes: include_bytes!("../assets/shaders/aurora.glsl"),
        description: "Aurora ribbons drifting over a starry sky (GLSL).",
        cost: Some(2),
    },
    Sample {
        id: "glass-blobs",
        title: "Glass Blobs",
        kind: Kind::Shader,
        file: "glass-blobs.glsl",
        bytes: include_bytes!("../assets/shaders/glass-blobs.glsl"),
        description: "Soft glass gradients that follow the cursor (GLSL).",
        cost: Some(1),
    },
    Sample {
        id: "starfield",
        title: "Starfield",
        kind: Kind::Shader,
        file: "starfield.wgsl",
        bytes: include_bytes!("../assets/shaders/starfield.wgsl"),
        description: "Layers of stars rushing towards the screen (WGSL).",
        cost: Some(1),
    },
    Sample {
        id: "silk",
        title: "Silk",
        kind: Kind::Shader,
        file: "silk.glsl",
        bytes: include_bytes!("../assets/shaders/silk.glsl"),
        description: "Slow folds of cloth in soft light, in two colours of your choice (GLSL).",
        cost: Some(1),
    },
    Sample {
        id: "dunes",
        title: "Dunes",
        kind: Kind::Shader,
        file: "dunes.glsl",
        bytes: include_bytes!("../assets/shaders/dunes.glsl"),
        description: "Layers of sand under a low sun, from dawn to night (GLSL).",
        cost: Some(1),
    },
    Sample {
        id: "contours",
        title: "Contours",
        kind: Kind::Shader,
        file: "contours.glsl",
        bytes: include_bytes!("../assets/shaders/contours.glsl"),
        description: "A map of hills that slowly change shape (GLSL).",
        cost: Some(1),
    },
    Sample {
        id: "bokeh",
        title: "Bokeh",
        kind: Kind::Shader,
        file: "bokeh.wgsl",
        bytes: include_bytes!("../assets/shaders/bokeh.wgsl"),
        description: "City lights far out of focus, drifting by (WGSL).",
        cost: Some(1),
    },
    Sample {
        id: "day-sky",
        title: "Day Sky",
        kind: Kind::Shader,
        file: "day-sky.glsl",
        bytes: include_bytes!("../assets/shaders/day-sky.glsl"),
        description: "A sky that follows the time of day, with sun, moon and clouds (GLSL).",
        cost: Some(1),
    },
    Sample {
        id: "strings",
        title: "Strings",
        kind: Kind::Shader,
        file: "strings.glsl",
        bytes: include_bytes!("../assets/shaders/strings.glsl"),
        description: "Threads of light that swing with the sound of the computer (GLSL).",
        cost: Some(1),
    },
    Sample {
        id: "jam-kaca",
        title: "Jam Kaca",
        kind: Kind::Web,
        file: "index.html",
        bytes: include_bytes!("../assets/web/clock.html"),
        description: "Clock and date on a glass card over an animated background (HTML).",
        cost: None,
    },
];

/// Install missing samples; on a fresh install also assign the first one.
pub fn install(lib: &Library, config: &mut Config) -> bool {
    let mut samples = match Samples::load(lib) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("samples: {e}");
            return false;
        }
    };
    for s in SAMPLES {
        let manifest = Manifest {
            author: "nouwall".into(),
            description: s.description.into(),
            shader_cost: s.cost,
            ..Manifest::new(s.title, s.kind, s.file)
        };
        match samples.install(s.id, &manifest, s.bytes) {
            Ok(true) => log::info!("sample {} installed", s.id),
            Ok(false) => {}
            Err(e) => log::warn!("sample {}: {e}", s.id),
        }
    }

    // Extra samples shipped next to the executable.
    let extra = paths::exe_dir().and_then(|d| fs::read_dir(d.join("samples")).ok());
    for f in extra.into_iter().flatten().flatten() {
        if !samples.is_new_file(&f.file_name().to_string_lossy()) {
            continue;
        }
        match commands::import_path(lib, &f.path(), &mut |_, _| true) {
            Ok(e) => log::info!("sample {} imported from {}", e.id, f.path().display()),
            Err(e) => log::warn!("sample {}: {e}", f.path().display()),
        }
    }

    let fresh = samples.is_fresh();
    if let Err(e) = samples.save() {
        log::warn!("samples: {e}");
    }
    if fresh && config.assignments.is_empty() {
        config.assign(MonitorTarget::ALL, SAMPLES[0].id);
        return true;
    }
    false
}
