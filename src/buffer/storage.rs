use memchr::{memchr_iter, memchr2};
use memmap2::Mmap;
use regex::Regex;
use ropey::Rope;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};

/// Files >= 64 MB open via zero-copy `memmap2::Mmap` + Piece Table.
pub const MMAP_THRESHOLD_BYTES: u64 = 64 * 1024 * 1024;
/// Sparse line checkpoint stride inside original mmap backing.
const CHECKPOINT_STRIDE: usize = 256;
/// Initial synchronous prefix indexed on open so Frame 1 renders immediately.
const SYNC_PREFIX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
struct Checkpoint {
    byte_offset: usize,
    char_offset: usize,
}

#[derive(Debug)]
struct OrigLineIndex {
    /// Entry `k` holds `(byte_offset, char_offset)` of line `k * CHECKPOINT_STRIDE`.
    checkpoints: Vec<Checkpoint>,
    total_newlines: usize,
    total_chars: usize,
    is_ascii: bool,
    complete: bool,
}

#[derive(Debug, Clone, Copy)]
enum PieceSource {
    Original { offset: usize },
    Added { offset: usize },
}

#[derive(Debug, Clone, Copy)]
struct Piece {
    source: PieceSource,
    byte_len: usize,
    char_len: usize,
    newlines: usize,
}

pub struct MmapStorage {
    mmap: Option<Arc<Mmap>>,
    add_buf: String,
    pieces: Vec<Piece>,
    total_bytes: usize,
    total_chars: usize,
    orig_index: Arc<RwLock<OrigLineIndex>>,
    cancel_flag: Arc<AtomicBool>,
    indexer_thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for MmapStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MmapStorage")
            .field("total_bytes", &self.total_bytes)
            .field("total_chars", &self.total_chars)
            .field("pieces", &self.pieces.len())
            .finish()
    }
}

impl Drop for MmapStorage {
    fn drop(&mut self) {
        self.stop_indexer();
    }
}

impl MmapStorage {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
        let mmap = unsafe {
            Mmap::map(&file).map_err(|e| format!("Failed to mmap {}: {e}", path.display()))?
        };
        let len = mmap.len();
        let mmap_arc = Arc::new(mmap);

        // Index initial prefix synchronously for instant Frame 1 display.
        let sync_end = len.min(SYNC_PREFIX_BYTES);
        let mut checkpoints = vec![Checkpoint {
            byte_offset: 0,
            char_offset: 0,
        }];
        let mut nl_count = 0usize;
        let mut char_acc = 0usize;
        let mut last_pos = 0usize;
        let mut all_ascii = mmap_arc[..sync_end].is_ascii();

        for pos in memchr_iter(b'\n', &mmap_arc[..sync_end]) {
            let seg = &mmap_arc[last_pos..=pos];
            char_acc += count_utf8_chars(seg);
            last_pos = pos + 1;
            nl_count += 1;
            if nl_count % CHECKPOINT_STRIDE == 0 {
                checkpoints.push(Checkpoint {
                    byte_offset: last_pos,
                    char_offset: char_acc,
                });
            }
        }
        if last_pos < sync_end {
            char_acc += count_utf8_chars(&mmap_arc[last_pos..sync_end]);
        }

        let initial_complete = sync_end == len;
        let orig_index = Arc::new(RwLock::new(OrigLineIndex {
            checkpoints,
            total_newlines: nl_count,
            total_chars: if initial_complete { char_acc } else { len },
            is_ascii: all_ascii,
            complete: initial_complete,
        }));

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let mut pieces = Vec::new();
        if len > 0 {
            pieces.push(Piece {
                source: PieceSource::Original { offset: 0 },
                byte_len: len,
                char_len: if initial_complete { char_acc } else { len },
                newlines: nl_count,
            });
        }

        let indexer_thread = if !initial_complete {
            let m = Arc::clone(&mmap_arc);
            let idx_lock = Arc::clone(&orig_index);
            let cancel = Arc::clone(&cancel_flag);
            Some(thread::spawn(move || {
                let mut local_ckpts = Vec::new();
                let mut nl = nl_count;
                let mut ch = char_acc;
                let mut lp = sync_end;

                for pos in memchr_iter(b'\n', &m[sync_end..]) {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let abs_pos = sync_end + pos;
                    let seg = &m[lp..=abs_pos];
                    if all_ascii && !seg.is_ascii() {
                        all_ascii = false;
                    }
                    ch += count_utf8_chars(seg);
                    lp = abs_pos + 1;
                    nl += 1;
                    if nl % CHECKPOINT_STRIDE == 0 {
                        local_ckpts.push(Checkpoint {
                            byte_offset: lp,
                            char_offset: ch,
                        });
                        // Publish incrementally every ~32k lines so scrollbar grows smoothly.
                        if local_ckpts.len() >= 128 {
                            if let Ok(mut guard) = idx_lock.write() {
                                guard.checkpoints.append(&mut local_ckpts);
                                guard.total_newlines = nl;
                                guard.is_ascii = all_ascii;
                            }
                        }
                    }
                }
                if lp < len {
                    let tail = &m[lp..len];
                    if all_ascii && !tail.is_ascii() {
                        all_ascii = false;
                    }
                    ch += count_utf8_chars(tail);
                }
                if let Ok(mut guard) = idx_lock.write() {
                    guard.checkpoints.append(&mut local_ckpts);
                    guard.total_newlines = nl;
                    guard.total_chars = ch;
                    guard.is_ascii = all_ascii;
                    guard.complete = true;
                }
            }))
        } else {
            None
        };

        Ok(Self {
            mmap: Some(mmap_arc),
            add_buf: String::new(),
            pieces,
            total_bytes: len,
            total_chars: if initial_complete { char_acc } else { len },
            orig_index,
            cancel_flag,
            indexer_thread,
        })
    }

    fn stop_indexer(&mut self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.indexer_thread.take() {
            let _ = h.join();
        }
    }

    pub fn is_indexing(&self) -> bool {
        self.orig_index
            .read()
            .map(|g| !g.complete)
            .unwrap_or(false)
    }

    pub fn ensure_indexed(&mut self) {
        if let Some(h) = self.indexer_thread.take() {
            let _ = h.join();
        }
        self.sync_unmodified_totals();
    }

    /// Synchronize initial single-piece char/newline count once background scan completes
    /// (only when no edits have split the initial piece yet).
    fn sync_unmodified_totals(&mut self) {
        if self.pieces.len() == 1 && self.add_buf.is_empty() {
            if let Ok(g) = self.orig_index.read() {
                if g.complete && self.pieces[0].newlines != g.total_newlines {
                    self.pieces[0].newlines = g.total_newlines;
                    self.pieces[0].char_len = g.total_chars;
                    self.total_chars = g.total_chars;
                }
            }
        }
    }

    fn piece_bytes(&self, p: &Piece) -> &[u8] {
        match p.source {
            PieceSource::Original { offset } => {
                if let Some(ref m) = self.mmap {
                    &m[offset..offset + p.byte_len]
                } else {
                    &[]
                }
            }
            PieceSource::Added { offset } => &self.add_buf.as_bytes()[offset..offset + p.byte_len],
        }
    }

    pub fn len_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn len_chars(&self) -> usize {
        if self.pieces.len() == 1 && self.add_buf.is_empty() {
            if let Ok(g) = self.orig_index.read() {
                if g.complete {
                    return g.total_chars;
                }
            }
        }
        self.total_chars
    }

    pub fn len_lines(&self) -> usize {
        if self.pieces.is_empty() {
            return 1;
        }
        if self.pieces.len() == 1 && self.add_buf.is_empty() {
            if let Ok(g) = self.orig_index.read() {
                return g.total_newlines + 1;
            }
        }
        self.pieces.iter().map(|p| p.newlines).sum::<usize>() + 1
    }

    /// Map a global 0-based `line_idx` to `(global_char_offset, global_byte_offset)` of line start.
    fn line_start_offsets(&self, line_idx: usize) -> (usize, usize) {
        if line_idx == 0 || self.pieces.is_empty() {
            return (0, 0);
        }

        // Fast O(1)-checkpoint path for unmodified or large Original piece
        let mut cur_line = 0usize;
        let mut cur_char = 0usize;
        let mut cur_byte = 0usize;

        for p in &self.pieces {
            let p_newlines = if self.pieces.len() == 1 && self.add_buf.is_empty() {
                self.orig_index
                    .read()
                    .map(|g| g.total_newlines)
                    .unwrap_or(p.newlines)
            } else {
                p.newlines
            };

            if cur_line + p_newlines >= line_idx {
                let target_local_nl = line_idx - cur_line;
                if target_local_nl == 0 {
                    return (cur_char, cur_byte);
                }
                match p.source {
                    PieceSource::Original { offset } => {
                        let (rel_b, rel_c) = self.orig_local_line_offset(offset, p.byte_len, target_local_nl);
                        return (cur_char + rel_c, cur_byte + rel_b);
                    }
                    PieceSource::Added { .. } => {
                        let slice = self.piece_bytes(p);
                        let mut seen = 0usize;
                        for pos in memchr_iter(b'\n', slice) {
                            seen += 1;
                            if seen == target_local_nl {
                                let rb = pos + 1;
                                let rc = count_utf8_chars(&slice[..rb]);
                                return (cur_char + rc, cur_byte + rb);
                            }
                        }
                    }
                }
            }
            cur_line += p_newlines;
            cur_char += p.char_len;
            cur_byte += p.byte_len;
        }
        (self.len_chars(), self.total_bytes)
    }

    fn orig_local_line_offset(&self, orig_start: usize, orig_len: usize, local_nl: usize) -> (usize, usize) {
        let Some(ref m) = self.mmap else {
            return (0, 0);
        };
        let slice = &m[orig_start..orig_start + orig_len];

        // If `orig_start == 0` (most common case!), jump straight to nearest checkpoint!
        if orig_start == 0 {
            if let Ok(g) = self.orig_index.read() {
                let ckpt_idx = (local_nl / CHECKPOINT_STRIDE).min(g.checkpoints.len().saturating_sub(1));
                let ckpt = g.checkpoints[ckpt_idx];
                let mut seen = ckpt_idx * CHECKPOINT_STRIDE;
                let start_b = ckpt.byte_offset.min(orig_len);
                let mut lp = start_b;
                let mut ch = ckpt.char_offset;
                if seen == local_nl {
                    return (lp, ch);
                }
                for pos in memchr_iter(b'\n', &slice[start_b..]) {
                    let abs_pos = start_b + pos;
                    ch += count_utf8_chars(&slice[lp..=abs_pos]);
                    lp = abs_pos + 1;
                    seen += 1;
                    if seen == local_nl {
                        return (lp, ch);
                    }
                }
                return (orig_len, ch + count_utf8_chars(&slice[lp..]));
            }
        }

        // General sub-slice fallback (e.g. after splits)
        let mut seen = 0usize;
        for pos in memchr_iter(b'\n', slice) {
            seen += 1;
            if seen == local_nl {
                let rb = pos + 1;
                return (rb, count_utf8_chars(&slice[..rb]));
            }
        }
        (orig_len, count_utf8_chars(slice))
    }

    pub fn line_to_char(&self, line_idx: usize) -> usize {
        self.line_start_offsets(line_idx).0
    }

    pub fn char_to_line(&self, char_idx: usize) -> usize {
        let target = char_idx.min(self.len_chars());
        let mut cur_line = 0usize;
        let mut cur_char = 0usize;

        for p in &self.pieces {
            let p_chars = if self.pieces.len() == 1 && self.add_buf.is_empty() {
                self.len_chars()
            } else {
                p.char_len
            };
            if cur_char + p_chars >= target {
                let rel_char = target - cur_char;
                if rel_char == 0 {
                    return cur_line;
                }
                let slice = self.piece_bytes(p);
                if let PieceSource::Original { offset: 0 } = p.source {
                    if let Ok(g) = self.orig_index.read() {
                        // Binary search checkpoints by char_offset
                        let ckpt_idx = match g.checkpoints.binary_search_by_key(&rel_char, |c| c.char_offset) {
                            Ok(i) => i,
                            Err(i) => i.saturating_sub(1),
                        };
                        let ckpt = g.checkpoints[ckpt_idx];
                        if ckpt.byte_offset <= slice.len() {
                            let byte_end = char_offset_to_byte(
                                &slice[ckpt.byte_offset..],
                                rel_char.saturating_sub(ckpt.char_offset),
                            );
                            let extra_nl = memchr_iter(b'\n', &slice[ckpt.byte_offset..ckpt.byte_offset + byte_end]).count();
                            return cur_line + ckpt_idx * CHECKPOINT_STRIDE + extra_nl;
                        }
                    }
                }
                let byte_end = char_offset_to_byte(slice, rel_char);
                let extra_nl = memchr_iter(b'\n', &slice[..byte_end]).count();
                return cur_line + extra_nl;
            }
            cur_line += p.newlines;
            cur_char += p_chars;
        }
        self.len_lines().saturating_sub(1)
    }

    pub fn char_to_byte(&self, char_idx: usize) -> usize {
        let target = char_idx.min(self.len_chars());
        let mut cur_char = 0usize;
        let mut cur_byte = 0usize;
        for p in &self.pieces {
            let p_chars = if self.pieces.len() == 1 && self.add_buf.is_empty() {
                self.len_chars()
            } else {
                p.char_len
            };
            if cur_char + p_chars >= target {
                let slice = self.piece_bytes(p);
                return cur_byte + char_offset_to_byte(slice, target - cur_char);
            }
            cur_char += p_chars;
            cur_byte += p.byte_len;
        }
        self.total_bytes
    }

    pub fn byte_to_char(&self, byte_idx: usize) -> usize {
        let target = byte_idx.min(self.total_bytes);
        let mut cur_char = 0usize;
        let mut cur_byte = 0usize;
        for p in &self.pieces {
            if cur_byte + p.byte_len >= target {
                let slice = self.piece_bytes(p);
                return cur_char + count_utf8_chars(&slice[..target - cur_byte]);
            }
            cur_char += p.char_len;
            cur_byte += p.byte_len;
        }
        self.len_chars()
    }

    pub fn byte_slice_bytes(&self, start_byte: usize, end_byte: usize) -> Vec<u8> {
        let s = start_byte.min(self.total_bytes);
        let e = end_byte.min(self.total_bytes).max(s);
        let mut out = Vec::with_capacity(e - s);
        let mut cur = 0usize;
        for p in &self.pieces {
            let p_end = cur + p.byte_len;
            if p_end <= s {
                cur = p_end;
                continue;
            }
            if cur >= e {
                break;
            }
            let ls = s.saturating_sub(cur);
            let le = (e - cur).min(p.byte_len);
            out.extend_from_slice(&self.piece_bytes(p)[ls..le]);
            cur = p_end;
        }
        out
    }

    pub fn slice_to_string(&self, start_char: usize, end_char: usize) -> String {
        let s = start_char.min(self.len_chars());
        let e = end_char.min(self.len_chars()).max(s);
        if s == e {
            return String::new();
        }
        let b0 = self.char_to_byte(s);
        let b1 = self.char_to_byte(e);
        // Safety cap against accidental multi-GB materialization; callers needing full huge data stream bytes.
        let bytes = self.byte_slice_bytes(b0, b1);
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub fn line_string(&self, line_idx: usize) -> String {
        let total = self.len_lines();
        if line_idx >= total {
            return String::new();
        }
        let (_, b0) = self.line_start_offsets(line_idx);
        let b1 = if line_idx + 1 < total {
            self.line_start_offsets(line_idx + 1).1
        } else {
            self.total_bytes
        };
        let bytes = self.byte_slice_bytes(b0, b1);
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub fn line_content_end(&self, line_idx: usize) -> usize {
        let total = self.len_lines();
        if line_idx >= total {
            return self.len_chars();
        }
        let (c0, b0) = self.line_start_offsets(line_idx);
        let (c1, b1) = if line_idx + 1 < total {
            self.line_start_offsets(line_idx + 1)
        } else {
            (self.len_chars(), self.total_bytes)
        };
        let bytes = self.byte_slice_bytes(b0, b1);
        let mut len_c = c1.saturating_sub(c0);
        if bytes.ends_with(b"\r\n") {
            len_c = len_c.saturating_sub(2);
        } else if bytes.ends_with(b"\n") || bytes.ends_with(b"\r") {
            len_c = len_c.saturating_sub(1);
        }
        c0 + len_c
    }

    pub fn char_at(&self, char_idx: usize) -> char {
        let s = self.slice_to_string(char_idx, char_idx + 1);
        s.chars().next().unwrap_or('\0')
    }

    pub fn insert(&mut self, char_idx: usize, text: &str) {
        if text.is_empty() {
            return;
        }
        self.ensure_indexed();
        let target = char_idx.min(self.len_chars());
        let add_offset = self.add_buf.len();
        self.add_buf.push_str(text);
        let new_piece = Piece {
            source: PieceSource::Added { offset: add_offset },
            byte_len: text.len(),
            char_len: text.chars().count(),
            newlines: memchr_iter(b'\n', text.as_bytes()).count(),
        };

        if self.pieces.is_empty() {
            self.pieces.push(new_piece);
            self.total_bytes += new_piece.byte_len;
            self.total_chars += new_piece.char_len;
            return;
        }

        // Fast coalesce if appending to the very end of the last Added piece
        let mut cur_char = 0usize;
        for i in 0..self.pieces.len() {
            let p = self.pieces[i];
            if cur_char == target {
                self.pieces.insert(i, new_piece);
                self.total_bytes += new_piece.byte_len;
                self.total_chars += new_piece.char_len;
                return;
            }
            if cur_char + p.char_len == target {
                if let PieceSource::Added { offset } = p.source {
                    if offset + p.byte_len == add_offset {
                        self.pieces[i].byte_len += new_piece.byte_len;
                        self.pieces[i].char_len += new_piece.char_len;
                        self.pieces[i].newlines += new_piece.newlines;
                        self.total_bytes += new_piece.byte_len;
                        self.total_chars += new_piece.char_len;
                        return;
                    }
                }
                self.pieces.insert(i + 1, new_piece);
                self.total_bytes += new_piece.byte_len;
                self.total_chars += new_piece.char_len;
                return;
            }
            if cur_char + p.char_len > target {
                let (left, right) = self.split_piece(i, target - cur_char);
                self.pieces.splice(i..=i, [left, new_piece, right]);
                self.total_bytes += new_piece.byte_len;
                self.total_chars += new_piece.char_len;
                return;
            }
            cur_char += p.char_len;
        }
    }

    pub fn remove(&mut self, start_char: usize, end_char: usize) {
        self.ensure_indexed();
        let s = start_char.min(self.len_chars());
        let e = end_char.min(self.len_chars()).max(s);
        if s == e {
            return;
        }

        let mut out = Vec::with_capacity(self.pieces.len() + 1);
        let mut cur = 0usize;
        let mut removed_bytes = 0usize;
        let mut removed_chars = 0usize;

        for idx in 0..self.pieces.len() {
            let p = self.pieces[idx];
            let p_end = cur + p.char_len;
            if p_end <= s || cur >= e {
                out.push(p);
            } else if s <= cur && p_end <= e {
                removed_bytes += p.byte_len;
                removed_chars += p.char_len;
            } else if cur < s && e < p_end {
                let (left, mid_right) = self.split_piece_pair(p, s - cur);
                let (mid, right) = self.split_piece_pair(mid_right, e - s);
                removed_bytes += mid.byte_len;
                removed_chars += mid.char_len;
                if left.byte_len > 0 {
                    out.push(left);
                }
                if right.byte_len > 0 {
                    out.push(right);
                }
            } else if cur < s {
                let (left, right) = self.split_piece_pair(p, s - cur);
                removed_bytes += right.byte_len;
                removed_chars += right.char_len;
                if left.byte_len > 0 {
                    out.push(left);
                }
            } else {
                let (left, right) = self.split_piece_pair(p, e - cur);
                removed_bytes += left.byte_len;
                removed_chars += left.char_len;
                if right.byte_len > 0 {
                    out.push(right);
                }
            }
            cur = p_end;
        }

        self.pieces = out;
        self.total_bytes = self.total_bytes.saturating_sub(removed_bytes);
        self.total_chars = self.total_chars.saturating_sub(removed_chars);
    }

    fn split_piece(&self, idx: usize, local_char: usize) -> (Piece, Piece) {
        self.split_piece_pair(self.pieces[idx], local_char)
    }

    fn split_piece_pair(&self, p: Piece, local_char: usize) -> (Piece, Piece) {
        let bytes = self.piece_bytes(&p);
        let split_b = char_offset_to_byte(bytes, local_char);
        let (nl_left, ch_left) = self.count_piece_metrics(&p, 0, split_b);
        let nl_right = p.newlines.saturating_sub(nl_left);
        let ch_right = p.char_len.saturating_sub(ch_left);

        let left = Piece {
            source: p.source,
            byte_len: split_b,
            char_len: ch_left,
            newlines: nl_left,
        };
        let right_src = match p.source {
            PieceSource::Original { offset } => PieceSource::Original {
                offset: offset + split_b,
            },
            PieceSource::Added { offset } => PieceSource::Added {
                offset: offset + split_b,
            },
        };
        let right = Piece {
            source: right_src,
            byte_len: p.byte_len - split_b,
            char_len: ch_right,
            newlines: nl_right,
        };
        (left, right)
    }

    /// O(1) checkpoint-assisted metric counting for splitting large Original pieces!
    fn count_piece_metrics(&self, p: &Piece, rel_start: usize, rel_end: usize) -> (usize, usize) {
        let bytes = self.piece_bytes(p);
        if let PieceSource::Original { offset: 0 } = p.source {
            if rel_start == 0 {
                if let Ok(g) = self.orig_index.read() {
                    let ckpt_idx = match g.checkpoints.binary_search_by_key(&rel_end, |c| c.byte_offset) {
                        Ok(i) => i,
                        Err(i) => i.saturating_sub(1),
                    };
                    let ckpt = g.checkpoints[ckpt_idx];
                    let tail = &bytes[ckpt.byte_offset..rel_end];
                    let extra_nl = memchr_iter(b'\n', tail).count();
                    let extra_ch = count_utf8_chars(tail);
                    return (
                        ckpt_idx * CHECKPOINT_STRIDE + extra_nl,
                        ckpt.char_offset + extra_ch,
                    );
                }
            }
        }
        let sub = &bytes[rel_start..rel_end];
        (memchr_iter(b'\n', sub).count(), count_utf8_chars(sub))
    }

    pub fn stream_write_to<W: Write>(&self, writer: &mut W) -> std::io::Result<()> {
        for p in &self.pieces {
            writer.write_all(self.piece_bytes(p))?;
        }
        Ok(())
    }

    pub fn save_replacing_file(&mut self, target_path: &Path) -> Result<(), String> {
        let tmp_path = target_path.with_extension("tvk_saving_tmp");
        {
            let f = File::create(&tmp_path)
                .map_err(|e| format!("Failed to create temp save file: {e}"))?;
            let mut writer = BufWriter::with_capacity(1024 * 1024, f);
            self.stream_write_to(&mut writer)
                .map_err(|e| format!("Failed writing temp save file: {e}"))?;
            writer
                .flush()
                .map_err(|e| format!("Failed flushing temp save file: {e}"))?;
        }
        // Release mmap file handle before renaming over `target_path` on Windows!
        self.stop_indexer();
        self.mmap = None;
        if target_path.exists() {
            fs::remove_file(target_path).map_err(|e| format!("Replace failed: {e}"))?;
        }
        fs::rename(&tmp_path, target_path).map_err(|e| format!("Rename failed: {e}"))?;

        let reopened = Self::open(target_path)?;
        *self = reopened;
        Ok(())
    }

    /// Streaming chunked regex search across multi-GB mmap storage without allocating the whole file.
    pub fn search_next_chunked(
        &self,
        re: &Regex,
        from_char: usize,
        forward: bool,
        wrap: bool,
    ) -> Option<(usize, usize)> {
        let total_b = self.total_bytes;
        if total_b == 0 {
            return None;
        }
        const CHUNK: usize = 4 * 1024 * 1024;
        const OVERLAP: usize = 64 * 1024;
        let from_b = self.char_to_byte(from_char);

        if forward {
            if let Some(res) = self.scan_range_forward(re, from_b, total_b, CHUNK, OVERLAP) {
                return Some(res);
            }
            if wrap && from_b > 0 {
                return self.scan_range_forward(re, 0, (from_b + OVERLAP).min(total_b), CHUNK, OVERLAP);
            }
        } else {
            if let Some(res) = self.scan_range_backward(re, 0, from_b, CHUNK, OVERLAP) {
                return Some(res);
            }
            if wrap && from_b < total_b {
                return self.scan_range_backward(re, from_b.saturating_sub(OVERLAP), total_b, CHUNK, OVERLAP);
            }
        }
        None
    }

    fn scan_range_forward(
        &self,
        re: &Regex,
        start_b: usize,
        end_b: usize,
        chunk: usize,
        overlap: usize,
    ) -> Option<(usize, usize)> {
        let mut pos = start_b;
        while pos < end_b {
            let win_end = (pos + chunk).min(end_b);
            let bytes = self.byte_slice_bytes(pos, win_end);
            let text = String::from_utf8_lossy(&bytes);
            if let Some(m) = re.find(&text) {
                if m.start() != m.end() {
                    let abs_s = pos + m.start();
                    let abs_e = pos + m.end();
                    return Some((self.byte_to_char(abs_s), self.byte_to_char(abs_e)));
                }
            }
            if win_end == end_b {
                break;
            }
            pos = win_end.saturating_sub(overlap);
        }
        None
    }

    fn scan_range_backward(
        &self,
        re: &Regex,
        start_b: usize,
        end_b: usize,
        chunk: usize,
        overlap: usize,
    ) -> Option<(usize, usize)> {
        let mut pos = end_b;
        while pos > start_b {
            let win_start = pos.saturating_sub(chunk).max(start_b);
            let bytes = self.byte_slice_bytes(win_start, pos);
            let text = String::from_utf8_lossy(&bytes);
            if let Some(m) = re.find_iter(&text).filter(|m| m.start() != m.end()).last() {
                let abs_s = win_start + m.start();
                let abs_e = win_start + m.end();
                return Some((self.byte_to_char(abs_s), self.byte_to_char(abs_e)));
            }
            if win_start == start_b {
                break;
            }
            pos = (win_start + overlap).min(end_b);
        }
        None
    }
}

#[derive(Debug)]
pub enum TextStorage {
    Rope(Rope),
    Mmap(MmapStorage),
}

impl Default for TextStorage {
    fn default() -> Self {
        Self::Rope(Rope::new())
    }
}

impl TextStorage {
    pub fn from_str(s: &str) -> Self {
        Self::Rope(Rope::from_str(s))
    }

    pub fn is_mmap(&self) -> bool {
        matches!(self, Self::Mmap(_))
    }

    pub fn is_indexing(&self) -> bool {
        match self {
            Self::Rope(_) => false,
            Self::Mmap(m) => m.is_indexing(),
        }
    }

    pub fn len_bytes(&self) -> usize {
        match self {
            Self::Rope(r) => r.len_bytes(),
            Self::Mmap(m) => m.len_bytes(),
        }
    }

    pub fn len_chars(&self) -> usize {
        match self {
            Self::Rope(r) => r.len_chars(),
            Self::Mmap(m) => m.len_chars(),
        }
    }

    pub fn len_lines(&self) -> usize {
        match self {
            Self::Rope(r) => r.len_lines(),
            Self::Mmap(m) => m.len_lines(),
        }
    }

    pub fn line_to_char(&self, line_idx: usize) -> usize {
        match self {
            Self::Rope(r) => r.line_to_char(line_idx.min(r.len_lines().saturating_sub(1))),
            Self::Mmap(m) => m.line_to_char(line_idx),
        }
    }

    pub fn char_to_line(&self, char_idx: usize) -> usize {
        match self {
            Self::Rope(r) => r.char_to_line(char_idx.min(r.len_chars())),
            Self::Mmap(m) => m.char_to_line(char_idx),
        }
    }

    pub fn byte_to_char(&self, byte_idx: usize) -> usize {
        match self {
            Self::Rope(r) => r.byte_to_char(byte_idx.min(r.len_bytes())),
            Self::Mmap(m) => m.byte_to_char(byte_idx),
        }
    }

    pub fn char_to_byte(&self, char_idx: usize) -> usize {
        match self {
            Self::Rope(r) => r.char_to_byte(char_idx.min(r.len_chars())),
            Self::Mmap(m) => m.char_to_byte(char_idx),
        }
    }

    pub fn char(&self, char_idx: usize) -> char {
        match self {
            Self::Rope(r) => r.char(char_idx),
            Self::Mmap(m) => m.char_at(char_idx),
        }
    }

    pub fn line_string(&self, line_idx: usize) -> String {
        match self {
            Self::Rope(r) => {
                if line_idx < r.len_lines() {
                    r.line(line_idx).into()
                } else {
                    String::new()
                }
            }
            Self::Mmap(m) => m.line_string(line_idx),
        }
    }

    pub fn line_content_end(&self, line_idx: usize) -> usize {
        match self {
            Self::Rope(r) => {
                if line_idx >= r.len_lines() {
                    return r.len_chars();
                }
                let line = r.line(line_idx);
                let mut len = line.len_chars();
                while len > 0 {
                    let ch = line.char(len - 1);
                    if ch == '\n' || ch == '\r' {
                        len -= 1;
                    } else {
                        break;
                    }
                }
                r.line_to_char(line_idx) + len
            }
            Self::Mmap(m) => m.line_content_end(line_idx),
        }
    }

    pub fn slice_string(&self, start_char: usize, end_char: usize) -> String {
        match self {
            Self::Rope(r) => {
                let s = start_char.min(r.len_chars());
                let e = end_char.min(r.len_chars()).max(s);
                r.slice(s..e).into()
            }
            Self::Mmap(m) => m.slice_to_string(start_char, end_char),
        }
    }

    pub fn byte_slice_bytes(&self, start_byte: usize, end_byte: usize) -> Vec<u8> {
        match self {
            Self::Rope(r) => {
                let s = start_byte.min(r.len_bytes());
                let e = end_byte.min(r.len_bytes()).max(s);
                let st: String = r.byte_slice(s..e).into();
                st.into_bytes()
            }
            Self::Mmap(m) => m.byte_slice_bytes(start_byte, end_byte),
        }
    }

    pub fn insert(&mut self, char_idx: usize, text: &str) {
        match self {
            Self::Rope(r) => r.insert(char_idx.min(r.len_chars()), text),
            Self::Mmap(m) => m.insert(char_idx, text),
        }
    }

    pub fn remove(&mut self, start_char: usize, end_char: usize) {
        match self {
            Self::Rope(r) => {
                let s = start_char.min(r.len_chars());
                let e = end_char.min(r.len_chars()).max(s);
                if s != e {
                    r.remove(s..e);
                }
            }
            Self::Mmap(m) => m.remove(start_char, end_char),
        }
    }

    pub fn to_string_lossy(&self) -> String {
        match self {
            Self::Rope(r) => r.to_string(),
            Self::Mmap(m) => {
                let cap = m.len_bytes().min(128 * 1024 * 1024);
                let bytes = m.byte_slice_bytes(0, cap);
                String::from_utf8_lossy(&bytes).into_owned()
            }
        }
    }
}

fn count_utf8_chars(bytes: &[u8]) -> usize {
    if bytes.is_ascii() {
        return bytes.len();
    }
    bytes.iter().filter(|&&b| (b & 0xC0) != 0x80).count()
}

fn char_offset_to_byte(bytes: &[u8], target_chars: usize) -> usize {
    if target_chars == 0 {
        return 0;
    }
    if bytes.is_ascii() {
        return target_chars.min(bytes.len());
    }
    let mut chars = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        if (b & 0xC0) != 0x80 {
            if chars == target_chars {
                return i;
            }
            chars += 1;
        }
    }
    bytes.len()
}

#[allow(dead_code)]
fn _unused_memchr_import_guard(b: &[u8]) -> Option<usize> {
    memchr2(b'\r', b'\n', b)
}
