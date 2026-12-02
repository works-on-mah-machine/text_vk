use crate::buffer::edit_ops::build_search_regex;
use crate::buffer::selection::{Region, SelectionSet};
use crate::buffer::storage::TextStorage;
use crate::buffer::Document;
use rayon::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub query: String,
    pub replace: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub wrap_around: bool,
    pub in_selection: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            query: String::new(),
            replace: String::new(),
            case_sensitive: false,
            whole_word: false,
            use_regex: false,
            wrap_around: true,
            in_selection: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileSearchMatch {
    pub path: PathBuf,
    pub line_1based: usize,
    pub col_1based: usize,
    pub preview: String,
}

#[derive(Debug, Clone)]
pub struct ReplaceInFilesSummary {
    pub files_modified: usize,
    pub total_replacements: usize,
    pub modified_paths: Vec<PathBuf>,
}

/// Find matches overlapping `[start_char, end_char)` in O(window) time, clamped to at most 256K chars.
/// Ideal for per-frame editor viewport highlighting regardless of total file size.
pub fn find_matches_in_char_range(
    doc: &Document,
    opts: &SearchOptions,
    start_char: usize,
    end_char: usize,
    limit: usize,
) -> Result<Vec<(usize, usize)>, String> {
    if opts.query.is_empty() || start_char >= end_char {
        return Ok(Vec::new());
    }
    let re = build_search_regex(&opts.query, opts.case_sensitive, opts.whole_word, opts.use_regex)?;
    let total_chars = doc.rope.len_chars();
    let sc = start_char.min(total_chars);
    let ec = end_char.min(total_chars).min(sc.saturating_add(256 * 1024));
    if sc >= ec {
        return Ok(Vec::new());
    }
    let win = doc.rope.slice_string(sc, ec);
    let mut out = Vec::new();
    let mut last_byte = 0usize;
    let mut last_char = sc;
    for m in re.find_iter(&win) {
        if m.start() == m.end() {
            continue;
        }
        last_char += win[last_byte..m.start()].chars().count();
        let cs = last_char;
        let match_chars = win[m.start()..m.end()].chars().count();
        let ce = cs + match_chars;
        last_byte = m.end();
        last_char = ce;
        out.push((cs, ce));
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

/// Find all char ranges matching `opts` in `doc`. Capped at `limit` for instant UI responsiveness.
pub fn find_all_matches(
    doc: &Document,
    opts: &SearchOptions,
    limit: usize,
) -> Result<Vec<(usize, usize)>, String> {
    if opts.query.is_empty() {
        return Ok(Vec::new());
    }
    let re = build_search_regex(&opts.query, opts.case_sensitive, opts.whole_word, opts.use_regex)?;
    if doc.rope.is_mmap() && doc.rope.len_bytes() > 64 * 1024 * 1024 {
        // On multi-GB mapped files, scan only a bounded window around scroll position for highlight overlays
        let start_line = (doc.scroll_line.floor() as usize).saturating_sub(50);
        let end_line = (start_line + 200).min(doc.rope.len_lines());
        let sc = doc.rope.line_to_char(start_line);
        let ec = if end_line < doc.rope.len_lines() {
            doc.rope.line_to_char(end_line)
        } else {
            doc.rope.len_chars()
        };
        return find_matches_in_char_range(doc, opts, sc, ec, limit);
    }

    let full = doc.rope.to_string_lossy();
    let mut out = Vec::new();
    let mut last_byte = 0usize;
    let mut last_char = 0usize;
    for m in re.find_iter(&full) {
        if m.start() == m.end() {
            continue;
        }
        last_char += full[last_byte..m.start()].chars().count();
        let cs = last_char;
        let ce = cs + full[m.start()..m.end()].chars().count();
        last_byte = m.end();
        last_char = ce;
        out.push((cs, ce));
        if out.len() >= limit {
            break;
        }
    }
    Ok(out)
}

pub fn find_next_in_doc(
    doc: &mut Document,
    opts: &SearchOptions,
    forward: bool,
) -> Result<Option<(usize, usize)>, String> {
    let re = build_search_regex(&opts.query, opts.case_sensitive, opts.whole_word, opts.use_regex)?;
    let primary = doc.selection.primary_region();

    if let TextStorage::Mmap(ref mmap) = doc.rope {
        let from_char = if forward {
            primary.end()
        } else {
            primary.start()
        };
        let target = mmap.search_next_chunked(&re, from_char, forward, opts.wrap_around);
        if let Some((s, e)) = target {
            doc.selection = SelectionSet::single(s, e);
        }
        return Ok(target);
    }

    let matches = find_all_matches(doc, opts, 20_000)?;
    if matches.is_empty() {
        return Ok(None);
    }
    let target = if forward {
        let anchor = primary.end();
        matches
            .iter()
            .copied()
            .find(|&(s, _)| s >= anchor)
            .or_else(|| if opts.wrap_around { Some(matches[0]) } else { None })
    } else {
        let anchor = primary.start();
        matches
            .iter()
            .rev()
            .copied()
            .find(|&(_, e)| e <= anchor)
            .or_else(|| {
                if opts.wrap_around {
                    matches.last().copied()
                } else {
                    None
                }
            })
    };

    if let Some((s, e)) = target {
        doc.selection = SelectionSet::single(s, e);
    }
    Ok(target)
}

pub fn replace_current_and_next(doc: &mut Document, opts: &SearchOptions) -> Result<bool, String> {
    let re = build_search_regex(&opts.query, opts.case_sensitive, opts.whole_word, opts.use_regex)?;
    let primary = doc.selection.primary_region();
    if !primary.is_empty() {
        let selected = doc.rope.slice_string(primary.start(), primary.end());
        if let Some(m) = re.find(&selected) {
            if m.start() == 0 && m.end() == selected.len() {
                let replacement = if opts.use_regex {
                    let mut dst = String::new();
                    if let Some(caps) = re.captures(&selected) {
                        caps.expand(&opts.replace, &mut dst);
                    }
                    dst
                } else {
                    opts.replace.clone()
                };
                doc.apply_edits(
                    vec![(primary.start(), primary.end(), replacement.clone())],
                    Some(SelectionSet::single(
                        primary.start(),
                        primary.start() + replacement.chars().count(),
                    )),
                    None,
                );
                let _ = find_next_in_doc(doc, opts, true)?;
                return Ok(true);
            }
        }
    }
    Ok(find_next_in_doc(doc, opts, true)?.is_some())
}

pub fn find_all_and_select(doc: &mut Document, opts: &SearchOptions) -> Result<usize, String> {
    let matches = find_all_matches(doc, opts, 5_000)?;
    if matches.is_empty() {
        return Ok(0);
    }
    let count = matches.len();
    let regions = matches
        .into_iter()
        .map(|(s, e)| Region::new(s, e))
        .collect();
    doc.selection = SelectionSet {
        regions,
        primary: 0,
    };
    doc.selection.normalize();
    Ok(count)
}

/// Multi-threaded local Find in Files (Sublime `Ctrl+Shift+F`).
pub fn search_in_folder(
    root: &Path,
    opts: &SearchOptions,
    max_results: usize,
) -> Result<Vec<FileSearchMatch>, String> {
    let re = build_search_regex(&opts.query, opts.case_sensitive, opts.whole_word, opts.use_regex)?;
    let files = collect_searchable_files(root);

    let mut matches: Vec<FileSearchMatch> = files
        .par_iter()
        .flat_map(|path| {
            let Ok(bytes) = fs::read(path) else {
                return Vec::new();
            };
            if bytes.iter().take(1024).any(|&b| b == 0) {
                return Vec::new();
            }
            let Ok(text) = std::str::from_utf8(&bytes) else {
                return Vec::new();
            };
            let mut local = Vec::new();
            for (idx, line) in text.lines().enumerate() {
                if let Some(m) = re.find(line) {
                    local.push(FileSearchMatch {
                        path: path.clone(),
                        line_1based: idx + 1,
                        col_1based: line[..m.start()].chars().count() + 1,
                        preview: line.chars().take(180).collect(),
                    });
                    if local.len() >= 100 {
                        break;
                    }
                }
            }
            local
        })
        .collect();

    matches.sort_by(|a, b| a.path.cmp(&b.path).then(a.line_1based.cmp(&b.line_1based)));
    matches.truncate(max_results);
    Ok(matches)
}

/// Local mass Replace in Files across a workspace folder.
pub fn replace_in_folder(
    root: &Path,
    opts: &SearchOptions,
) -> Result<ReplaceInFilesSummary, String> {
    let re = build_search_regex(&opts.query, opts.case_sensitive, opts.whole_word, opts.use_regex)?;
    let files = collect_searchable_files(root);

    let results: Vec<(PathBuf, usize)> = files
        .par_iter()
        .filter_map(|path| {
            let bytes = fs::read(path).ok()?;
            if bytes.iter().take(1024).any(|&b| b == 0) {
                return None;
            }
            let text = std::str::from_utf8(&bytes).ok()?;
            let mut count = 0usize;
            let out = re.replace_all(text, |caps: &regex::Captures| {
                count += 1;
                if opts.use_regex {
                    let mut dst = String::new();
                    caps.expand(&opts.replace, &mut dst);
                    dst
                } else {
                    opts.replace.clone()
                }
            });
            if count > 0 {
                if fs::write(path, out.as_bytes()).is_ok() {
                    return Some((path.clone(), count));
                }
            }
            None
        })
        .collect();

    let total_replacements: usize = results.iter().map(|(_, c)| *c).sum();
    let modified_paths: Vec<PathBuf> = results.into_iter().map(|(p, _)| p).collect();
    Ok(ReplaceInFilesSummary {
        files_modified: modified_paths.len(),
        total_replacements,
        modified_paths,
    })
}

fn collect_searchable_files(root: &Path) -> Vec<PathBuf> {
    WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !(e.file_type().is_dir()
                && (name == ".git" || name == "target" || name == "node_modules"))
        })
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter(|e| {
            e.metadata()
                .map(|m| m.len() <= 10 * 1024 * 1024)
                .unwrap_or(false)
        })
        .map(|e| e.into_path())
        .collect()
}
