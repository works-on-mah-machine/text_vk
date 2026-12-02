use crate::buffer::storage::TextStorage;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cmp::{max, min};

/// Sublime-style default word separators.
const WORD_SEPARATORS: &str = "./\\()\"'-:,.;<>~!@#$%^&*|+=[]{}`~?";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    pub anchor: usize,
    pub head: usize,
    pub preferred_col: Option<usize>,
}

impl Region {
    pub fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            head: pos,
            preferred_col: None,
        }
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self {
            anchor,
            head,
            preferred_col: None,
        }
    }

    pub fn start(&self) -> usize {
        min(self.anchor, self.head)
    }

    pub fn end(&self) -> usize {
        max(self.anchor, self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn len(&self) -> usize {
        self.end() - self.start()
    }

    pub fn is_forward(&self) -> bool {
        self.head >= self.anchor
    }

    pub fn clamp(&mut self, max_chars: usize) {
        self.anchor = self.anchor.min(max_chars);
        self.head = self.head.min(max_chars);
    }

    pub fn contains(&self, pos: usize) -> bool {
        pos >= self.start() && pos < self.end()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectionSet {
    pub regions: Vec<Region>,
    pub primary: usize,
}

impl Default for SelectionSet {
    fn default() -> Self {
        Self::caret(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveKind {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStartSmart,
    LineEnd,
    DocStart,
    DocEnd,
    PageUp(usize),
    PageDown(usize),
}

impl SelectionSet {
    pub fn caret(pos: usize) -> Self {
        Self {
            regions: vec![Region::caret(pos)],
            primary: 0,
        }
    }

    pub fn single(anchor: usize, head: usize) -> Self {
        Self {
            regions: vec![Region::new(anchor, head)],
            primary: 0,
        }
    }

    pub fn primary_region(&self) -> Region {
        self.regions[self.primary.min(self.regions.len().saturating_sub(1))]
    }

    pub fn len(&self) -> usize {
        self.regions.len()
    }

    pub fn has_multiple(&self) -> bool {
        self.regions.len() > 1
    }

    pub fn clear_to_primary(&mut self) {
        let p = self.primary_region();
        self.regions = vec![p];
        self.primary = 0;
    }

    pub fn collapse_to_carets(&mut self) {
        for r in &mut self.regions {
            r.anchor = r.head;
        }
        self.normalize();
    }

    pub fn clamp(&mut self, max_chars: usize) {
        for r in &mut self.regions {
            r.clamp(max_chars);
        }
        self.normalize();
    }

    pub fn add_region(&mut self, region: Region) {
        self.regions.push(region);
        self.primary = self.regions.len() - 1;
        self.normalize();
    }

    /// Sort regions and merge overlapping (or duplicate empty) regions while keeping primary accurate.
    pub fn normalize(&mut self) {
        if self.regions.is_empty() {
            self.regions.push(Region::caret(0));
            self.primary = 0;
            return;
        }

        let primary_target = self.primary_region();
        self.regions.sort_by_key(|r| (r.start(), r.end()));

        let mut merged: Vec<Region> = Vec::with_capacity(self.regions.len());
        for r in self.regions.drain(..) {
            if let Some(last) = merged.last_mut() {
                let overlaps = if last.is_empty() && r.is_empty() {
                    last.start() == r.start()
                } else if last.is_empty() || r.is_empty() {
                    r.start() >= last.start() && r.start() <= last.end()
                } else {
                    r.start() <= last.end()
                };
                if overlaps {
                    let s = min(last.start(), r.start());
                    let e = max(last.end(), r.end());
                    let forward = r.is_forward();
                    *last = if forward {
                        Region {
                            anchor: s,
                            head: e,
                            preferred_col: r.preferred_col.or(last.preferred_col),
                        }
                    } else {
                        Region {
                            anchor: e,
                            head: s,
                            preferred_col: r.preferred_col.or(last.preferred_col),
                        }
                    };
                    continue;
                }
            }
            merged.push(r);
        }

        self.regions = merged;
        self.primary = self
            .regions
            .iter()
            .position(|r| r.start() <= primary_target.head && primary_target.head <= r.end())
            .unwrap_or(self.regions.len().saturating_sub(1));
    }

    pub fn move_all(&mut self, rope: &TextStorage, kind: MoveKind, extend: bool) {
        for r in &mut self.regions {
            let new_head = move_pos(rope, r.head, kind, &mut r.preferred_col);
            if !extend && !r.is_empty() && matches!(kind, MoveKind::Left | MoveKind::Right) {
                let pos = if matches!(kind, MoveKind::Left) {
                    r.start()
                } else {
                    r.end()
                };
                r.anchor = pos;
                r.head = pos;
                r.preferred_col = None;
            } else {
                r.head = new_head;
                if !extend {
                    r.anchor = new_head;
                }
            }
        }
        self.normalize();
    }

    /// Sublime `Ctrl+D`: Select word under caret if primary is empty, otherwise add next occurrence.
    pub fn quick_add_next(&mut self, rope: &TextStorage) -> bool {
        let max_chars = rope.len_chars();
        let any_empty = self.regions.iter().any(|r| r.is_empty());
        if any_empty {
            let mut changed = false;
            for r in &mut self.regions {
                if r.is_empty() {
                    if let Some((ws, we)) = word_range_at(rope, r.head) {
                        r.anchor = ws;
                        r.head = we;
                        r.preferred_col = None;
                        changed = true;
                    }
                }
            }
            self.normalize();
            if changed {
                return true;
            }
        }

        let needle_region = self.regions.last().copied().unwrap_or(Region::caret(0));
        if needle_region.is_empty() {
            return false;
        }
        let needle = rope.slice_string(needle_region.start(), needle_region.end());
        if needle.is_empty() {
            return false;
        }

        let start_search = needle_region.end();
        if let Some((ms, me)) = find_next_char_match(rope, &needle, start_search, max_chars) {
            if !self.regions.iter().any(|r| r.start() == ms && r.end() == me) {
                self.add_region(Region::new(ms, me));
                return true;
            }
        }
        false
    }

    /// Sublime `Ctrl+K, Ctrl+D`: Skip the latest selection and move to the next occurrence.
    pub fn skip_and_add_next(&mut self, rope: &TextStorage) -> bool {
        if self.regions.len() <= 1 {
            return false;
        }
        let last = self.regions.pop().unwrap();
        let needle = rope.slice_string(last.start(), last.end());
        if needle.is_empty() {
            self.regions.push(last);
            return false;
        }
        if let Some((ms, me)) = find_next_char_match(rope, &needle, last.end(), rope.len_chars()) {
            if !self.regions.iter().any(|r| r.start() == ms && r.end() == me) {
                self.add_region(Region::new(ms, me));
                return true;
            }
        }
        self.regions.push(last);
        self.normalize();
        false
    }

    /// Sublime `Alt+F3`: Select all occurrences of current selection (or word under caret).
    pub fn select_all_occurrences(&mut self, rope: &TextStorage) -> bool {
        if rope.is_mmap() && rope.len_bytes() > 128 * 1024 * 1024 {
            // Avoid multi-million cursor explosion on multi-GB files
            return false;
        }
        let mut target = self.primary_region();
        if target.is_empty() {
            if let Some((ws, we)) = word_range_at(rope, target.head) {
                target = Region::new(ws, we);
            } else {
                return false;
            }
        }
        let needle = rope.slice_string(target.start(), target.end());
        if needle.is_empty() {
            return false;
        }
        let full = rope.to_string_lossy();
        let needle_len = needle.chars().count();
        let mut found = Vec::new();
        let mut search_byte = 0usize;
        while let Some(rel) = full[search_byte..].find(&needle) {
            let abs_byte = search_byte + rel;
            let cs = rope.byte_to_char(abs_byte);
            let ce = cs + needle_len;
            found.push(Region::new(cs, ce));
            search_byte = abs_byte + needle.len().max(1);
            if found.len() >= 10_000 {
                break;
            }
        }
        if found.is_empty() {
            return false;
        }
        self.regions = found;
        self.primary = 0;
        self.normalize();
        true
    }

    /// Sublime `Ctrl+Shift+L`: Split selection into per-line selections.
    pub fn split_into_lines(&mut self, rope: &TextStorage) {
        let mut new_regions = Vec::new();
        for r in &self.regions {
            let s = r.start();
            let e = r.end();
            let start_line = rope.char_to_line(s);
            let mut end_line = rope.char_to_line(e);
            if end_line > start_line && e == rope.line_to_char(end_line) {
                end_line -= 1;
            }
            let capped_end = end_line.min(start_line + 10_000);
            for line_idx in start_line..=capped_end {
                let ls = rope.line_to_char(line_idx);
                let le = line_content_end(rope, line_idx);
                let rs = if line_idx == start_line { s.max(ls) } else { ls };
                let re = if line_idx == end_line && !r.is_empty() {
                    e.min(le)
                } else {
                    le
                };
                new_regions.push(Region::new(rs, re));
            }
        }
        if !new_regions.is_empty() {
            self.regions = new_regions;
            self.primary = self.regions.len() - 1;
            self.normalize();
        }
    }

    /// Sublime `Ctrl+Alt+Up` / `Ctrl+Alt+Down`: Add caret above or below.
    pub fn add_cursor_vertical(&mut self, rope: &TextStorage, delta_lines: isize) {
        let mut additions = Vec::new();
        for r in &self.regions {
            let line = rope.char_to_line(r.head);
            let target_line_signed = line as isize + delta_lines;
            if target_line_signed < 0 || target_line_signed >= rope.len_lines() as isize {
                continue;
            }
            let target_line = target_line_signed as usize;
            let line_start = rope.line_to_char(line);
            let col = r.preferred_col.unwrap_or(r.head - line_start);
            let target_start = rope.line_to_char(target_line);
            let target_len = line_content_end(rope, target_line) - target_start;
            let new_pos = target_start + col.min(target_len);
            additions.push(Region {
                anchor: new_pos,
                head: new_pos,
                preferred_col: Some(col),
            });
        }
        if !additions.is_empty() {
            self.regions.extend(additions);
            self.primary = self.regions.len() - 1;
            self.normalize();
        }
    }

    /// Column / rectangular box selection (Notepad++ Alt+Drag & Sublime Shift+Right-Drag).
    pub fn set_column_selection(
        &mut self,
        rope: &TextStorage,
        anchor_line: usize,
        anchor_col: usize,
        head_line: usize,
        head_col: usize,
    ) {
        let max_line = rope.len_lines().saturating_sub(1);
        let l0 = min(anchor_line, head_line).min(max_line);
        let l1 = max(anchor_line, head_line).min(max_line).min(l0 + 10_000);
        let c0 = min(anchor_col, head_col);
        let c1 = max(anchor_col, head_col);

        let mut regions = Vec::with_capacity(l1 - l0 + 1);
        for line_idx in l0..=l1 {
            let ls = rope.line_to_char(line_idx);
            let len = line_content_end(rope, line_idx) - ls;
            let s = ls + c0.min(len);
            let e = ls + c1.min(len);
            let (a, h) = if head_col >= anchor_col { (s, e) } else { (e, s) };
            regions.push(Region::new(a, h));
        }
        if !regions.is_empty() {
            self.regions = regions;
            self.primary = if head_line >= anchor_line {
                self.regions.len() - 1
            } else {
                0
            };
        }
    }

    /// Sublime `Ctrl+L`: Expand selection to full lines (including trailing newline).
    pub fn expand_to_line(&mut self, rope: &TextStorage) {
        let total_chars = rope.len_chars();
        for r in &mut self.regions {
            let s = r.start();
            let e = r.end();
            let start_line = rope.char_to_line(s);
            let mut end_line = rope.char_to_line(e);
            if !r.is_empty() && e > 0 && end_line > start_line && e == rope.line_to_char(end_line) {
                // Already ends cleanly at start of end_line
            } else if end_line + 1 < rope.len_lines() {
                end_line += 1;
            }
            let new_start = rope.line_to_char(start_line);
            let new_end = if end_line < rope.len_lines()
                && !(end_line == rope.len_lines() - 1
                    && line_content_end(rope, end_line) == total_chars)
            {
                if end_line == rope.char_to_line(e)
                    && e == rope.line_to_char(end_line)
                    && end_line + 1 < rope.len_lines()
                {
                    rope.line_to_char(end_line + 1)
                } else {
                    rope.line_to_char(end_line).min(total_chars)
                }
            } else {
                total_chars
            };
            r.anchor = new_start;
            r.head = new_end.max(new_start);
            r.preferred_col = None;
        }
        self.normalize();
    }

    /// Sublime `Ctrl+Shift+M`: Expand selection to enclosing brackets `()`, `[]`, `{}`.
    pub fn expand_to_brackets(&mut self, rope: &TextStorage) -> bool {
        let mut changed = false;
        for r in &mut self.regions {
            if let Some((bs, be)) = find_enclosing_brackets(rope, r.start(), r.end()) {
                r.anchor = bs;
                r.head = be;
                r.preferred_col = None;
                changed = true;
            }
        }
        if changed {
            self.normalize();
        }
        changed
    }
}

impl<'a> IntoIterator for &'a mut SelectionSet {
    type Item = &'a mut Region;
    type IntoIter = std::slice::IterMut<'a, Region>;
    fn into_iter(self) -> Self::IntoIter {
        self.regions.iter_mut()
    }
}

pub fn line_content_end(rope: &TextStorage, line_idx: usize) -> usize {
    rope.line_content_end(line_idx)
}

pub fn is_word_char(c: char) -> bool {
    !c.is_whitespace() && !WORD_SEPARATORS.contains(c)
}

pub fn word_range_at(rope: &TextStorage, pos: usize) -> Option<(usize, usize)> {
    let total = rope.len_chars();
    if total == 0 {
        return None;
    }
    let idx = if pos < total && is_word_char(rope.char(pos)) {
        pos
    } else if pos > 0 && is_word_char(rope.char(pos - 1)) {
        pos - 1
    } else {
        return None;
    };

    let mut start = idx;
    while start > 0 && is_word_char(rope.char(start - 1)) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < total && is_word_char(rope.char(end)) {
        end += 1;
    }
    Some((start, end))
}

pub fn find_next_char_match(
    rope: &TextStorage,
    needle: &str,
    from_char: usize,
    total_chars: usize,
) -> Option<(usize, usize)> {
    if needle.is_empty() || total_chars == 0 {
        return None;
    }
    match rope {
        TextStorage::Mmap(m) => {
            if let Ok(re) = Regex::new(&regex::escape(needle)) {
                return m.search_next_chunked(&re, from_char, true, true);
            }
            None
        }
        TextStorage::Rope(r) => {
            let needle_chars = needle.chars().count();
            let from_byte = r.char_to_byte(from_char.min(total_chars));
            let tail_str: String = r.byte_slice(from_byte..).into();
            if let Some(rel) = tail_str.find(needle) {
                let abs_byte = from_byte + rel;
                let cs = r.byte_to_char(abs_byte);
                return Some((cs, cs + needle_chars));
            }
            let head_str: String = r.byte_slice(..from_byte).into();
            if let Some(abs_byte) = head_str.find(needle) {
                let cs = r.byte_to_char(abs_byte);
                return Some((cs, cs + needle_chars));
            }
            None
        }
    }
}

pub fn find_matching_bracket(rope: &TextStorage, pos: usize) -> Option<usize> {
    let total = rope.len_chars();
    if total == 0 {
        return None;
    }
    let check_positions = if pos < total {
        [Some(pos), pos.checked_sub(1)]
    } else {
        [pos.checked_sub(1), None]
    };
    for cand in check_positions.into_iter().flatten() {
        let ch = rope.char(cand);
        let (open, close, forward) = match ch {
            '(' => ('(', ')', true),
            '[' => ('[', ']', true),
            '{' => ('{', '}', true),
            ')' => ('(', ')', false),
            ']' => ('[', ']', false),
            '}' => ('{', '}', false),
            _ => continue,
        };
        let mut depth = 0i32;
        let max_scan = 200_000usize;
        if forward {
            let limit = total.min(cand + max_scan);
            for i in cand..limit {
                let c = rope.char(i);
                if c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
            }
        } else {
            let low = cand.saturating_sub(max_scan);
            for i in (low..=cand).rev() {
                let c = rope.char(i);
                if c == close {
                    depth += 1;
                } else if c == open {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
            }
        }
    }
    None
}

fn find_enclosing_brackets(
    rope: &TextStorage,
    sel_start: usize,
    sel_end: usize,
) -> Option<(usize, usize)> {
    let total = rope.len_chars();
    if total == 0 {
        return None;
    }
    let mut stack: Vec<(char, usize)> = Vec::new();
    let mut best: Option<(usize, usize)> = None;
    let low = sel_start.saturating_sub(100_000);
    for i in (low..sel_start).rev() {
        let c = rope.char(i);
        match c {
            ')' | ']' | '}' => stack.push((c, i)),
            '(' | '[' | '{' => {
                let expected_close = match c {
                    '(' => ')',
                    '[' => ']',
                    '{' => '}',
                    _ => unreachable!(),
                };
                if stack.last().map(|x| x.0) == Some(expected_close) {
                    stack.pop();
                } else if stack.is_empty() {
                    if let Some(close_idx) = find_matching_bracket(rope, i) {
                        let inner_s = i + 1;
                        let inner_e = close_idx;
                        if inner_s <= sel_start
                            && sel_end <= inner_e
                            && (inner_s < sel_start || sel_end < inner_e)
                        {
                            best = Some((inner_s, inner_e));
                            break;
                        } else if sel_start == inner_s && sel_end == inner_e {
                            best = Some((i, close_idx + 1));
                            break;
                        }
                    }
                } else {
                    break;
                }
            }
            _ => {}
        }
    }
    best
}

fn move_pos(
    rope: &TextStorage,
    pos: usize,
    kind: MoveKind,
    preferred_col: &mut Option<usize>,
) -> usize {
    let max_chars = rope.len_chars();
    let pos = pos.min(max_chars);
    match kind {
        MoveKind::Left => {
            *preferred_col = None;
            if pos == 0 {
                return 0;
            }
            let line = rope.char_to_line(pos);
            let line_start = rope.line_to_char(line);
            if pos == line_start && line > 0 {
                line_content_end(rope, line - 1)
            } else {
                pos - 1
            }
        }
        MoveKind::Right => {
            *preferred_col = None;
            if pos >= max_chars {
                return max_chars;
            }
            let line = rope.char_to_line(pos);
            let content_end = line_content_end(rope, line);
            if pos >= content_end && line + 1 < rope.len_lines() {
                rope.line_to_char(line + 1)
            } else {
                (pos + 1).min(max_chars)
            }
        }
        MoveKind::Up => {
            let line = rope.char_to_line(pos);
            let line_start = rope.line_to_char(line);
            let col = preferred_col.unwrap_or(pos - line_start);
            *preferred_col = Some(col);
            if line == 0 {
                return 0;
            }
            let prev_start = rope.line_to_char(line - 1);
            let prev_len = line_content_end(rope, line - 1) - prev_start;
            prev_start + col.min(prev_len)
        }
        MoveKind::Down => {
            let line = rope.char_to_line(pos);
            let line_start = rope.line_to_char(line);
            let col = preferred_col.unwrap_or(pos - line_start);
            *preferred_col = Some(col);
            if line + 1 >= rope.len_lines() {
                return max_chars;
            }
            let next_start = rope.line_to_char(line + 1);
            let next_len = line_content_end(rope, line + 1) - next_start;
            next_start + col.min(next_len)
        }
        MoveKind::WordLeft => {
            *preferred_col = None;
            if pos == 0 {
                return 0;
            }
            let mut p = pos - 1;
            while p > 0 && rope.char(p).is_whitespace() {
                p -= 1;
            }
            if is_word_char(rope.char(p)) {
                while p > 0 && is_word_char(rope.char(p - 1)) {
                    p -= 1;
                }
            } else {
                while p > 0
                    && !rope.char(p - 1).is_whitespace()
                    && !is_word_char(rope.char(p - 1))
                {
                    p -= 1;
                }
            }
            p
        }
        MoveKind::WordRight => {
            *preferred_col = None;
            if pos >= max_chars {
                return max_chars;
            }
            let mut p = pos;
            if is_word_char(rope.char(p)) {
                while p < max_chars && is_word_char(rope.char(p)) {
                    p += 1;
                }
            } else if !rope.char(p).is_whitespace() {
                while p < max_chars
                    && !rope.char(p).is_whitespace()
                    && !is_word_char(rope.char(p))
                {
                    p += 1;
                }
            }
            while p < max_chars && rope.char(p).is_whitespace() && rope.char(p) != '\n' {
                p += 1;
            }
            p
        }
        MoveKind::LineStartSmart => {
            *preferred_col = None;
            let line = rope.char_to_line(pos);
            let ls = rope.line_to_char(line);
            let le = line_content_end(rope, line);
            let mut first_non_ws = ls;
            while first_non_ws < le {
                let ch = rope.char(first_non_ws);
                if ch == ' ' || ch == '\t' {
                    first_non_ws += 1;
                } else {
                    break;
                }
            }
            if pos == first_non_ws {
                ls
            } else {
                first_non_ws
            }
        }
        MoveKind::LineEnd => {
            *preferred_col = None;
            let line = rope.char_to_line(pos);
            line_content_end(rope, line)
        }
        MoveKind::DocStart => {
            *preferred_col = None;
            0
        }
        MoveKind::DocEnd => {
            *preferred_col = None;
            max_chars
        }
        MoveKind::PageUp(lines) => {
            let line = rope.char_to_line(pos);
            let line_start = rope.line_to_char(line);
            let col = preferred_col.unwrap_or(pos - line_start);
            *preferred_col = Some(col);
            let target = line.saturating_sub(lines);
            let ts = rope.line_to_char(target);
            let tlen = line_content_end(rope, target) - ts;
            ts + col.min(tlen)
        }
        MoveKind::PageDown(lines) => {
            let line = rope.char_to_line(pos);
            let line_start = rope.line_to_char(line);
            let col = preferred_col.unwrap_or(pos - line_start);
            *preferred_col = Some(col);
            let target = (line + lines).min(rope.len_lines().saturating_sub(1));
            let ts = rope.line_to_char(target);
            let tlen = line_content_end(rope, target) - ts;
            ts + col.min(tlen)
        }
    }
}
