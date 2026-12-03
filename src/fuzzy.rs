//! Fast fuzzy matching and workspace source indexing (inspired by RAD Debugger listers).
use gpui::{HighlightStyle, SharedString, StyledText};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct FuzzyMatch {
    pub score: i32,
    pub positions: Vec<usize>,
}

/// Pre-lowercased fuzzy matcher to avoid per-candidate query allocations.
pub struct FuzzyMatcher {
    q_chars: Vec<char>,
}

impl FuzzyMatcher {
    pub fn new(query: &str) -> Self {
        let q_chars = query
            .trim()
            .chars()
            .flat_map(char::to_lowercase)
            .collect();
        Self { q_chars }
    }

    pub fn is_empty(&self) -> bool {
        self.q_chars.is_empty()
    }

    pub fn score(&self, candidate: &str) -> Option<FuzzyMatch> {
        if self.q_chars.is_empty() {
            return Some(FuzzyMatch {
                score: 0,
                positions: Vec::new(),
            });
        }
        // Fast zero-allocation subsequence pre-check.
        let mut qi = 0;
        for ch in candidate.chars() {
            let lower = ch.to_lowercase().next().unwrap_or(ch);
            if lower == self.q_chars[qi] {
                qi += 1;
                if qi == self.q_chars.len() {
                    break;
                }
            }
        }
        if qi != self.q_chars.len() {
            return None;
        }

        let filename_start = candidate.rfind('/').map(|i| i + 1).unwrap_or(0);
        // Score both full path and filename-only (preferring filename match if it matches).
        let full = self.score_from(candidate, 0, filename_start);
        if filename_start > 0 {
            if let Some(fname_match) = self.score_from(candidate, filename_start, filename_start) {
                if full.as_ref().is_none_or(|f| fname_match.score >= f.score) {
                    return Some(fname_match);
                }
            }
        }
        full
    }

    fn score_from(&self, candidate: &str, start_byte: usize, filename_start: usize) -> Option<FuzzyMatch> {
        let mut qi = 0;
        let mut positions = Vec::with_capacity(self.q_chars.len());
        let mut score: i32 = 0;
        let mut prev_match_ci: Option<usize> = None;
        let mut prev_char: Option<char> = if start_byte > 0 {
            candidate[..start_byte].chars().next_back()
        } else {
            None
        };

        for (ci, (rel_idx, orig)) in candidate[start_byte..].char_indices().enumerate() {
            let byte_idx = start_byte + rel_idx;
            let lower = orig.to_lowercase().next().unwrap_or(orig);
            if qi < self.q_chars.len() && lower == self.q_chars[qi] {
                positions.push(byte_idx);
                let mut bonus = 10;
                if byte_idx >= filename_start {
                    bonus += 15;
                }
                if byte_idx == filename_start || byte_idx == 0 {
                    bonus += 25;
                } else if let Some(prev) = prev_char {
                    if matches!(prev, '/' | '\\' | '_' | '-' | '.' | ' ') {
                        bonus += 18;
                    } else if orig.is_uppercase() && prev.is_lowercase() {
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
                if qi == self.q_chars.len() {
                    break;
                }
            }
            prev_char = Some(orig);
        }

        if qi == self.q_chars.len() {
            score -= (candidate.len() as i32) / 4;
            Some(FuzzyMatch { score, positions })
        } else {
            None
        }
    }
}

/// Fuzzy-match `query` against `candidate` (case-insensitive ASCII/UTF-8),
/// returning a score and byte-index positions of matched characters for highlighting.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<FuzzyMatch> {
    FuzzyMatcher::new(query).score(candidate)
}

/// Render `text` with matched byte positions highlighted in the theme's accent color.
pub fn highlighted_text(text: &str, positions: &[usize], accent: gpui::Rgba) -> StyledText {
    if positions.is_empty() {
        return StyledText::new(SharedString::from(text.to_owned()));
    }
    let style = HighlightStyle {
        color: Some(accent.into()),
        font_weight: Some(gpui::FontWeight::BOLD),
        ..Default::default()
    };
    let mut spans: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for &byte_idx in positions {
        if let Some(ch) = text.get(byte_idx..).and_then(|s| s.chars().next()) {
            let end = byte_idx + ch.len_utf8();
            if let Some(last) = spans.last_mut().filter(|(r, _)| r.end == byte_idx) {
                last.0.end = end;
            } else {
                spans.push((byte_idx..end, style));
            }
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
    let mut seen = std::collections::HashSet::new();
    let cwd = std::env::current_dir()
        .and_then(|p| p.canonicalize())
        .unwrap_or_default();

    // Canonicalize roots once and skip roots that are subdirectories of another root.
    let mut canon_roots: Vec<PathBuf> = roots
        .iter()
        .filter_map(|r| r.canonicalize().ok())
        .collect();
    canon_roots.sort();
    canon_roots.dedup();
    let mut pruned_roots: Vec<PathBuf> = Vec::new();
    for r in canon_roots {
        if !pruned_roots.iter().any(|parent| r.starts_with(parent)) {
            pruned_roots.push(r);
        }
    }

    fn walk(
        dir: &Path,
        cwd: &Path,
        depth: usize,
        max_files: usize,
        seen: &mut std::collections::HashSet<PathBuf>,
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
                if !path.extension().is_some_and(|e| e == "java") {
                    continue;
                }
                if !seen.insert(path.clone()) {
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

    for root in &pruned_roots {
        walk(root, &cwd, 0, max_files, &mut seen, &mut results);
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
