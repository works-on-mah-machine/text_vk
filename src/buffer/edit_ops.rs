use crate::buffer::history::EditDelta;
use crate::buffer::selection::{line_content_end, Region, SelectionSet};
use crate::buffer::storage::TextStorage;
use crate::buffer::{Document, EolKind};
use regex::Regex;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseMode {
    Upper,
    Lower,
    ProperTitle,
    Sentence,
    Invert,
    Random,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    AscInsensitive,
    AscSensitive,
    DescInsensitive,
    DescSensitive,
    NumericAsc,
    NumericDesc,
    Reverse,
    Shuffle,
}

impl Document {
    /// Core multi-cursor atomic edit executor.
    /// `edits` MUST be sorted ascending and non-overlapping in pre-edit char offsets.
    pub fn apply_edits(
        &mut self,
        mut edits: Vec<(usize, usize, String)>,
        new_sel: Option<SelectionSet>,
        coalesce_key: Option<&str>,
    ) {
        if edits.is_empty() {
            return;
        }
        let before_sel = self.selection.clone();
        edits.sort_by_key(|e| (e.0, e.1));

        let mut deltas = Vec::with_capacity(edits.len());
        for (start, end, inserted) in edits.iter().rev() {
            let s = (*start).min(self.rope.len_chars());
            let e = (*end).min(self.rope.len_chars()).max(s);
            let deleted = self.rope.slice_string(s, e);
            if s != e {
                self.rope.remove(s, e);
            }
            if !inserted.is_empty() {
                self.rope.insert(s, inserted);
            }
            deltas.push(EditDelta {
                start: s,
                end: e,
                inserted: inserted.clone(),
                deleted,
            });
        }
        deltas.reverse();

        let computed_sel = if let Some(sel) = new_sel {
            sel
        } else {
            let mut offset_delta: isize = 0;
            let mut regions = Vec::with_capacity(deltas.len());
            for d in &deltas {
                let ins_chars = d.inserted.chars().count();
                let del_chars = d.end - d.start;
                let new_start = (d.start as isize + offset_delta).max(0) as usize;
                let caret = new_start + ins_chars;
                regions.push(Region::caret(caret));
                offset_delta += ins_chars as isize - del_chars as isize;
            }
            let mut s = SelectionSet {
                regions,
                primary: 0,
            };
            s.primary = s.regions.len().saturating_sub(1);
            s.normalize();
            s
        };

        self.selection = computed_sel;
        self.selection.clamp(self.rope.len_chars());
        self.history
            .push(deltas, before_sel, self.selection.clone(), coalesce_key);
        self.bump_edit_version();
    }

    pub fn undo(&mut self) -> bool {
        let Some(tx) = self.history.pop_undo() else {
            return false;
        };
        // Edits in tx.edits are sorted ascending in pre-edit coordinates.
        // Undoing forward (d0, d1, ...) restores each d_i back to pre-edit offsets before undoing d_{i+1}.
        for d in &tx.edits {
            let ins_len = d.inserted.chars().count();
            let s = d.start.min(self.rope.len_chars());
            let e = (s + ins_len).min(self.rope.len_chars());
            if s != e {
                self.rope.remove(s, e);
            }
            if !d.deleted.is_empty() {
                self.rope.insert(s, &d.deleted);
            }
        }
        self.selection = tx.before_sel;
        self.selection.clamp(self.rope.len_chars());
        self.bump_edit_version();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(tx) = self.history.pop_redo() else {
            return false;
        };
        for d in tx.edits.iter().rev() {
            let s = d.start.min(self.rope.len_chars());
            let e = d.end.min(self.rope.len_chars());
            if s != e {
                self.rope.remove(s, e);
            }
            if !d.inserted.is_empty() {
                self.rope.insert(s, &d.inserted);
            }
        }
        self.selection = tx.after_sel;
        self.selection.clamp(self.rope.len_chars());
        self.bump_edit_version();
        true
    }

    /// Insert text at all carets, including Sublime auto-closing pairs & wrap-selection-on-bracket.
    pub fn insert_text_smart(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if text.chars().count() == 1 {
            let ch = text.chars().next().unwrap();
            if let Some(close) = matching_auto_pair(ch) {
                let any_non_empty = self.selection.regions.iter().any(|r| !r.is_empty());
                if any_non_empty {
                    let mut edits = Vec::new();
                    let mut new_regions = Vec::new();
                    let mut shift = 0usize;
                    for r in &self.selection.regions {
                        let s = r.start();
                        let e = r.end();
                        let inner = self.rope.slice_string(s, e);
                        let wrapped = format!("{ch}{inner}{close}");
                        edits.push((s, e, wrapped));
                        new_regions.push(Region::new(s + shift + 1, e + shift + 1));
                        shift += 2;
                    }
                    let sel = SelectionSet {
                        regions: new_regions,
                        primary: self.selection.primary.min(edits.len().saturating_sub(1)),
                    };
                    self.apply_edits(edits, Some(sel), None);
                    return;
                } else if (ch != '\'' && ch != '"' && ch != '`')
                    || should_auto_close_quote(&self.rope, &self.selection, ch)
                {
                    let mut edits = Vec::new();
                    let mut new_regions = Vec::new();
                    let mut shift = 0usize;
                    for r in &self.selection.regions {
                        let pos = r.start();
                        edits.push((pos, pos, format!("{ch}{close}")));
                        new_regions.push(Region::caret(pos + shift + 1));
                        shift += 2;
                    }
                    let sel = SelectionSet {
                        regions: new_regions,
                        primary: self.selection.primary.min(edits.len().saturating_sub(1)),
                    };
                    self.apply_edits(edits, Some(sel), None);
                    return;
                }
            }

            if matches!(ch, ')' | ']' | '}' | '"' | '\'' | '`')
                && self.selection.regions.iter().all(|r| {
                    r.is_empty()
                        && r.head < self.rope.len_chars()
                        && self.rope.char(r.head) == ch
                })
            {
                for r in &mut self.selection.regions {
                    r.head += 1;
                    r.anchor = r.head;
                }
                self.selection.normalize();
                return;
            }
        }

        let coalesce = if text.chars().count() == 1 && !text.contains('\n') {
            Some("typing")
        } else {
            None
        };
        let edits: Vec<(usize, usize, String)> = self
            .selection
            .regions
            .iter()
            .map(|r| (r.start(), r.end(), text.to_string()))
            .collect();
        self.apply_edits(edits, None, coalesce);
    }

    pub fn insert_newline(&mut self) {
        let eol = self.eol.as_str();
        let mut edits = Vec::with_capacity(self.selection.regions.len());
        let mut new_regions = Vec::with_capacity(self.selection.regions.len());
        let mut offset_delta: isize = 0;

        for r in &self.selection.regions {
            let s = r.start();
            let e = r.end();
            let line_idx = self.rope.char_to_line(s);
            let indent = line_leading_whitespace(&self.rope, line_idx);

            let prev_ch = if s > 0 { Some(self.rope.char(s - 1)) } else { None };
            let next_ch = if e < self.rope.len_chars() {
                Some(self.rope.char(e))
            } else {
                None
            };

            let between_braces = matches!(
                (prev_ch, next_ch),
                (Some('{'), Some('}')) | (Some('['), Some(']')) | (Some('('), Some(')'))
            );

            let inserted = if between_braces {
                let inner_indent = format!("{indent}{}", self.indent_unit());
                format!("{eol}{inner_indent}{eol}{indent}")
            } else if matches!(prev_ch, Some('{') | Some('[') | Some('(') | Some(':')) {
                format!("{eol}{indent}{}", self.indent_unit())
            } else {
                format!("{eol}{indent}")
            };

            let caret_rel = if between_braces {
                eol.chars().count() + indent.chars().count() + self.indent_unit().chars().count()
            } else {
                inserted.chars().count()
            };

            let new_start = (s as isize + offset_delta).max(0) as usize;
            new_regions.push(Region::caret(new_start + caret_rel));
            offset_delta += inserted.chars().count() as isize - (e - s) as isize;
            edits.push((s, e, inserted));
        }

        let sel = SelectionSet {
            regions: new_regions,
            primary: self.selection.primary.min(edits.len().saturating_sub(1)),
        };
        self.apply_edits(edits, Some(sel), None);
    }

    pub fn backspace(&mut self) {
        let mut edits = Vec::new();
        for r in &self.selection.regions {
            if !r.is_empty() {
                edits.push((r.start(), r.end(), String::new()));
            } else if r.head > 0 {
                let pos = r.head;
                let prev = self.rope.char(pos - 1);
                let next = if pos < self.rope.len_chars() {
                    Some(self.rope.char(pos))
                } else {
                    None
                };
                if matching_auto_pair(prev) == next && next.is_some() {
                    edits.push((pos - 1, pos + 1, String::new()));
                } else if prev == '\n' && pos >= 2 && self.rope.char(pos - 2) == '\r' {
                    edits.push((pos - 2, pos, String::new()));
                } else {
                    edits.push((pos - 1, pos, String::new()));
                }
            }
        }
        self.apply_edits(edits, None, None);
    }

    pub fn delete_forward(&mut self) {
        let max_chars = self.rope.len_chars();
        let mut edits = Vec::new();
        for r in &self.selection.regions {
            if !r.is_empty() {
                edits.push((r.start(), r.end(), String::new()));
            } else if r.head < max_chars {
                let pos = r.head;
                let cur = self.rope.char(pos);
                if cur == '\r' && pos + 1 < max_chars && self.rope.char(pos + 1) == '\n' {
                    edits.push((pos, pos + 2, String::new()));
                } else {
                    edits.push((pos, pos + 1, String::new()));
                }
            }
        }
        self.apply_edits(edits, None, None);
    }

    pub fn delete_word_left(&mut self) {
        let mut temp = self.selection.clone();
        temp.move_all(&self.rope, crate::buffer::selection::MoveKind::WordLeft, true);
        let edits: Vec<(usize, usize, String)> = temp
            .regions
            .iter()
            .map(|r| (r.start(), r.end(), String::new()))
            .collect();
        self.apply_edits(edits, None, None);
    }

    pub fn delete_word_right(&mut self) {
        let mut temp = self.selection.clone();
        temp.move_all(&self.rope, crate::buffer::selection::MoveKind::WordRight, true);
        let edits: Vec<(usize, usize, String)> = temp
            .regions
            .iter()
            .map(|r| (r.start(), r.end(), String::new()))
            .collect();
        self.apply_edits(edits, None, None);
    }

    pub fn duplicate_line_or_selection(&mut self) {
        let eol = self.eol.as_str().to_string();
        let mut edits = Vec::new();
        for r in &self.selection.regions {
            if !r.is_empty() {
                let txt = self.rope.slice_string(r.start(), r.end());
                edits.push((r.end(), r.end(), txt));
            } else {
                let line_idx = self.rope.char_to_line(r.head);
                let ls = self.rope.line_to_char(line_idx);
                let le = line_content_end(&self.rope, line_idx);
                let line_text = self.rope.slice_string(ls, le);
                edits.push((le, le, format!("{eol}{line_text}")));
            }
        }
        self.apply_edits(edits, None, None);
    }

    pub fn delete_lines(&mut self) {
        let lines = self.selected_line_indices();
        let mut edits = Vec::new();
        let total_lines = self.rope.len_lines();
        for line_idx in lines {
            let ls = self.rope.line_to_char(line_idx);
            let le = if line_idx + 1 < total_lines {
                self.rope.line_to_char(line_idx + 1)
            } else {
                self.rope.len_chars()
            };
            edits.push((ls, le, String::new()));
        }
        self.apply_edits(edits, None, None);
    }

    pub fn insert_line_after(&mut self) {
        let eol = self.eol.as_str().to_string();
        let mut edits = Vec::new();
        for r in &self.selection.regions {
            let line_idx = self.rope.char_to_line(r.end());
            let le = line_content_end(&self.rope, line_idx);
            let indent = line_leading_whitespace(&self.rope, line_idx);
            edits.push((le, le, format!("{eol}{indent}")));
        }
        self.apply_edits(edits, None, None);
    }

    pub fn insert_line_before(&mut self) {
        let eol = self.eol.as_str().to_string();
        let mut edits = Vec::new();
        let mut new_regions = Vec::new();
        let mut shift = 0usize;
        for r in &self.selection.regions {
            let line_idx = self.rope.char_to_line(r.start());
            let ls = self.rope.line_to_char(line_idx);
            let indent = line_leading_whitespace(&self.rope, line_idx);
            let ins = format!("{indent}{eol}");
            edits.push((ls, ls, ins.clone()));
            new_regions.push(Region::caret(ls + shift + indent.chars().count()));
            shift += ins.chars().count();
        }
        let sel = SelectionSet {
            regions: new_regions,
            primary: 0,
        };
        self.apply_edits(edits, Some(sel), None);
    }

    pub fn swap_lines(&mut self, up: bool) {
        let lines = self.selected_line_indices();
        if lines.is_empty() {
            return;
        }
        let first = lines[0];
        let last = *lines.last().unwrap();
        let total = self.rope.len_lines();
        if up && first == 0 {
            return;
        }
        if !up && last + 1 >= total {
            return;
        }
        let eol = self.eol.as_str().to_string();
        let (swap_start, swap_end) = if up {
            (first - 1, last)
        } else {
            (first, last + 1)
        };
        let mut block: Vec<String> = (swap_start..=swap_end)
            .map(|i| {
                let ls = self.rope.line_to_char(i);
                let le = line_content_end(&self.rope, i);
                self.rope.slice_string(ls, le)
            })
            .collect();

        if up {
            let moved = block.remove(0);
            block.push(moved);
        } else {
            let moved = block.pop().unwrap();
            block.insert(0, moved);
        }

        let start_char = self.rope.line_to_char(swap_start);
        let end_char = line_content_end(&self.rope, swap_end);
        let joined = block.join(&eol);
        self.apply_edits(vec![(start_char, end_char, joined)], None, None);
    }

    pub fn join_lines(&mut self) {
        let lines = self.selected_line_indices();
        if lines.is_empty() {
            return;
        }
        let first = lines[0];
        let last = if lines.len() > 1 {
            *lines.last().unwrap()
        } else if first + 1 < self.rope.len_lines() {
            first + 1
        } else {
            return;
        };
        let start_char = self.rope.line_to_char(first);
        let end_char = line_content_end(&self.rope, last);
        let mut joined = String::new();
        for i in first..=last {
            let ls = self.rope.line_to_char(i);
            let le = line_content_end(&self.rope, i);
            let slice = self.rope.slice_string(ls, le);
            if i == first {
                joined.push_str(slice.trim_end());
            } else {
                let trimmed = slice.trim();
                if !trimmed.is_empty() {
                    if !joined.is_empty() && !joined.ends_with(' ') {
                        joined.push(' ');
                    }
                    joined.push_str(trimmed);
                }
            }
        }
        self.apply_edits(vec![(start_char, end_char, joined)], None, None);
    }

    pub fn indent_lines(&mut self) {
        let unit = self.indent_unit();
        if self.selection.regions.len() == 1 && self.selection.regions[0].is_empty() {
            let pos = self.selection.regions[0].head;
            self.apply_edits(vec![(pos, pos, unit)], None, None);
            return;
        }
        let lines = self.selected_line_indices();
        let edits: Vec<(usize, usize, String)> = lines
            .into_iter()
            .map(|li| {
                let ls = self.rope.line_to_char(li);
                (ls, ls, unit.clone())
            })
            .collect();
        self.apply_edits(edits, None, None);
    }

    pub fn unindent_lines(&mut self) {
        let lines = self.selected_line_indices();
        let mut edits = Vec::new();
        for li in lines {
            let ls = self.rope.line_to_char(li);
            let le = line_content_end(&self.rope, li);
            let max_rem = (le - ls).min(self.tab_size);
            if max_rem == 0 {
                continue;
            }
            if self.rope.char(ls) == '\t' {
                edits.push((ls, ls + 1, String::new()));
            } else {
                let mut spaces = 0;
                while spaces < max_rem && self.rope.char(ls + spaces) == ' ' {
                    spaces += 1;
                }
                if spaces > 0 {
                    edits.push((ls, ls + spaces, String::new()));
                }
            }
        }
        self.apply_edits(edits, None, None);
    }

    pub fn toggle_line_comment(&mut self, comment_prefix: &str) {
        let prefix = if comment_prefix.is_empty() {
            "//"
        } else {
            comment_prefix
        };
        let prefix_with_space = format!("{prefix} ");
        let lines = self.selected_line_indices();
        let all_commented = lines.iter().all(|&li| {
            let ls = self.rope.line_to_char(li);
            let le = line_content_end(&self.rope, li);
            let s = self.rope.slice_string(ls, le);
            let t = s.trim_start();
            t.is_empty() || t.starts_with(prefix)
        });

        let mut edits = Vec::new();
        for li in lines {
            let ls = self.rope.line_to_char(li);
            let le = line_content_end(&self.rope, li);
            let s = self.rope.slice_string(ls, le);
            let leading = s.len() - s.trim_start().len();
            let leading_chars = s[..leading].chars().count();
            if all_commented {
                let trimmed = s.trim_start();
                if trimmed.starts_with(&prefix_with_space) {
                    let cs = ls + leading_chars;
                    edits.push((cs, cs + prefix_with_space.chars().count(), String::new()));
                } else if trimmed.starts_with(prefix) {
                    let cs = ls + leading_chars;
                    edits.push((cs, cs + prefix.chars().count(), String::new()));
                }
            } else if !s.trim().is_empty() {
                let cs = ls + leading_chars;
                edits.push((cs, cs, prefix_with_space.clone()));
            }
        }
        self.apply_edits(edits, None, None);
    }

    /// Sublime `Ctrl+Shift+/`: Toggle block comment around selections (or current line).
    pub fn toggle_block_comment(&mut self, open: &str, close: &str) {
        if open.is_empty() || close.is_empty() {
            return;
        }
        let open_chars = open.chars().count();
        let close_chars = close.chars().count();
        let mut edits = Vec::new();
        let mut new_regions = Vec::new();
        let mut shift: isize = 0;

        for r in &self.selection.regions {
            let (s, e) = if r.is_empty() {
                let li = self.rope.char_to_line(r.head);
                (self.rope.line_to_char(li), line_content_end(&self.rope, li))
            } else {
                (r.start(), r.end())
            };

            // Check if delimiters sit immediately outside `s..e` (e.g., right after wrapping)
            let before_with_space = s >= open_chars + 1
                && self.rope.slice_string(s - open_chars - 1, s) == format!("{open} ");
            let after_with_space = e + close_chars + 1 <= self.rope.len_chars()
                && self.rope.slice_string(e, e + close_chars + 1) == format!(" {close}");
            let before_tight = s >= open_chars && self.rope.slice_string(s - open_chars, s) == open;
            let after_tight = e + close_chars <= self.rope.len_chars()
                && self.rope.slice_string(e, e + close_chars) == close;

            if before_with_space && after_with_space {
                let rs = s - open_chars - 1;
                let re = e + close_chars + 1;
                let inner = self.rope.slice_string(s, e);
                let new_len = inner.chars().count();
                edits.push((rs, re, inner));
                let ns = (rs as isize + shift).max(0) as usize;
                new_regions.push(Region::new(ns, ns + new_len));
                shift += new_len as isize - (re - rs) as isize;
                continue;
            }
            if before_tight && after_tight {
                let rs = s - open_chars;
                let re = e + close_chars;
                let inner = self.rope.slice_string(s, e);
                let new_len = inner.chars().count();
                edits.push((rs, re, inner));
                let ns = (rs as isize + shift).max(0) as usize;
                new_regions.push(Region::new(ns, ns + new_len));
                shift += new_len as isize - (re - rs) as isize;
                continue;
            }

            let text = self.rope.slice_string(s, e);
            let trimmed = text.trim();
            if trimmed.starts_with(open) && trimmed.ends_with(close) && trimmed.len() >= open.len() + close.len() {
                let inner = trimmed
                    .strip_prefix(open)
                    .and_then(|x| x.strip_suffix(close))
                    .unwrap_or(trimmed);
                let unwrapped = inner.strip_prefix(' ').and_then(|x| x.strip_suffix(' ')).unwrap_or(inner).to_string();
                let new_len = unwrapped.chars().count();
                edits.push((s, e, unwrapped));
                let ns = (s as isize + shift).max(0) as usize;
                new_regions.push(Region::new(ns, ns + new_len));
                shift += new_len as isize - (e - s) as isize;
            } else {
                let wrapped = format!("{open} {text} {close}");
                let new_len = wrapped.chars().count();
                edits.push((s, e, wrapped));
                let ns = (s as isize + shift).max(0) as usize;
                new_regions.push(Region::new(ns + open_chars + 1, ns + new_len - close_chars - 1));
                shift += new_len as isize - (e - s) as isize;
            }
        }
        let sel = SelectionSet {
            regions: new_regions,
            primary: 0,
        };
        self.apply_edits(edits, Some(sel), None);
    }

    pub fn transform_case(&mut self, mode: CaseMode) {
        let mut edits = Vec::new();
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        for r in &self.selection.regions {
            let (s, e) = if r.is_empty() {
                if let Some(wr) = crate::buffer::selection::word_range_at(&self.rope, r.head) {
                    wr
                } else {
                    continue;
                }
            } else {
                (r.start(), r.end())
            };
            let src = self.rope.slice_string(s, e);
            let out = apply_case_transform(&src, mode, &mut seed);
            edits.push((s, e, out));
        }
        self.apply_edits(edits, None, None);
    }

    fn whole_file_op_allowed(&self) -> bool {
        !self.rope.is_mmap() || self.rope.len_bytes() <= 128 * 1024 * 1024 || !self.selection.primary_region().is_empty()
    }

    pub fn sort_lines(&mut self, mode: SortMode) {
        if !self.whole_file_op_allowed() {
            return;
        }
        let (start_line, end_line) = self.target_line_span_for_whole_ops();
        let eol = self.eol.as_str().to_string();
        let mut lines: Vec<String> = (start_line..=end_line)
            .map(|i| {
                let ls = self.rope.line_to_char(i);
                let le = line_content_end(&self.rope, i);
                self.rope.slice_string(ls, le)
            })
            .collect();

        match mode {
            SortMode::AscInsensitive => lines.sort_by_key(|a| a.to_lowercase()),
            SortMode::AscSensitive => lines.sort(),
            SortMode::DescInsensitive => lines.sort_by(|a, b| b.to_lowercase().cmp(&a.to_lowercase())),
            SortMode::DescSensitive => lines.sort_by(|a, b| b.cmp(a)),
            SortMode::NumericAsc => lines.sort_by(|a, b| {
                parse_leading_num(a)
                    .partial_cmp(&parse_leading_num(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            SortMode::NumericDesc => lines.sort_by(|a, b| {
                parse_leading_num(b)
                    .partial_cmp(&parse_leading_num(a))
                    .unwrap_or(std::cmp::Ordering::Equal)
            }),
            SortMode::Reverse => lines.reverse(),
            SortMode::Shuffle => {
                let mut state: u64 = 0x1234_5678_9ABC_DEF0 ^ (lines.len() as u64);
                for i in (1..lines.len()).rev() {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    let j = (state as usize) % (i + 1);
                    lines.swap(i, j);
                }
            }
        }

        let sc = self.rope.line_to_char(start_line);
        let ec = line_content_end(&self.rope, end_line);
        self.apply_edits(vec![(sc, ec, lines.join(&eol))], None, None);
    }

    pub fn remove_empty_lines(&mut self, blank_only_as_empty: bool) {
        if !self.whole_file_op_allowed() {
            return;
        }
        let (start_line, end_line) = self.target_line_span_for_whole_ops();
        let eol = self.eol.as_str().to_string();
        let kept: Vec<String> = (start_line..=end_line)
            .filter_map(|i| {
                let ls = self.rope.line_to_char(i);
                let le = line_content_end(&self.rope, i);
                let s = self.rope.slice_string(ls, le);
                let is_empty = if blank_only_as_empty {
                    s.trim().is_empty()
                } else {
                    s.is_empty()
                };
                if is_empty { None } else { Some(s) }
            })
            .collect();
        let sc = self.rope.line_to_char(start_line);
        let ec = line_content_end(&self.rope, end_line);
        self.apply_edits(vec![(sc, ec, kept.join(&eol))], None, None);
    }

    pub fn remove_duplicate_lines(&mut self, consecutive_only: bool) {
        if !self.whole_file_op_allowed() {
            return;
        }
        let (start_line, end_line) = self.target_line_span_for_whole_ops();
        let eol = self.eol.as_str().to_string();
        let mut seen = HashSet::new();
        let mut prev: Option<String> = None;
        let mut kept = Vec::new();
        for i in start_line..=end_line {
            let ls = self.rope.line_to_char(i);
            let le = line_content_end(&self.rope, i);
            let s = self.rope.slice_string(ls, le);
            if consecutive_only {
                if prev.as_ref() != Some(&s) {
                    prev = Some(s.clone());
                    kept.push(s);
                }
            } else if seen.insert(s.clone()) {
                kept.push(s);
            }
        }
        let sc = self.rope.line_to_char(start_line);
        let ec = line_content_end(&self.rope, end_line);
        self.apply_edits(vec![(sc, ec, kept.join(&eol))], None, None);
    }

    pub fn trim_whitespace(&mut self, leading: bool, trailing: bool) {
        if !self.whole_file_op_allowed() {
            return;
        }
        let (start_line, end_line) = self.target_line_span_for_whole_ops();
        let eol = self.eol.as_str().to_string();
        let lines: Vec<String> = (start_line..=end_line)
            .map(|i| {
                let ls = self.rope.line_to_char(i);
                let le = line_content_end(&self.rope, i);
                let s = self.rope.slice_string(ls, le);
                match (leading, trailing) {
                    (true, true) => s.trim().to_string(),
                    (true, false) => s.trim_start().to_string(),
                    (false, true) => s.trim_end().to_string(),
                    (false, false) => s,
                }
            })
            .collect();
        let sc = self.rope.line_to_char(start_line);
        let ec = line_content_end(&self.rope, end_line);
        self.apply_edits(vec![(sc, ec, lines.join(&eol))], None, None);
    }

    pub fn tabs_to_spaces(&mut self) {
        if self.rope.is_mmap() && self.rope.len_bytes() > 128 * 1024 * 1024 {
            return;
        }
        let spaces = " ".repeat(self.tab_size);
        let full = self.rope.to_string_lossy();
        let replaced = full.replace('\t', &spaces);
        if replaced != full {
            self.apply_edits(vec![(0, self.rope.len_chars(), replaced)], None, None);
        }
    }

    pub fn spaces_to_tabs(&mut self, leading_only: bool) {
        if self.rope.is_mmap() && self.rope.len_bytes() > 128 * 1024 * 1024 {
            return;
        }
        let spaces = " ".repeat(self.tab_size);
        let eol = self.eol.as_str().to_string();
        let mut out_lines = Vec::with_capacity(self.rope.len_lines());
        for i in 0..self.rope.len_lines() {
            let ls = self.rope.line_to_char(i);
            let le = line_content_end(&self.rope, i);
            let s = self.rope.slice_string(ls, le);
            if leading_only {
                let mut rest = s.as_str();
                let mut tabs = String::new();
                while let Some(stripped) = rest.strip_prefix(&spaces) {
                    tabs.push('\t');
                    rest = stripped;
                }
                tabs.push_str(rest);
                out_lines.push(tabs);
            } else {
                out_lines.push(s.replace(&spaces, "\t"));
            }
        }
        let replaced = out_lines.join(&eol);
        self.apply_edits(vec![(0, self.rope.len_chars(), replaced)], None, None);
    }

    pub fn eol_to_space(&mut self) {
        if !self.whole_file_op_allowed() {
            return;
        }
        let (start_line, end_line) = self.target_line_span_for_whole_ops();
        let lines: Vec<String> = (start_line..=end_line)
            .map(|i| {
                let ls = self.rope.line_to_char(i);
                let le = line_content_end(&self.rope, i);
                self.rope.slice_string(ls, le)
            })
            .collect();
        let sc = self.rope.line_to_char(start_line);
        let ec = line_content_end(&self.rope, end_line);
        self.apply_edits(vec![(sc, ec, lines.join(" "))], None, None);
    }

    pub fn convert_eol(&mut self, new_eol: EolKind) {
        if self.eol == new_eol || (self.rope.is_mmap() && self.rope.len_bytes() > 128 * 1024 * 1024) {
            self.eol = new_eol;
            return;
        }
        self.eol = new_eol;
        let full = self.rope.to_string_lossy();
        let normalized = normalize_eol_string(&full, new_eol);
        let len = self.rope.len_chars();
        self.apply_edits(vec![(0, len, normalized)], None, None);
    }

    /// Maximum output buffer size (64 MB) allowed in a single in-memory Replace All
    /// to prevent exponential blowup (e.g. replacing `"a"` with `"aa..."` repeatedly).
    pub const MAX_REPLACE_ALL_BYTES: usize = 64 * 1024 * 1024;

    /// Replace all matches across the entire buffer (or current selection).
    pub fn replace_all_text(
        &mut self,
        pattern: &str,
        replacement: &str,
        case_sensitive: bool,
        whole_word: bool,
        use_regex: bool,
        in_selection: bool,
    ) -> Result<usize, String> {
        let re = build_search_regex(pattern, case_sensitive, whole_word, use_regex)?;
        if in_selection && !self.selection.primary_region().is_empty() {
            let mut edits = Vec::new();
            let mut count = 0usize;
            let mut total_out_bytes = 0usize;
            for r in &self.selection.regions {
                let slice = self.rope.slice_string(r.start(), r.end());
                let (out, local_count) = regex_replace_bounded(
                    &re,
                    &slice,
                    replacement,
                    use_regex,
                    Self::MAX_REPLACE_ALL_BYTES.saturating_sub(total_out_bytes),
                )?;
                if local_count > 0 {
                    count += local_count;
                    total_out_bytes += out.len();
                    edits.push((r.start(), r.end(), out));
                }
            }
            if count > 0 {
                self.apply_edits(edits, None, None);
            }
            return Ok(count);
        }

        if self.rope.is_mmap() && self.rope.len_bytes() > 128 * 1024 * 1024 {
            return Err("Replace All across >128 MB mapped file requires 'In Selection'".into());
        }
        if self.rope.len_bytes() > Self::MAX_REPLACE_ALL_BYTES {
            return Err("Replace All aborted: buffer exceeds 64 MB in-memory limit (use 'In Selection')".into());
        }

        let full = self.rope.to_string_lossy();
        let (out, count) = regex_replace_bounded(
            &re,
            &full,
            replacement,
            use_regex,
            Self::MAX_REPLACE_ALL_BYTES,
        )?;
        if count > 0 {
            let len = self.rope.len_chars();
            self.apply_edits(vec![(0, len, out)], None, None);
        }
        Ok(count)
    }

    pub fn selected_line_indices(&self) -> Vec<usize> {
        let mut lines = Vec::new();
        for r in &self.selection.regions {
            let sl = self.rope.char_to_line(r.start());
            let mut el = self.rope.char_to_line(r.end());
            if !r.is_empty() && el > sl && r.end() == self.rope.line_to_char(el) {
                el -= 1;
            }
            for li in sl..=el {
                if lines.last() != Some(&li) {
                    lines.push(li);
                }
            }
        }
        lines.sort_unstable();
        lines.dedup();
        lines
    }

    fn target_line_span_for_whole_ops(&self) -> (usize, usize) {
        let p = self.selection.primary_region();
        if p.is_empty() && !self.selection.has_multiple() {
            (0, self.rope.len_lines().saturating_sub(1))
        } else {
            let lines = self.selected_line_indices();
            (
                *lines.first().unwrap_or(&0),
                *lines.last().unwrap_or(&0),
            )
        }
    }
}

pub fn matching_auto_pair(ch: char) -> Option<char> {
    match ch {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' => Some('"'),
        '\'' => Some('\''),
        '`' => Some('`'),
        _ => None,
    }
}

fn should_auto_close_quote(rope: &TextStorage, sel: &SelectionSet, quote: char) -> bool {
    sel.regions.iter().all(|r| {
        if !r.is_empty() {
            return true;
        }
        let next_ok = r.head >= rope.len_chars()
            || rope.char(r.head).is_whitespace()
            || matches!(rope.char(r.head), ')' | ']' | '}' | ',' | ';' | ':');
        let prev_ok = r.head == 0
            || rope.char(r.head - 1) != quote
                && !crate::buffer::selection::is_word_char(rope.char(r.head - 1));
        next_ok && prev_ok
    })
}

pub fn line_leading_whitespace(rope: &TextStorage, line_idx: usize) -> String {
    if line_idx >= rope.len_lines() {
        return String::new();
    }
    let line = rope.line_string(line_idx);
    let mut out = String::new();
    for ch in line.chars() {
        if ch == ' ' || ch == '\t' {
            out.push(ch);
        } else {
            break;
        }
    }
    out
}

pub fn normalize_eol_string(text: &str, eol: EolKind) -> String {
    let lf = text.replace("\r\n", "\n").replace('\r', "\n");
    match eol {
        EolKind::Lf => lf,
        EolKind::Cr => lf.replace('\n', "\r"),
        EolKind::Crlf => lf.replace('\n', "\r\n"),
    }
}

pub fn build_search_regex(
    pattern: &str,
    case_sensitive: bool,
    whole_word: bool,
    use_regex: bool,
) -> Result<Regex, String> {
    if pattern.is_empty() {
        return Err("Empty search pattern".to_string());
    }
    let mut pat = if use_regex {
        pattern.to_string()
    } else {
        regex::escape(pattern)
    };
    if whole_word {
        pat = format!(r"\b(?:{pat})\b");
    }
    regex::RegexBuilder::new(&pat)
        .case_insensitive(!case_sensitive)
        .multi_line(true)
        .build()
        .map_err(|e| e.to_string())
}

fn parse_leading_num(s: &str) -> f64 {
    let trimmed = s.trim_start();
    let end = trimmed
        .char_indices()
        .take_while(|&(i, c)| c.is_ascii_digit() || c == '.' || (i == 0 && (c == '-' || c == '+')))
        .last()
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    if end == 0 {
        f64::INFINITY
    } else {
        trimmed[..end].parse::<f64>().unwrap_or(f64::INFINITY)
    }
}

fn apply_case_transform(input: &str, mode: CaseMode, seed: &mut u64) -> String {
    match mode {
        CaseMode::Upper => input.to_uppercase(),
        CaseMode::Lower => input.to_lowercase(),
        CaseMode::ProperTitle => {
            let mut out = String::with_capacity(input.len());
            let mut new_word = true;
            for ch in input.chars() {
                if ch.is_alphanumeric() {
                    if new_word {
                        for uc in ch.to_uppercase() {
                            out.push(uc);
                        }
                        new_word = false;
                    } else {
                        for lc in ch.to_lowercase() {
                            out.push(lc);
                        }
                    }
                } else {
                    new_word = true;
                    out.push(ch);
                }
            }
            out
        }
        CaseMode::Sentence => {
            let mut out = String::with_capacity(input.len());
            let mut cap_next = true;
            for ch in input.chars() {
                if cap_next && ch.is_alphabetic() {
                    for uc in ch.to_uppercase() {
                        out.push(uc);
                    }
                    cap_next = false;
                } else {
                    for lc in ch.to_lowercase() {
                        out.push(lc);
                    }
                    if matches!(ch, '.' | '!' | '?' | '\n') {
                        cap_next = true;
                    }
                }
            }
            out
        }
        CaseMode::Invert => {
            let mut out = String::with_capacity(input.len());
            for ch in input.chars() {
                if ch.is_uppercase() {
                    for lc in ch.to_lowercase() {
                        out.push(lc);
                    }
                } else if ch.is_lowercase() {
                    for uc in ch.to_uppercase() {
                        out.push(uc);
                    }
                } else {
                    out.push(ch);
                }
            }
            out
        }
        CaseMode::Random => {
            let mut out = String::with_capacity(input.len());
            for ch in input.chars() {
                *seed ^= *seed << 13;
                *seed ^= *seed >> 7;
                *seed ^= *seed << 17;
                if (*seed & 1) == 0 {
                    for uc in ch.to_uppercase() {
                        out.push(uc);
                    }
                } else {
                    for lc in ch.to_lowercase() {
                        out.push(lc);
                    }
                }
            }
            out
        }
    }
}

fn regex_replace_bounded(
    re: &regex::Regex,
    input: &str,
    replacement: &str,
    use_regex: bool,
    max_output_bytes: usize,
) -> Result<(String, usize), String> {
    let mut out = String::with_capacity(input.len().min(max_output_bytes));
    let mut last_end = 0usize;
    let mut count = 0usize;
    let mut expand_buf = String::new();

    if use_regex {
        for caps in re.captures_iter(input) {
            let Some(m) = caps.get(0) else {
                continue;
            };
            let prefix = &input[last_end..m.start()];
            expand_buf.clear();
            caps.expand(replacement, &mut expand_buf);
            let next_len = out.len() + prefix.len() + expand_buf.len();
            if next_len > max_output_bytes {
                return Err(format!(
                    "Replace All stopped: result would exceed {} MB limit (exponential expansion?)",
                    (max_output_bytes / (1024 * 1024)).max(1)
                ));
            }
            out.push_str(prefix);
            out.push_str(&expand_buf);
            last_end = m.end();
            count += 1;
        }
    } else {
        for m in re.find_iter(input) {
            let prefix = &input[last_end..m.start()];
            let next_len = out.len() + prefix.len() + replacement.len();
            if next_len > max_output_bytes {
                return Err(format!(
                    "Replace All stopped: result would exceed {} MB limit (exponential expansion?)",
                    (max_output_bytes / (1024 * 1024)).max(1)
                ));
            }
            out.push_str(prefix);
            out.push_str(replacement);
            last_end = m.end();
            count += 1;
        }
    }

    if count == 0 {
        return Ok((String::new(), 0));
    }
    let tail = &input[last_end..];
    if out.len() + tail.len() > max_output_bytes {
        return Err(format!(
            "Replace All stopped: result would exceed {} MB limit (exponential expansion?)",
            (max_output_bytes / (1024 * 1024)).max(1)
        ));
    }
    out.push_str(tail);
    Ok((out, count))
}
