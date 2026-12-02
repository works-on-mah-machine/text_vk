use crate::buffer::selection::SelectionSet;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// Atomic char-offset replacement. `start..end` is in pre-edit coordinates for forward application.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditDelta {
    pub start: usize,
    pub end: usize,
    pub inserted: String,
    pub deleted: String,
}

/// Maximum combined payload bytes retained across undo transactions so repeated large replacements stay bounded.
const MAX_HISTORY_BYTES: usize = 128 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Transaction {
    pub id: u64,
    pub edits: Vec<EditDelta>,
    pub before_sel: SelectionSet,
    pub after_sel: SelectionSet,
    pub coalesce_key: Option<String>,
}

impl Transaction {
    pub fn approx_bytes(&self) -> usize {
        self.edits
            .iter()
            .map(|e| e.inserted.len() + e.deleted.len())
            .sum()
    }
}

#[derive(Debug)]
pub struct History {
    pub undo_stack: Vec<Transaction>,
    pub redo_stack: Vec<Transaction>,
    pub selection_history: Vec<SelectionSet>,
    pub selection_redo: Vec<SelectionSet>,
    next_id: u64,
    saved_revision: u64,
    current_revision: u64,
    last_edit_time: Option<Instant>,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    pub fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selection_history: Vec::new(),
            selection_redo: Vec::new(),
            next_id: 1,
            saved_revision: 0,
            current_revision: 0,
            last_edit_time: None,
        }
    }

    pub fn mark_saved(&mut self) {
        self.saved_revision = self.current_revision;
    }

    pub fn is_dirty(&self) -> bool {
        self.current_revision != self.saved_revision
    }

    pub fn revision(&self) -> u64 {
        self.current_revision
    }

    pub fn record_selection_jump(&mut self, sel: &SelectionSet) {
        if self.selection_history.last() != Some(sel) {
            self.selection_history.push(sel.clone());
            if self.selection_history.len() > 256 {
                self.selection_history.remove(0);
            }
            self.selection_redo.clear();
        }
    }

    pub fn push(
        &mut self,
        edits: Vec<EditDelta>,
        before_sel: SelectionSet,
        after_sel: SelectionSet,
        coalesce_key: Option<&str>,
    ) {
        if edits.is_empty() {
            return;
        }
        let now = Instant::now();
        let can_coalesce = coalesce_key.is_some()
            && self
                .last_edit_time
                .map(|t| now.duration_since(t) < Duration::from_millis(450))
                .unwrap_or(false)
            && self
                .undo_stack
                .last()
                .and_then(|tx| tx.coalesce_key.as_deref())
                == coalesce_key
            && edits.len() == 1
            && self
                .undo_stack
                .last()
                .map(|tx| tx.edits.len() == 1)
                .unwrap_or(false);

        if can_coalesce && coalesce_key == Some("typing") {
            let new_e = &edits[0];
            if let Some(last_tx) = self.undo_stack.last_mut() {
                let prev = &mut last_tx.edits[0];
                // Contiguous forward single/small typing insert
                if prev.deleted.is_empty()
                    && new_e.deleted.is_empty()
                    && new_e.start == prev.start + prev.inserted.chars().count()
                {
                    prev.inserted.push_str(&new_e.inserted);
                    last_tx.after_sel = after_sel;
                    self.redo_stack.clear();
                    self.last_edit_time = Some(now);
                    return;
                }
            }
        }

        let id = self.next_id;
        self.next_id += 1;
        self.current_revision = id;
        let tx = Transaction {
            id,
            edits,
            before_sel,
            after_sel,
            coalesce_key: coalesce_key.map(|s| s.to_string()),
        };
        let tx_bytes = tx.approx_bytes();
        self.undo_stack.push(tx);

        // Evict oldest undo transactions if total retained byte payload exceeds MAX_HISTORY_BYTES
        // (always retaining at least the newest transaction if <= MAX_HISTORY_BYTES).
        let mut total_bytes: usize = self.undo_stack.iter().map(Transaction::approx_bytes).sum();
        while (self.undo_stack.len() > 4096 || (total_bytes > MAX_HISTORY_BYTES && self.undo_stack.len() > 1))
            && !self.undo_stack.is_empty()
        {
            let dropped = self.undo_stack.remove(0);
            total_bytes = total_bytes.saturating_sub(dropped.approx_bytes());
        }
        let _ = tx_bytes;
        self.redo_stack.clear();
        self.last_edit_time = Some(now);
    }

    pub fn pop_undo(&mut self) -> Option<Transaction> {
        let tx = self.undo_stack.pop()?;
        self.redo_stack.push(tx.clone());
        self.current_revision = self.undo_stack.last().map(|t| t.id).unwrap_or(0);
        self.last_edit_time = None;
        Some(tx)
    }

    pub fn pop_redo(&mut self) -> Option<Transaction> {
        let tx = self.redo_stack.pop()?;
        self.current_revision = tx.id;
        self.undo_stack.push(tx.clone());
        self.last_edit_time = None;
        Some(tx)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum MacroAction {
    InsertText(String),
    Newline,
    Backspace,
    Delete,
    Move(String, bool), // move kind name + extend
    DuplicateLine,
    DeleteLine,
    JoinLines,
    ToggleComment,
    Indent,
    Unindent,
    ToUpper,
    ToLower,
    TrimTrailing,
    SelectLine,
    QuickAddNext,
}

#[derive(Debug, Default, Clone)]
pub struct MacroRecorder {
    pub recording: bool,
    pub actions: Vec<MacroAction>,
}

impl MacroRecorder {
    pub fn toggle(&mut self) -> bool {
        self.recording = !self.recording;
        if self.recording {
            self.actions.clear();
        }
        self.recording
    }

    pub fn record(&mut self, action: MacroAction) {
        if self.recording {
            self.actions.push(action);
        }
    }
}
