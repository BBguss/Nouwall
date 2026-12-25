//! Finding wallpapers in the library: text search, tags, favourites and sorting.

use serde::{Deserialize, Serialize};

use crate::library::Entry;
use crate::manifest::Kind;
use crate::recent::Recent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Title,
    /// Newest import first.
    Added,
    Kind,
    /// Favourites first, then by title.
    Favourite,
    /// The one that came to a monitor last first, never used ones at the end.
    Used,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Query {
    /// Every word must appear in the title, author, description or tags.
    pub text: String,
    pub kind: Option<Kind>,
    pub tag: Option<String>,
    pub favourites: bool,
    pub sort: Sort,
    pub reverse: bool,
}

pub const MAX_TAGS: usize = 20;
const MAX_TAG_LEN: usize = 30;

/// Lower-case, single spaces, no control characters. `None` when nothing is left.
pub fn clean_tag(tag: &str) -> Option<String> {
    let words: Vec<&str> = tag.split(|c: char| c.is_whitespace() || c.is_control() || c == ',').filter(|w| !w.is_empty()).collect();
    let tag: String = words.join(" ").trim_start_matches('#').to_lowercase().chars().take(MAX_TAG_LEN).collect();
    let tag = tag.trim().to_string();
    (!tag.is_empty()).then_some(tag)
}

/// Clean a list of tags: no doubles, at most `MAX_TAGS`, in the given order.
pub fn clean_tags<S: AsRef<str>>(tags: impl IntoIterator<Item = S>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tags.into_iter().filter_map(|t| clean_tag(t.as_ref())) {
        if out.len() < MAX_TAGS && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// Every tag in use with the number of wallpapers that have it, most used first.
pub fn all_tags(entries: &[Entry]) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for t in entries.iter().flat_map(|e| &e.manifest.tags) {
        match out.iter_mut().find(|(n, _)| n == t) {
            Some((_, n)) => *n += 1,
            None => out.push((t.clone(), 1)),
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

impl Query {
    pub fn matches(&self, e: &Entry) -> bool {
        let m = &e.manifest;
        if self.kind.is_some_and(|k| k != m.kind) || (self.favourites && !m.favourite) {
            return false;
        }
        if let Some(tag) = self.tag.as_deref().and_then(clean_tag) {
            if !m.tags.iter().any(|t| t.to_lowercase() == tag) {
                return false;
            }
        }
        if self.text.trim().is_empty() {
            return true;
        }
        let hay = format!("{}\n{}\n{}\n{}\n{}", m.title, m.author, m.description, m.tags.join("\n"), e.id).to_lowercase();
        self.text.to_lowercase().split_whitespace().all(|w| hay.contains(w))
    }

    /// Matching entries in the requested order.
    pub fn run<'a>(&self, entries: &'a [Entry], recent: &Recent) -> Vec<&'a Entry> {
        let mut out: Vec<&Entry> = entries.iter().filter(|e| self.matches(e)).collect();
        let title = |e: &Entry| e.manifest.title.to_lowercase();
        out.sort_by(|a, b| {
            let first = match self.sort {
                Sort::Title => std::cmp::Ordering::Equal,
                Sort::Added => b.manifest.added.cmp(&a.manifest.added),
                Sort::Kind => a.manifest.kind.label().cmp(b.manifest.kind.label()),
                Sort::Favourite => b.manifest.favourite.cmp(&a.manifest.favourite),
                Sort::Used => recent.last_used(&b.id).cmp(&recent.last_used(&a.id)),
            };
            first.then_with(|| title(a).cmp(&title(b))).then_with(|| a.id.cmp(&b.id))
        });
        if self.reverse {
            out.reverse();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Manifest;

    fn entries() -> Vec<Entry> {
        let make = |id: &str, title: &str, kind, tags: &[&str], favourite, added| {
            let tags = tags.iter().map(|t| t.to_string()).collect();
            Entry { id: id.into(), dir: id.into(), manifest: Manifest { tags, favourite, added, ..Manifest::new(title, kind, "x") } }
        };
        vec![
            make("ocean", "Ocean at night", Kind::Video, &["calm", "blue"], false, 30),
            make("aurora", "aurora", Kind::Shader, &["calm"], true, 10),
            make("clock", "Clock", Kind::Web, &[], false, 20),
        ]
    }

    fn ids(q: Query) -> Vec<String> {
        let mut recent = Recent::default();
        recent.note(["clock"], 100, |_| true);
        recent.note(["ocean"], 200, |_| true);
        q.run(&entries(), &recent).iter().map(|e| e.id.clone()).collect()
    }

    #[test]
    fn text_needs_every_word_somewhere() {
        assert_eq!(ids(Query { text: "NIGHT ocean".into(), ..Default::default() }), ["ocean"]);
        assert_eq!(ids(Query { text: "calm".into(), ..Default::default() }), ["aurora", "ocean"]);
        assert!(ids(Query { text: "ocean clock".into(), ..Default::default() }).is_empty());
        assert_eq!(ids(Query { text: "  ".into(), ..Default::default() }).len(), 3);
    }

    #[test]
    fn filters_combine() {
        assert_eq!(ids(Query { tag: Some(" Calm ".into()), kind: Some(Kind::Shader), ..Default::default() }), ["aurora"]);
        assert_eq!(ids(Query { favourites: true, ..Default::default() }), ["aurora"]);
        assert!(ids(Query { favourites: true, kind: Some(Kind::Web), ..Default::default() }).is_empty());
    }

    #[test]
    fn sorting() {
        let by = |sort, reverse| ids(Query { sort, reverse, ..Default::default() });
        assert_eq!(by(Sort::Title, false), ["aurora", "clock", "ocean"]);
        assert_eq!(by(Sort::Title, true), ["ocean", "clock", "aurora"]);
        assert_eq!(by(Sort::Added, false), ["ocean", "clock", "aurora"]);
        assert_eq!(by(Sort::Favourite, false), ["aurora", "clock", "ocean"]);
        assert_eq!(by(Sort::Kind, false), ["aurora", "ocean", "clock"]);
        assert_eq!(by(Sort::Used, false), ["ocean", "clock", "aurora"]);
    }

    #[test]
    fn tags_are_cleaned() {
        assert_eq!(clean_tags(["Calm", " calm ", "#Blue  Sky", "", "a,b"]), ["calm", "blue sky", "a b"]);
        assert_eq!(clean_tags((0..50).map(|i| i.to_string())).len(), MAX_TAGS);
        assert_eq!(clean_tag(&"x".repeat(99)).unwrap().len(), 30);
        assert_eq!(all_tags(&entries()), [("calm".into(), 2), ("blue".into(), 1)]);
    }
}
