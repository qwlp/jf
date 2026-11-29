//! Fast fuzzy matching and workspace source indexing (inspired by RAD Debugger listers).
use gpui::{HighlightStyle, SharedString, StyledText};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct FuzzyMatch {
    pub score: i32,
    pub positions: Vec<usize>,
}

/// Fuzzy-match `query` against `candidate` (case-insensitive ASCII/UTF-8),
/// returning a score and byte-index positions of matched characters for highlighting.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<FuzzyMatch> {
    let query = query.trim();
    if query.is_empty() {
        return Some(FuzzyMatch {
            score: 0,
            positions: Vec::new(),
        });
    }
    let q_chars: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let c_chars: Vec<(usize, char, char)> = candidate
        .char_indices()
        .map(|(byte_idx, ch)| (byte_idx, ch, ch.to_lowercase().next().unwrap_or(ch)))
        .collect();

    let mut qi = 0;
    let mut positions = Vec::with_capacity(q_chars.len());
    let mut score: i32 = 0;
    let mut prev_match_ci: Option<usize> = None;

    // Locate filename boundary so matches in the filename score much higher than directory matches.
    let filename_start = candidate.rfind('/').map(|i| i + 1).unwrap_or(0);

    for (ci, &(byte_idx, orig, lower)) in c_chars.iter().enumerate() {
        if qi < q_chars.len() && lower == q_chars[qi] {
            positions.push(byte_idx);
            let mut bonus = 10;
            if byte_idx >= filename_start {
                bonus += 15;
            }
            if byte_idx == filename_start || byte_idx == 0 {
                bonus += 25;
            } else if ci > 0 {
                let prev = c_chars[ci - 1].1;
                if matches!(prev, '/' | '\\' | '_' | '-' | '.' | ' ') {
                    bonus += 18;
                } else if orig.is_uppercase() && prev.is_lowercase() {
                    // CamelCase word boundary
                    bonus += 16;
                }
            }
            if let Some(prev_ci) = prev_match_ci {
                if ci == prev_ci + 1 {
                    bonus += 20;
                } else {
                    bonus -= ((ci - prev_ci) as i32).min(10);
                }
            }
            score += bonus;
            prev_match_ci = Some(ci);
            qi += 1;
        }
    }

    if qi == q_chars.len() {
        // Prefer shorter candidates on ties.
        score -= (candidate.len() as i32) / 4;
        Some(FuzzyMatch { score, positions })
    } else {
        None
    }
}

/// Render `text` with matched byte positions highlighted in the theme's accent color.
pub fn highlighted_text(text: &str, positions: &[usize], accent: gpui::Rgba) -> StyledText {
    if positions.is_empty() {
        return StyledText::new(SharedString::from(text.to_owned()));
    }
    let mut spans = Vec::with_capacity(positions.len());
    for &byte_idx in positions {
        if let Some(ch) = text.get(byte_idx..).and_then(|s| s.chars().next()) {
            let end = byte_idx + ch.len_utf8();
            spans.push((
                byte_idx..end,
                HighlightStyle {
                    color: Some(accent.into()),
                    font_weight: Some(gpui::FontWeight::BOLD),
                    ..Default::default()
                },
            ));
        }
    }
    StyledText::new(SharedString::from(text.to_owned())).with_highlights(spans)
}

#[derive(Clone, Debug)]
pub struct IndexedFile {
    pub path: PathBuf,
    pub display: String,
    pub name: String,
    pub dir: String,
}

const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".jf",
    "target",
    "build",
    "dist",
    "node_modules",
    "__pycache__",
    ".gradle",
    ".idea",
    "vendor",
];

/// Recursively collect source files under `roots` (capped for responsiveness).
pub fn index_workspace_files(roots: &[PathBuf], max_files: usize) -> Vec<IndexedFile> {
    let mut results = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let cwd = std::env::current_dir().unwrap_or_default();

    fn walk(
        dir: &Path,
        cwd: &Path,
        depth: usize,
        max_files: usize,
        seen: &mut std::collections::BTreeSet<PathBuf>,
        out: &mut Vec<IndexedFile>,
    ) {
        if depth > 12 || out.len() >= max_files {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            if out.len() >= max_files {
                break;
            }
            let name_os = entry.file_name();
            let name = name_os.to_string_lossy();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if ft.is_dir() {
                if name.starts_with('.') || IGNORED_DIRS.contains(&name.as_ref()) {
                    continue;
                }
                walk(&path, cwd, depth + 1, max_files, seen, out);
            } else if ft.is_file() {
                let is_java = path.extension().is_some_and(|e| e == "java");
                if !is_java {
                    continue;
                }
                let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
                if !seen.insert(canonical) {
                    continue;
                }
                let display = path
                    .strip_prefix(cwd)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned();
                let dir_str = Path::new(&display)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                out.push(IndexedFile {
                    path,
                    display,
                    name: name.into_owned(),
                    dir: dir_str,
                });
            }
        }
    }

    for root in roots {
        if root.exists() {
            walk(root, &cwd, 0, max_files, &mut seen, &mut results);
        }
    }
    results.sort_by(|a, b| a.display.cmp(&b.display));
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_prefers_filename_and_camel_case() {
        let a = fuzzy_match("gw", "examples/GsonWorkload.java").unwrap();
        let b = fuzzy_match("gw", "examples/large/gson/working/Test.java").unwrap();
        assert!(a.score > b.score);
        assert_eq!(a.positions.len(), 2);
    }

    #[test]
    fn fuzzy_rejects_non_matching() {
        assert!(fuzzy_match("xyz", "Demo.java").is_none());
    }
}
