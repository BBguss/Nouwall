//! Samples that come with the program. Each is put into the library once and never
//! again: one that the user deleted stays deleted, and whatever already has the
//! name of a sample belongs to the user.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::{fs, io};

use crate::file_util::write_atomic;
use crate::library::{Library, LibraryError};
use crate::manifest::Manifest;

/// Names of the samples that were installed, one per line.
const MARKER: &str = ".builtin";

pub struct Samples<'a> {
    lib: &'a Library,
    seen: BTreeSet<String>,
    changed: bool,
    fresh: bool,
    lost: bool,
}

impl<'a> Samples<'a> {
    /// Fails when it cannot be known what was installed before. Nothing should be
    /// installed then.
    pub fn load(lib: &'a Library) -> io::Result<Self> {
        fs::create_dir_all(lib.root())?;
        let bytes = match fs::read(marker(lib)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            read => read?,
        };
        // After a power cut a file can be full of zeros.
        let text = String::from_utf8_lossy(&bytes);
        let whole = |l: &&str| !l.is_empty() && !l.contains(['\0', char::REPLACEMENT_CHARACTER]);
        let seen: BTreeSet<_> = text.lines().filter(whole).map(str::to_string).collect();
        let mut used = false;
        for item in fs::read_dir(lib.root())? {
            used |= !item?.file_name().to_string_lossy().starts_with('.');
        }
        Ok(Self { lib, changed: false, fresh: seen.is_empty() && !used, lost: seen.is_empty() && used, seen })
    }

    /// The first start: there is nothing in the library.
    pub fn is_fresh(&self) -> bool {
        self.fresh
    }

    /// Install a sample, unless that happened before or its name is taken. True
    /// when it is new in the library.
    pub fn install(&mut self, id: &str, manifest: &Manifest, bytes: &[u8]) -> Result<bool, LibraryError> {
        if self.seen.contains(id) {
            return Ok(false);
        }
        let new = match self.lib.create(id, manifest, &[(&manifest.entry, bytes)]) {
            Ok(_) => true,
            Err(LibraryError::Exists(_)) => false,
            // Try again at the next start.
            Err(e) => return Err(e),
        };
        self.note(id.into());
        Ok(new)
    }

    /// Whether a file next to the program was not imported yet. Asks only once per
    /// file. An import takes any free name, so when the list of samples was lost
    /// this would add a second copy; then the answer is no.
    pub fn is_new_file(&mut self, name: &str) -> bool {
        let key = format!("file:{name}");
        let new = !self.seen.contains(&key);
        if new {
            self.note(key);
        }
        new && !self.lost
    }

    fn note(&mut self, name: String) {
        self.seen.insert(name);
        self.changed = true;
    }

    pub fn save(self) -> io::Result<()> {
        if !self.changed {
            return Ok(());
        }
        let lines: Vec<_> = self.seen.into_iter().collect();
        write_atomic(&marker(self.lib), lines.join("\n").as_bytes())
    }
}

fn marker(lib: &Library) -> PathBuf {
    lib.root().join(MARKER)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Kind;
    use crate::testing::tmp;

    /// Samples of 0.2.0; 0.1.0 had only the first.
    const SAMPLES: [(&str, &str); 3] = [("aurora", "aurora.glsl"), ("silk", "silk.glsl"), ("bokeh", "bokeh.wgsl")];

    struct Home(Library);

    impl Home {
        /// A library with these files, and a marker with this content.
        fn new(files: &[(&str, &str)], marker: Option<&[u8]>) -> Self {
            let root = tmp("samples");
            fs::create_dir_all(&root).unwrap();
            for (path, text) in files {
                fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
                fs::write(root.join(path), text).unwrap();
            }
            if let Some(m) = marker {
                fs::write(root.join(MARKER), m).unwrap();
            }
            Self(Library::new(root))
        }

        /// Start the program; the names of the samples that are new.
        fn start(&self) -> Vec<&'static str> {
            let mut s = Samples::load(&self.0).unwrap();
            let mut new = Vec::new();
            for (id, file) in SAMPLES {
                if s.install(id, &Manifest::new(id, Kind::Shader, file), b"sample").unwrap() {
                    new.push(id);
                }
            }
            s.save().unwrap();
            new
        }

        fn read(&self, path: &str) -> String {
            fs::read_to_string(self.0.root().join(path)).unwrap()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.root());
        }
    }

    const VIDEO: &str = "title = \"Bokeh\"\nkind = \"video\"\nentry = \"Bokeh.mp4\"\nfavourite = true\n";
    const SHADER: &str = "title = \"silk\"\nkind = \"shader\"\nentry = \"silk.glsl\"\n";

    /// Two wallpapers that a user of 0.1.0 imported.
    const MINE: [(&str, &str); 4] =
        [("bokeh/wallpaper.toml", VIDEO), ("bokeh/Bokeh.mp4", "film"), ("silk/wallpaper.toml", SHADER), ("silk/silk.glsl", "my shader")];

    fn assert_untouched(home: &Home) {
        for (path, text) in MINE {
            assert_eq!(home.read(path), text, "{path}");
        }
        assert!(!home.0.root().join("bokeh/bokeh.wgsl").exists());
        assert!(fs::read_dir(home.0.root()).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().starts_with(".import")));
    }

    #[test]
    fn the_first_start_installs_everything_once() {
        let home = Home::new(&[], None);
        assert!(Samples::load(&home.0).unwrap().is_fresh());
        assert_eq!(home.start(), ["aurora", "silk", "bokeh"]);
        assert_eq!(home.read("silk/silk.glsl"), "sample");
        assert!(!Samples::load(&home.0).unwrap().is_fresh());
        home.0.remove("silk", std::time::Duration::ZERO).unwrap();
        assert!(home.start().is_empty(), "deleted samples stay deleted");
    }

    #[test]
    fn an_update_leaves_wallpapers_with_the_same_name_alone() {
        let home = Home::new(&MINE, Some(b"aurora"));
        assert!(home.start().is_empty());
        assert_untouched(&home);
        assert_eq!(home.read(MARKER), "aurora\nbokeh\nsilk");
        // The user's own one is deleted: the sample does not take its place.
        home.0.remove("bokeh", std::time::Duration::ZERO).unwrap();
        assert!(home.start().is_empty());
    }

    #[test]
    fn a_lost_marker_costs_nothing() {
        for marker in [None, Some(&b""[..]), Some(b"\0\0\0\0"), Some(b"\xff\xfe\n\n")] {
            let home = Home::new(&MINE, marker);
            let mut s = Samples::load(&home.0).unwrap();
            assert!(!s.is_fresh() && !s.is_new_file("demo.mp4"), "{marker:?}");
            assert_eq!(home.start(), ["aurora"], "{marker:?}");
            assert_untouched(&home);
            assert!(home.start().is_empty(), "{marker:?}");
        }
    }

    #[test]
    fn a_tuned_sample_keeps_its_changes() {
        for marker in [Some(&b"aurora"[..]), None] {
            let home = Home::new(&[], None);
            home.start();
            let tune = |m: &mut Manifest| {
                m.favourite = true;
                m.tags = vec!["calm".into()];
                m.values.insert("speed".into(), crate::ParamValue::Float(2.0));
                Ok::<_, LibraryError>(())
            };
            let m = home.0.edit("aurora", tune).unwrap().manifest;
            fs::write(home.0.root().join("aurora/aurora.glsl"), "edited").unwrap();
            let _ = fs::remove_file(home.0.root().join(MARKER));
            if let Some(text) = marker {
                fs::write(home.0.root().join(MARKER), text).unwrap();
            }
            assert!(home.start().is_empty());
            assert_eq!(home.0.get("aurora").unwrap().manifest, m);
            assert_eq!(home.read("aurora/aurora.glsl"), "edited");
        }
    }

    #[test]
    fn a_folder_that_is_not_a_wallpaper_is_the_users_too() {
        let home = Home::new(&[("silk/notes.txt", "mine"), ("bokeh", "a file")], Some(b"aurora"));
        assert!(home.start().is_empty());
        assert_eq!(names(&home, "silk"), ["notes.txt"]);
        assert_eq!(home.read("bokeh"), "a file");
    }

    fn names(home: &Home, dir: &str) -> Vec<String> {
        fs::read_dir(home.0.root().join(dir)).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_file_next_to_the_program_is_imported_once() {
        let home = Home::new(&[], None);
        let mut s = Samples::load(&home.0).unwrap();
        assert!(s.is_new_file("demo.mp4") && !s.is_new_file("demo.mp4"));
        s.save().unwrap();
        assert!(!Samples::load(&home.0).unwrap().is_new_file("demo.mp4"));
    }

    #[test]
    fn nothing_is_installed_when_the_marker_cannot_be_read() {
        let home = Home::new(&[], None);
        fs::create_dir(home.0.root().join(MARKER)).unwrap();
        assert!(Samples::load(&home.0).is_err());
    }
}
