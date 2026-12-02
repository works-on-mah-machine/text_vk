pub mod symbols;

use crate::buffer::Document;
use eframe::egui::Color32;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, HighlightState, Highlighter, Style, Theme, ThemeSet};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

const CHECKPOINT_STRIDE: usize = 64;

#[derive(Debug, Clone)]
pub struct StyledSpan {
    pub text: String,
    pub fg: Color32,
    pub bold: bool,
    pub italic: bool,
}

pub struct SyntaxEngine {
    pub syntax_set: SyntaxSet,
    pub theme_set: ThemeSet,
    pub theme_names: Vec<String>,
    pub active_theme_name: String,
}

impl Default for SyntaxEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl SyntaxEngine {
    pub fn new() -> Self {
        let mut syntax_set = SyntaxSet::load_defaults_newlines();
        let mut theme_set = ThemeSet::load_defaults();

        if let Some(pkg_dir) = packages_dir() {
            if pkg_dir.is_dir() {
                let mut builder = syntax_set.into_builder();
                let _ = builder.add_from_folder(&pkg_dir, true);
                syntax_set = builder.build();
                let _ = theme_set.add_from_folder(&pkg_dir);
            }
        }

        let mut theme_names: Vec<String> = theme_set.themes.keys().cloned().collect();
        theme_names.sort();
        let active_theme_name = if theme_set.themes.contains_key("base16-ocean.dark") {
            "base16-ocean.dark".to_string()
        } else {
            theme_names
                .first()
                .cloned()
                .unwrap_or_else(|| "InspiredGitHub".to_string())
        };
        Self {
            syntax_set,
            theme_set,
            theme_names,
            active_theme_name,
        }
    }

    pub fn active_theme(&self) -> &Theme {
        self.theme_set
            .themes
            .get(&self.active_theme_name)
            .or_else(|| self.theme_set.themes.values().next())
            .expect("syntect default themes should be non-empty")
    }

    pub fn resolve_syntax(&self, doc: &Document) -> &SyntaxReference {
        if let Some(ref name) = doc.syntax_override {
            if let Some(s) = self.syntax_set.find_syntax_by_name(name) {
                return s;
            }
        }
        if let Some(ref path) = doc.path {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if let Some(s) = self.syntax_set.find_syntax_by_extension(ext) {
                    return s;
                }
            }
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if let Some(s) = self.syntax_set.find_syntax_by_token(name) {
                    return s;
                }
            }
        }
        // Fallback first-line detection
        if doc.rope.len_lines() > 0 {
            let first_line: String = doc.rope.line_string(0).chars().take(128).collect();
            if let Some(s) = self.syntax_set.find_syntax_by_first_line(&first_line) {
                return s;
            }
        }
        self.syntax_set.find_syntax_plain_text()
    }

    pub fn block_comment_for(&self, doc: &Document) -> (&'static str, &'static str) {
        let syn_name = self.resolve_syntax(doc).name.to_lowercase();
        let ext = doc
            .path
            .as_deref()
            .and_then(Path::extension)
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        if syn_name.contains("html")
            || syn_name.contains("xml")
            || syn_name.contains("markdown")
            || matches!(ext.as_str(), "html" | "htm" | "xml" | "svg" | "md")
        {
            ("<!--", "-->")
        } else if syn_name.contains("python") || ext == "py" {
            ("\"\"\"", "\"\"\"")
        } else if syn_name.contains("lua") || ext == "lua" {
            ("--[[", "]]")
        } else {
            ("/*", "*/")
        }
    }

    pub fn syntax_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .syntax_set
            .syntaxes()
            .iter()
            .map(|s| s.name.clone())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn comment_prefix_for(&self, doc: &Document) -> &'static str {
        let syn_name = self.resolve_syntax(doc).name.to_lowercase();
        let ext = doc
            .path
            .as_deref()
            .and_then(Path::extension)
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        if syn_name.contains("python")
            || syn_name.contains("ruby")
            || syn_name.contains("shell")
            || syn_name.contains("bash")
            || syn_name.contains("yaml")
            || syn_name.contains("toml")
            || syn_name.contains("makefile")
            || matches!(ext.as_str(), "py" | "sh" | "bash" | "yml" | "yaml" | "toml" | "rb" | "ps1" | "r")
        {
            "#"
        } else if syn_name.contains("sql") || syn_name.contains("lua") || syn_name.contains("haskell") || matches!(ext.as_str(), "sql" | "lua" | "hs") {
            "--"
        } else if syn_name.contains("html") || syn_name.contains("xml") || matches!(ext.as_str(), "html" | "htm" | "xml" | "svg") {
            "<!--"
        } else if syn_name.contains("lisp") || syn_name.contains("ini") || matches!(ext.as_str(), "ini" | "cfg" | "asm") {
            ";"
        } else if syn_name.contains("batch") || matches!(ext.as_str(), "bat" | "cmd") {
            "REM"
        } else {
            "//"
        }
    }
}

/// Per-document checkpoint cache for fast viewport-local syntax highlighting.
pub struct DocumentSyntaxCache {
    pub doc_id: u64,
    pub edit_version: u64,
    pub syntax_name: String,
    pub theme_name: String,
    checkpoints: Vec<(ParseState, HighlightState)>,
    highlighted_lines: HashMap<usize, Vec<StyledSpan>>,
}

impl DocumentSyntaxCache {
    pub fn new(doc_id: u64) -> Self {
        Self {
            doc_id,
            edit_version: 0,
            syntax_name: String::new(),
            theme_name: String::new(),
            checkpoints: Vec::new(),
            highlighted_lines: HashMap::new(),
        }
    }

    pub fn invalidate_if_needed(&mut self, doc: &Document, syntax_name: &str, theme_name: &str) {
        if self.edit_version != doc.edit_version
            || self.syntax_name != syntax_name
            || self.theme_name != theme_name
        {
            self.edit_version = doc.edit_version;
            self.syntax_name = syntax_name.to_string();
            self.theme_name = theme_name.to_string();
            self.checkpoints.clear();
            self.highlighted_lines.clear();
        }
    }

    /// Highlight a visible window `start_line..end_line` with checkpoint reuse.
    /// In large-file mode, skips scanning from line 0 when far down the file so scrolling stays O(viewport).
    pub fn highlight_range(
        &mut self,
        doc: &Document,
        engine: &SyntaxEngine,
        start_line: usize,
        end_line: usize,
        default_fg: Color32,
    ) -> HashMap<usize, Vec<StyledSpan>> {
        let syntax = engine.resolve_syntax(doc);
        let theme = engine.active_theme();
        self.invalidate_if_needed(doc, &syntax.name, &engine.active_theme_name);

        let total = doc.rope.len_lines();
        let end_line = end_line.min(total);
        if start_line >= end_line {
            return HashMap::new();
        }

        // Fast check: if all requested lines are already cached, return directly.
        if (start_line..end_line).all(|l| self.highlighted_lines.contains_key(&l)) {
            let mut out = HashMap::with_capacity(end_line - start_line);
            for l in start_line..end_line {
                if let Some(spans) = self.highlighted_lines.get(&l) {
                    if !spans.is_empty() {
                        out.insert(l, spans.clone());
                    }
                }
            }
            return out;
        }

        let highlighter = Highlighter::new(theme);
        const MAX_SYNTAX_LINE_CHARS: usize = 16_384;

        let line_char_len = |line_idx: usize| -> usize {
            let s = doc.rope.line_to_char(line_idx);
            let e = if line_idx + 1 < total {
                doc.rope.line_to_char(line_idx + 1)
            } else {
                doc.rope.len_chars()
            };
            e.saturating_sub(s)
        };

        // Large-file fast mode: highlight locally from ~40 lines above viewport without scanning from 0
        if doc.is_large_file && start_line > 500 {
            let local_start = start_line.saturating_sub(40);
            let mut h = HighlightLines::new(syntax, theme);
            let mut out = HashMap::with_capacity(end_line - start_line);
            for l in local_start..end_line {
                if line_char_len(l) > MAX_SYNTAX_LINE_CHARS {
                    // Ultra-long single line (e.g. minified JSON or repeated Replace All): skip syntax parse to keep O(viewport)
                    self.highlighted_lines.insert(l, Vec::new());
                    continue;
                }
                let line_str = doc.rope.line_string(l);
                let spans = match h.highlight_line(&line_str, &engine.syntax_set) {
                    Ok(ranges) => convert_ranges(&ranges, default_fg),
                    Err(_) => vec![StyledSpan {
                        text: line_str,
                        fg: default_fg,
                        bold: false,
                        italic: false,
                    }],
                };
                if l >= start_line {
                    out.insert(l, spans.clone());
                }
                self.highlighted_lines.insert(l, spans);
            }
            return out;
        }

        // Standard checkpointed incremental parsing
        if self.checkpoints.is_empty() {
            self.checkpoints.push((
                ParseState::new(syntax),
                HighlightState::new(&highlighter, ScopeStack::new()),
            ));
        }

        let needed_ckpt = start_line / CHECKPOINT_STRIDE;
        let mut cur_ckpt = self.checkpoints.len() - 1;
        let (mut parse_state, mut hl_state) = self.checkpoints[cur_ckpt].clone();

        while cur_ckpt < needed_ckpt {
            let from_l = cur_ckpt * CHECKPOINT_STRIDE;
            let to_l = ((cur_ckpt + 1) * CHECKPOINT_STRIDE).min(total);
            for l in from_l..to_l {
                if line_char_len(l) > MAX_SYNTAX_LINE_CHARS {
                    continue;
                }
                let line_str = doc.rope.line_string(l);
                if let Ok(ops) = parse_state.parse_line(&line_str, &engine.syntax_set) {
                    let _ = syntect::highlighting::HighlightIterator::new(
                        &mut hl_state,
                        &ops[..],
                        &line_str,
                        &highlighter,
                    )
                    .count();
                }
            }
            cur_ckpt += 1;
            self.checkpoints.push((parse_state.clone(), hl_state.clone()));
        }

        let mut parse_from = needed_ckpt * CHECKPOINT_STRIDE;
        let (mut p_state, mut h_state) = self.checkpoints[needed_ckpt].clone();

        // Advance from checkpoint to end_line, caching spans along the way
        while parse_from < end_line {
            let spans = if line_char_len(parse_from) > MAX_SYNTAX_LINE_CHARS {
                Vec::new()
            } else {
                let line_str = doc.rope.line_string(parse_from);
                if let Ok(ops) = p_state.parse_line(&line_str, &engine.syntax_set) {
                    let iter = syntect::highlighting::HighlightIterator::new(
                        &mut h_state,
                        &ops[..],
                        &line_str,
                        &highlighter,
                    );
                    let vec: Vec<(Style, &str)> = iter.collect();
                    convert_ranges(&vec, default_fg)
                } else {
                    vec![StyledSpan {
                        text: line_str,
                        fg: default_fg,
                        bold: false,
                        italic: false,
                    }]
                }
            };
            self.highlighted_lines.insert(parse_from, spans);
            parse_from += 1;

            if parse_from % CHECKPOINT_STRIDE == 0 && parse_from / CHECKPOINT_STRIDE == self.checkpoints.len() {
                self.checkpoints.push((p_state.clone(), h_state.clone()));
            }
        }

        // Prevent unbounded cache growth on huge scrolls
        if self.highlighted_lines.len() > 4000 {
            let keep_min = start_line.saturating_sub(400);
            let keep_max = end_line + 400;
            self.highlighted_lines.retain(|&k, _| k >= keep_min && k <= keep_max);
        }

        let mut out = HashMap::with_capacity(end_line - start_line);
        for l in start_line..end_line {
            if let Some(spans) = self.highlighted_lines.get(&l) {
                if !spans.is_empty() {
                    out.insert(l, spans.clone());
                }
            }
        }
        out
    }
}

fn packages_dir() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("TextVK").join("Packages"))
}

fn convert_ranges(ranges: &[(Style, &str)], _default_fg: Color32) -> Vec<StyledSpan> {
    ranges
        .iter()
        .map(|(style, text)| {
            let fg = Color32::from_rgb(style.foreground.r, style.foreground.g, style.foreground.b);
            StyledSpan {
                text: (*text).trim_end_matches(&['\r', '\n'][..]).to_string(),
                fg,
                bold: style.font_style.contains(FontStyle::BOLD),
                italic: style.font_style.contains(FontStyle::ITALIC),
            }
        })
        .collect()
}
