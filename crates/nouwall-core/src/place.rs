//! The place in the settings window that `nouwallctl settings` names.

use serde::Serialize;

use crate::tr;

/// The screens, as the page calls them.
const SCREENS: [&str; 6] = ["library", "playlists", "monitors", "hardware", "settings", "about"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Place {
    pub screen: &'static str,
    /// Id of the wallpaper to select in the library.
    pub wallpaper: Option<String>,
}

impl Place {
    /// Reads `[screen [wallpaper]]`. `None` when nothing is named.
    pub fn parse(text: &str) -> Result<Option<Self>, String> {
        let text = text.trim();
        let (name, wallpaper) = text.split_once(' ').map_or((text, ""), |(s, w)| (s, w.trim_start()));
        if name.is_empty() {
            return Ok(None);
        }
        let Some(screen) = SCREENS.into_iter().find(|s| *s == name) else {
            let known = SCREENS.join(", ");
            return Err(tr!("no screen is called \"{name}\"; there are: {known}", "tidak ada layar bernama \"{name}\"; yang ada: {known}"));
        };
        if !wallpaper.is_empty() && screen != "library" {
            return Err(tr!("a wallpaper can only be named after \"library\"", "wallpaper hanya bisa disebut setelah \"library\""));
        }
        Ok(Some(Self { screen, wallpaper: (!wallpaper.is_empty()).then(|| wallpaper.into()) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_a_screen_and_a_wallpaper() {
        let place = |screen, wallpaper: Option<&str>| Ok(Some(Place { screen, wallpaper: wallpaper.map(Into::into) }));
        assert_eq!(Place::parse(""), Ok(None));
        assert_eq!(Place::parse("  "), Ok(None));
        assert_eq!(Place::parse("settings"), place("settings", None));
        assert_eq!(Place::parse("library aurora"), place("library", Some("aurora")));
        // A folder somebody made by hand can have a space in its name.
        assert_eq!(Place::parse(" library my rain "), place("library", Some("my rain")));
    }

    #[test]
    fn refuses_what_does_not_exist() {
        assert!(Place::parse("Library").is_err_and(|e| e.contains("playlists")));
        assert!(Place::parse("settings aurora").is_err());
    }

    /// The page only opens the screens it knows.
    #[test]
    fn the_page_has_the_same_screens() {
        let page = include_str!("../../nouwall/assets/ui/settings.js");
        let tabs = SCREENS.map(|s| format!("'{s}'")).join(", ");
        assert!(page.contains(&format!("const TABS = [{tabs}];")), "{tabs}");
    }
}
