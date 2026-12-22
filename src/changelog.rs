//! Release notes embedded from CHANGELOG.md, shown once after an update.

use crate::chrome;

const CHANGELOG: &str = include_str!("../CHANGELOG.md");
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const SEEN_FILE: &str = "seen-version";
const HISTORY_LIMIT: usize = 8;

pub type Version = (u32, u32, u32);

pub fn parse_version(text: &str) -> Option<Version> {
    let mut parts = text.trim().split('.').map(|part| part.parse().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

struct Release<'a> {
    version: Version,
    heading: &'a str,
    notes: Vec<&'a str>,
}

/// Released versions in file order (newest first); the unreleased section is skipped.
fn releases(source: &str) -> Vec<Release<'_>> {
    let mut releases: Vec<Release> = Vec::new();
    let mut inside = false;
    for line in source.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            let heading = heading.trim();
            let number = heading.split_whitespace().next().unwrap_or_default();
            inside = match parse_version(number) {
                Some(version) => {
                    releases.push(Release {
                        version,
                        heading,
                        notes: Vec::new(),
                    });
                    true
                }
                None => false,
            };
        } else if inside && let Some(note) = line.trim().strip_prefix("- ") {
            releases.last_mut().unwrap().notes.push(note.trim());
        }
    }
    releases
}

fn format(releases: &[&Release]) -> String {
    releases
        .iter()
        .map(|release| {
            let notes: Vec<_> = release
                .notes
                .iter()
                .map(|note| format!("•  {note}"))
                .collect();
            format!("Versi {}\n{}", release.heading, notes.join("\n"))
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Notes for versions newer than `seen`, up to and including `current`.
fn notes_between(source: &str, seen: Option<Version>, current: Version) -> String {
    let releases = releases(source);
    let newer: Vec<_> = releases
        .iter()
        .filter(|release| {
            release.version <= current && seen.is_none_or(|seen| release.version > seen)
        })
        .take(HISTORY_LIMIT)
        .collect();
    format(&newer)
}

/// The latest releases, for the history menu item.
pub fn history() -> String {
    let current = parse_version(CURRENT).unwrap_or_default();
    notes_between(CHANGELOG, None, current)
}

/// Returns the notes to show once after an update, and remembers that they were shown.
/// A fresh install (no earlier preferences) records the version silently.
pub fn pending_notes() -> Option<String> {
    let file = chrome::preference_file(SEEN_FILE)?;
    let seen = std::fs::read_to_string(&file).ok();
    let seen = seen.as_deref().map(str::trim);
    if seen == Some(CURRENT) {
        return None;
    }
    let upgraded = seen.is_some()
        || file.parent().is_some_and(|dir| {
            ["language", "theme", "recent-pdfs.dat"]
                .iter()
                .any(|name| dir.join(name).exists())
        });
    let _ = chrome::save_preference(SEEN_FILE, CURRENT);
    if !upgraded {
        return None;
    }
    let notes = notes_between(
        CHANGELOG,
        seen.and_then(parse_version),
        parse_version(CURRENT)?,
    );
    (!notes.is_empty()).then_some(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_version_has_release_notes() {
        let current = parse_version(CURRENT).unwrap();
        let release = releases(CHANGELOG)
            .into_iter()
            .find(|release| release.version == current);
        assert!(
            release.is_some_and(|release| !release.notes.is_empty()),
            "CHANGELOG.md needs notes for {CURRENT}"
        );
    }

    #[test]
    fn shows_only_versions_after_the_seen_one() {
        let source = "## Belum dirilis\n- later\n\n## 0.2.0 (x)\n- b\n\n## 0.1.10 (y)\n- a\n\n## 0.1.9 (z)\n- old\n";
        let notes = notes_between(source, parse_version("0.1.9"), (0, 2, 0));
        assert_eq!(notes, "Versi 0.2.0 (x)\n•  b\n\nVersi 0.1.10 (y)\n•  a");
        assert!(notes_between(source, parse_version("0.2.0"), (0, 2, 0)).is_empty());
    }
}
