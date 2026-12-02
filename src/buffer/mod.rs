pub mod edit_ops;
pub mod history;
pub mod selection;
pub mod storage;

use crate::buffer::history::History;
use crate::buffer::selection::SelectionSet;
use crate::buffer::storage::{MmapStorage, TextStorage, MMAP_THRESHOLD_BYTES};
use encoding_rs::{Encoding, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1252};
use ropey::Rope;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const LARGE_FILE_THRESHOLD_BYTES: usize = 20 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EolKind {
    Crlf,
    Lf,
    Cr,
}

impl EolKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            EolKind::Crlf => "\r\n",
            EolKind::Lf => "\n",
            EolKind::Cr => "\r",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            EolKind::Crlf => "CRLF",
            EolKind::Lf => "LF",
            EolKind::Cr => "CR",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Windows1252,
    Iso8859_1,
}

impl TextEncoding {
    pub fn label(&self) -> &'static str {
        match self {
            TextEncoding::Utf8 => "UTF-8",
            TextEncoding::Utf8Bom => "UTF-8 BOM",
            TextEncoding::Utf16Le => "UTF-16 LE",
            TextEncoding::Utf16Be => "UTF-16 BE",
            TextEncoding::Windows1252 => "Windows-1252",
            TextEncoding::Iso8859_1 => "ISO-8859-1",
        }
    }

    pub fn all() -> &'static [TextEncoding] {
        &[
            TextEncoding::Utf8,
            TextEncoding::Utf8Bom,
            TextEncoding::Utf16Le,
            TextEncoding::Utf16Be,
            TextEncoding::Windows1252,
            TextEncoding::Iso8859_1,
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleToken {
    pub term: String,
    pub style_idx: usize, // 0..5 (5 Notepad++ marker styles)
    pub case_sensitive: bool,
}

#[derive(Debug)]
pub struct Document {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub title: String,
    pub rope: TextStorage,
    pub selection: SelectionSet,
    pub history: History,
    pub encoding: TextEncoding,
    pub eol: EolKind,
    pub tab_size: usize,
    pub use_spaces: bool,
    pub word_wrap: bool,
    pub syntax_override: Option<String>,
    pub bookmarks: BTreeSet<usize>,
    pub folded_lines: BTreeSet<usize>,
    pub style_tokens: Vec<StyleToken>,
    pub read_only: bool,
    pub hex_mode: bool,
    pub tail_mode: bool,
    pub is_preview: bool,
    pub is_large_file: bool,
    pub edit_version: u64,
    pub scroll_line: f32,
    pub scroll_x: f32,
    pub last_modified: Option<SystemTime>,
    pub last_file_size: u64,
}

impl Document {
    pub fn new_untitled(id: u64, title: String) -> Self {
        Self {
            id,
            path: None,
            title,
            rope: TextStorage::default(),
            selection: SelectionSet::caret(0),
            history: History::new(),
            encoding: TextEncoding::Utf8,
            eol: if cfg!(windows) {
                EolKind::Crlf
            } else {
                EolKind::Lf
            },
            tab_size: 4,
            use_spaces: true,
            word_wrap: false,
            syntax_override: None,
            bookmarks: BTreeSet::new(),
            folded_lines: BTreeSet::new(),
            style_tokens: Vec::new(),
            read_only: false,
            hex_mode: false,
            tail_mode: false,
            is_preview: false,
            is_large_file: false,
            edit_version: 1,
            scroll_line: 0.0,
            scroll_x: 0.0,
            last_modified: None,
            last_file_size: 0,
        }
    }

    pub fn from_text(id: u64, title: String, text: &str) -> Self {
        let mut doc = Self::new_untitled(id, title);
        doc.eol = detect_eol(text);
        doc.rope = TextStorage::from_str(text);
        doc.is_large_file = text.len() >= LARGE_FILE_THRESHOLD_BYTES;
        doc.history.mark_saved();
        doc
    }

    pub fn open_from_disk(id: u64, path: &Path) -> Result<Self, String> {
        let meta = fs::metadata(path).ok();
        let file_len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let mut doc = Self::new_untitled(id, title);
        doc.path = Some(path.to_path_buf());
        doc.last_modified = meta.as_ref().and_then(|m| m.modified().ok());
        doc.last_file_size = file_len;

        if file_len >= MMAP_THRESHOLD_BYTES {
            let mmap = MmapStorage::open(path)?;
            let sample_bytes = mmap.byte_slice_bytes(0, 8192);
            let sample = String::from_utf8_lossy(&sample_bytes);
            doc.eol = detect_eol(&sample);
            doc.encoding = if sample_bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
                TextEncoding::Utf8Bom
            } else {
                TextEncoding::Utf8
            };
            doc.rope = TextStorage::Mmap(mmap);
            doc.is_large_file = true;
            doc.detect_indentation();
            doc.history.mark_saved();
            return Ok(doc);
        }

        let bytes = fs::read(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        let (text, encoding) = decode_bytes(&bytes);
        let eol = detect_eol(&text);
        doc.rope = TextStorage::Rope(Rope::from_str(&text));
        doc.encoding = encoding;
        doc.eol = eol;
        doc.is_large_file = bytes.len() >= LARGE_FILE_THRESHOLD_BYTES;
        doc.last_file_size = meta.map(|m| m.len()).unwrap_or(bytes.len() as u64);
        doc.detect_indentation();
        doc.history.mark_saved();
        Ok(doc)
    }

    /// Explicitly open a file using `MmapStorage` regardless of size (useful for testing/benchmarking).
    pub fn open_mmap_forced(id: u64, path: &Path) -> Result<Self, String> {
        let meta = fs::metadata(path).ok();
        let file_len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let mut doc = Self::new_untitled(id, title);
        doc.path = Some(path.to_path_buf());
        let mmap = MmapStorage::open(path)?;
        let sample_bytes = mmap.byte_slice_bytes(0, 8192);
        let sample = String::from_utf8_lossy(&sample_bytes);
        doc.eol = detect_eol(&sample);
        doc.rope = TextStorage::Mmap(mmap);
        doc.is_large_file = true;
        doc.last_modified = meta.as_ref().and_then(|m| m.modified().ok());
        doc.last_file_size = file_len;
        doc.detect_indentation();
        doc.history.mark_saved();
        Ok(doc)
    }

    pub fn save_to_disk(&mut self, target_path: Option<&Path>) -> Result<(), String> {
        let same_path = target_path.is_none()
            || target_path
                .and_then(|tp| self.path.as_ref().map(|sp| sp == tp))
                .unwrap_or(false);

        let path = if let Some(p) = target_path {
            self.path = Some(p.to_path_buf());
            self.title = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.display().to_string());
            p.to_path_buf()
        } else if let Some(ref p) = self.path {
            p.clone()
        } else {
            return Err("No file path specified".to_string());
        };

        let saved_len = match &mut self.rope {
            TextStorage::Mmap(m) => {
                if same_path {
                    m.save_replacing_file(&path)?;
                } else {
                    let f = File::create(&path)
                        .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
                    let mut bw = BufWriter::with_capacity(1024 * 1024, f);
                    m.stream_write_to(&mut bw)
                        .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
                    bw.flush()
                        .map_err(|e| format!("Failed to flush {}: {e}", path.display()))?;
                }
                m.len_bytes() as u64
            }
            TextStorage::Rope(r) => {
                let text = r.to_string();
                let encoded = encode_text(&text, self.encoding);
                fs::write(&path, &encoded)
                    .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
                encoded.len() as u64
            }
        };

        let meta = fs::metadata(&path).ok();
        self.last_modified = meta.as_ref().and_then(|m| m.modified().ok());
        self.last_file_size = meta.map(|m| m.len()).unwrap_or(saved_len);
        self.history.mark_saved();
        self.is_preview = false;
        Ok(())
    }

    pub fn reload_from_disk(&mut self) -> Result<(), String> {
        let Some(ref path) = self.path.clone() else {
            return Err("Document has no path".to_string());
        };
        let meta = fs::metadata(path).ok();
        let file_len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        if file_len >= MMAP_THRESHOLD_BYTES {
            let mmap = MmapStorage::open(path)?;
            let sample_bytes = mmap.byte_slice_bytes(0, 8192);
            let sample = String::from_utf8_lossy(&sample_bytes);
            self.eol = detect_eol(&sample);
            self.rope = TextStorage::Mmap(mmap);
            self.is_large_file = true;
        } else {
            let bytes = fs::read(path).map_err(|e| format!("Reload failed: {e}"))?;
            let (text, encoding) = decode_bytes(&bytes);
            self.rope = TextStorage::Rope(Rope::from_str(&text));
            self.encoding = encoding;
            self.eol = detect_eol(&text);
            self.is_large_file = bytes.len() >= LARGE_FILE_THRESHOLD_BYTES;
        }
        self.selection.clamp(self.rope.len_chars());
        self.history = History::new();
        self.history.mark_saved();
        self.last_modified = meta.as_ref().and_then(|m| m.modified().ok());
        self.last_file_size = file_len;
        self.bump_edit_version();
        Ok(())
    }

    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }

    pub fn bump_edit_version(&mut self) {
        self.edit_version = self.edit_version.wrapping_add(1);
        self.is_large_file =
            self.rope.is_mmap() || self.rope.len_bytes() >= LARGE_FILE_THRESHOLD_BYTES;
    }

    pub fn indent_unit(&self) -> String {
        if self.use_spaces {
            " ".repeat(self.tab_size)
        } else {
            "\t".to_string()
        }
    }

    pub fn display_name(&self) -> String {
        if self.is_dirty() {
            format!("{} •", self.title)
        } else {
            self.title.clone()
        }
    }

    pub fn toggle_bookmark(&mut self, line: usize) {
        if !self.bookmarks.remove(&line) {
            self.bookmarks.insert(line);
        }
    }

    pub fn next_bookmark(&self, current_line: usize) -> Option<usize> {
        self.bookmarks
            .range((current_line + 1)..)
            .next()
            .copied()
            .or_else(|| self.bookmarks.iter().next().copied())
    }

    pub fn prev_bookmark(&self, current_line: usize) -> Option<usize> {
        self.bookmarks
            .range(..current_line)
            .next_back()
            .copied()
            .or_else(|| self.bookmarks.iter().next_back().copied())
    }

    pub fn toggle_fold_at(&mut self, line: usize) {
        if !self.folded_lines.remove(&line) {
            if self.fold_end_line(line).is_some() {
                self.folded_lines.insert(line);
            }
        }
    }

    /// Computes inclusive end line of a foldable block starting at `line` (indent or `{` based).
    pub fn fold_end_line(&self, line: usize) -> Option<usize> {
        let total = self.rope.len_lines();
        if line + 1 >= total {
            return None;
        }
        let cur_ls = self.rope.line_to_char(line);
        let cur_le = self.rope.line_content_end(line);
        let cur_str = self.rope.slice_string(cur_ls, cur_le);
        if cur_str.trim().is_empty() {
            return None;
        }
        let base_indent = indent_width(&cur_str, self.tab_size);
        let mut end_line = line;
        for i in (line + 1)..total.min(line + 2000) {
            let ls = self.rope.line_to_char(i);
            let le = self.rope.line_content_end(i);
            let s = self.rope.slice_string(ls, le);
            if s.trim().is_empty() {
                continue;
            }
            let ind = indent_width(&s, self.tab_size);
            if ind > base_indent {
                end_line = i;
            } else {
                if cur_str.trim_end().ends_with('{') && s.trim_start().starts_with('}') {
                    end_line = i;
                }
                break;
            }
        }
        if end_line > line {
            Some(end_line)
        } else {
            None
        }
    }

    pub fn caret_line_col(&self) -> (usize, usize) {
        let head = self.selection.primary_region().head.min(self.rope.len_chars());
        let line = self.rope.char_to_line(head);
        let col = head - self.rope.line_to_char(line);
        (line, col)
    }

    pub fn goto_line_col(&mut self, line_1based: usize, col_1based: usize) {
        self.history.record_selection_jump(&self.selection);
        let line = line_1based
            .saturating_sub(1)
            .min(self.rope.len_lines().saturating_sub(1));
        let ls = self.rope.line_to_char(line);
        let le = self.rope.line_content_end(line);
        let pos = (ls + col_1based.saturating_sub(1)).min(le);
        self.selection = SelectionSet::caret(pos);
    }

    pub fn jump_back(&mut self) -> bool {
        if let Some(prev) = self.history.selection_history.pop() {
            self.history.selection_redo.push(self.selection.clone());
            self.selection = prev;
            self.selection.clamp(self.rope.len_chars());
            true
        } else {
            false
        }
    }

    pub fn jump_forward(&mut self) -> bool {
        if let Some(next) = self.history.selection_redo.pop() {
            self.history.selection_history.push(self.selection.clone());
            self.selection = next;
            self.selection.clamp(self.rope.len_chars());
            true
        } else {
            false
        }
    }

    pub fn detect_indentation(&mut self) {
        let sample_lines = self.rope.len_lines().min(200);
        let mut tabs = 0usize;
        let mut two_spaces = 0usize;
        let mut four_spaces = 0usize;
        for i in 0..sample_lines {
            let s: String = self.rope.line_string(i).chars().take(16).collect();
            if s.starts_with('\t') {
                tabs += 1;
            } else if s.starts_with("    ") {
                four_spaces += 1;
            } else if s.starts_with("  ") && !s.starts_with("   ") {
                two_spaces += 1;
            }
        }
        if tabs > four_spaces && tabs > two_spaces {
            self.use_spaces = false;
        } else if two_spaces > four_spaces && two_spaces > 2 {
            self.use_spaces = true;
            self.tab_size = 2;
        } else if four_spaces > 0 {
            self.use_spaces = true;
            self.tab_size = 4;
        }
    }

    pub fn add_style_token(&mut self, term: String, style_idx: usize, case_sensitive: bool) {
        if term.is_empty() {
            return;
        }
        self.style_tokens
            .retain(|t| !(t.term == term && t.style_idx == style_idx));
        self.style_tokens.push(StyleToken {
            term,
            style_idx: style_idx % 5,
            case_sensitive,
        });
    }

    pub fn clear_style_tokens(&mut self) {
        self.style_tokens.clear();
    }

    pub fn selected_text(&self) -> String {
        let p = self.selection.primary_region();
        if p.is_empty() {
            String::new()
        } else {
            self.rope.slice_string(p.start(), p.end())
        }
    }

    /// Document summary statistics (safe & fast even on mmap files).
    pub fn summary_stats(&self) -> (usize, usize, usize, usize) {
        let bytes = self.rope.len_bytes();
        let chars = self.rope.len_chars();
        let lines = self.rope.len_lines();
        let words = if self.rope.is_mmap() && bytes > 32 * 1024 * 1024 {
            // Avoid full multi-GB word scan; sample or count selection if active
            let p = self.selection.primary_region();
            if !p.is_empty() {
                self.rope.slice_string(p.start(), p.end()).split_whitespace().count()
            } else {
                0
            }
        } else {
            self.rope.to_string_lossy().split_whitespace().count()
        };
        (bytes, chars, lines, words)
    }
}

pub fn indent_width(line: &str, tab_size: usize) -> usize {
    let mut w = 0;
    for ch in line.chars() {
        match ch {
            ' ' => w += 1,
            '\t' => w += tab_size,
            _ => break,
        }
    }
    w
}

pub fn detect_eol(text: &str) -> EolKind {
    if text.contains("\r\n") {
        EolKind::Crlf
    } else if text.contains('\n') {
        EolKind::Lf
    } else if text.contains('\r') {
        EolKind::Cr
    } else if cfg!(windows) {
        EolKind::Crlf
    } else {
        EolKind::Lf
    }
}

pub fn decode_bytes(bytes: &[u8]) -> (String, TextEncoding) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        let s = String::from_utf8_lossy(&bytes[3..]).into_owned();
        return (s, TextEncoding::Utf8Bom);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (cow, _, _) = UTF_16LE.decode(&bytes[2..]);
        return (cow.into_owned(), TextEncoding::Utf16Le);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (cow, _, _) = UTF_16BE.decode(&bytes[2..]);
        return (cow.into_owned(), TextEncoding::Utf16Be);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_string(), TextEncoding::Utf8);
    }
    let (cow, _, _) = WINDOWS_1252.decode(bytes);
    (cow.into_owned(), TextEncoding::Windows1252)
}

pub fn encode_text(text: &str, encoding: TextEncoding) -> Vec<u8> {
    match encoding {
        TextEncoding::Utf8 => text.as_bytes().to_vec(),
        TextEncoding::Utf8Bom => {
            let mut out = Vec::with_capacity(text.len() + 3);
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            out.extend_from_slice(text.as_bytes());
            out
        }
        TextEncoding::Utf16Le => {
            let mut out = vec![0xFF, 0xFE];
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out
        }
        TextEncoding::Utf16Be => {
            let mut out = vec![0xFE, 0xFF];
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_be_bytes());
            }
            out
        }
        TextEncoding::Windows1252 => {
            let (cow, _, _) = WINDOWS_1252.encode(text);
            cow.into_owned()
        }
        TextEncoding::Iso8859_1 => {
            let enc = Encoding::for_label(b"iso-8859-1").unwrap_or(UTF_8);
            let (cow, _, _) = enc.encode(text);
            cow.into_owned()
        }
    }
}
