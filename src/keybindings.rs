use eframe::egui::{self, Key};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyCombo {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key_name: String,
}

impl KeyCombo {
    pub fn new(ctrl: bool, shift: bool, alt: bool, key: Key) -> Self {
        Self {
            ctrl,
            shift,
            alt,
            key_name: key.name().to_string(),
        }
    }

    pub fn display(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        let k = match self.key_name.as_str() {
            "Slash" => "/",
            "Questionmark" => "?",
            "Equals" => "=",
            "Plus" => "+",
            "Minus" => "-",
            "OpenBracket" => "[",
            "CloseBracket" => "]",
            "ArrowUp" => "Up",
            "ArrowDown" => "Down",
            "ArrowLeft" => "Left",
            "ArrowRight" => "Right",
            "Space" => "Space",
            other => other,
        };
        parts.push(k.to_string());
        parts.join("+")
    }

    pub fn matches(&self, key: Key, mods: egui::Modifiers) -> bool {
        if self.ctrl != mods.ctrl || self.shift != mods.shift || self.alt != mods.alt {
            return false;
        }
        if let Some(target_key) = Key::from_name(&self.key_name) {
            if target_key == key {
                return true;
            }
            // Windows keyboards often report Questionmark when Shift+Slash is pressed,
            // or Plus when Shift+Equals is pressed.
            if target_key == Key::Slash && key == Key::Questionmark {
                return true;
            }
            if target_key == Key::Equals && key == Key::Plus {
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BindingDef {
    pub id: &'static str,
    pub category: &'static str,
    pub label: &'static str,
    pub default_combo: Option<KeyCombo>,
    pub chord_hint: &'static str,
    pub editor_only: bool,
}

pub fn all_binding_defs() -> Vec<BindingDef> {
    use Key::*;
    let k = KeyCombo::new;
    vec![
        // File
        BindingDef { id: "file_new", category: "File", label: "New File", default_combo: Some(k(true, false, false, N)), chord_hint: "", editor_only: false },
        BindingDef { id: "file_open", category: "File", label: "Open File...", default_combo: Some(k(true, false, false, O)), chord_hint: "", editor_only: false },
        BindingDef { id: "file_open_folder", category: "File", label: "Open Folder...", default_combo: Some(k(true, true, false, O)), chord_hint: "", editor_only: false },
        BindingDef { id: "file_save", category: "File", label: "Save", default_combo: Some(k(true, false, false, S)), chord_hint: "", editor_only: false },
        BindingDef { id: "file_save_as", category: "File", label: "Save As...", default_combo: Some(k(true, true, false, S)), chord_hint: "", editor_only: false },
        BindingDef { id: "file_save_all", category: "File", label: "Save All", default_combo: Some(k(true, false, true, S)), chord_hint: "", editor_only: false },
        BindingDef { id: "file_reload", category: "File", label: "Reload from Disk", default_combo: Some(k(false, false, false, F5)), chord_hint: "", editor_only: false },
        BindingDef { id: "file_close", category: "File", label: "Close Tab", default_combo: Some(k(true, false, false, W)), chord_hint: "", editor_only: false },
        BindingDef { id: "file_reopen_closed", category: "File", label: "Reopen Closed Tab", default_combo: Some(k(true, true, false, T)), chord_hint: "", editor_only: false },
        // Edit
        BindingDef { id: "edit_undo", category: "Edit", label: "Undo", default_combo: Some(k(true, false, false, Z)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_redo", category: "Edit", label: "Redo", default_combo: Some(k(true, false, false, Y)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_soft_undo", category: "Edit", label: "Soft Undo (Selection)", default_combo: Some(k(true, false, false, U)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_soft_redo", category: "Edit", label: "Soft Redo (Selection)", default_combo: Some(k(true, true, false, U)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_duplicate", category: "Edit", label: "Duplicate Line / Selection", default_combo: Some(k(true, true, false, D)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_delete_line", category: "Edit", label: "Delete Line", default_combo: Some(k(true, true, false, K)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_delete_to_eol", category: "Edit", label: "Delete to Line End", default_combo: None, chord_hint: "Ctrl+K, Ctrl+K", editor_only: true },
        BindingDef { id: "edit_delete_to_bol", category: "Edit", label: "Delete to Line Start", default_combo: None, chord_hint: "Ctrl+K, Backspace", editor_only: true },
        BindingDef { id: "edit_insert_line_after", category: "Edit", label: "Insert Line After", default_combo: Some(k(true, false, false, Enter)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_insert_line_before", category: "Edit", label: "Insert Line Before", default_combo: Some(k(true, true, false, Enter)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_move_line_up", category: "Edit", label: "Move Line Up", default_combo: Some(k(true, true, false, ArrowUp)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_move_line_down", category: "Edit", label: "Move Line Down", default_combo: Some(k(true, true, false, ArrowDown)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_indent", category: "Edit", label: "Indent Lines", default_combo: Some(k(true, false, false, CloseBracket)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_unindent", category: "Edit", label: "Unindent Lines", default_combo: Some(k(true, false, false, OpenBracket)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_fold_toggle", category: "Edit", label: "Toggle Fold at Caret", default_combo: Some(k(true, true, false, OpenBracket)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_unfold_at", category: "Edit", label: "Unfold at Caret", default_combo: Some(k(true, true, false, CloseBracket)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_unfold_all", category: "Edit", label: "Unfold All Regions", default_combo: None, chord_hint: "Ctrl+K, Ctrl+0", editor_only: false },
        BindingDef { id: "edit_join_lines", category: "Edit", label: "Join Lines", default_combo: Some(k(true, false, false, J)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_comment", category: "Edit", label: "Toggle Line Comment", default_combo: Some(k(true, false, false, Slash)), chord_hint: "", editor_only: true },
        BindingDef { id: "edit_block_comment", category: "Edit", label: "Toggle Block Comment", default_combo: Some(k(true, true, false, Slash)), chord_hint: "", editor_only: true },
        BindingDef { id: "tool_column_editor", category: "Edit", label: "Column Editor (Numbers / Text)...", default_combo: Some(k(false, false, true, C)), chord_hint: "", editor_only: false },
        // Selection
        BindingDef { id: "sel_quick_add", category: "Selection", label: "Quick Add Next", default_combo: Some(k(true, false, false, D)), chord_hint: "", editor_only: true },
        BindingDef { id: "sel_skip_next", category: "Selection", label: "Skip and Add Next", default_combo: None, chord_hint: "Ctrl+K, Ctrl+D", editor_only: true },
        BindingDef { id: "sel_all_occ", category: "Selection", label: "Select All Occurrences", default_combo: Some(k(false, false, true, F3)), chord_hint: "", editor_only: true },
        BindingDef { id: "sel_split_lines", category: "Selection", label: "Split Selection into Lines", default_combo: Some(k(true, true, false, L)), chord_hint: "", editor_only: true },
        BindingDef { id: "sel_expand_line", category: "Selection", label: "Expand Selection to Line", default_combo: Some(k(true, false, false, L)), chord_hint: "", editor_only: true },
        BindingDef { id: "sel_expand_brackets", category: "Selection", label: "Expand Selection to Brackets", default_combo: Some(k(true, true, false, M)), chord_hint: "", editor_only: true },
        // Find
        BindingDef { id: "find_open", category: "Find", label: "Find in Buffer", default_combo: Some(k(true, false, false, F)), chord_hint: "", editor_only: false },
        BindingDef { id: "find_replace", category: "Find", label: "Replace in Buffer", default_combo: Some(k(true, false, false, H)), chord_hint: "", editor_only: false },
        BindingDef { id: "find_incremental", category: "Find", label: "Incremental Search", default_combo: Some(k(true, false, false, I)), chord_hint: "", editor_only: false },
        BindingDef { id: "find_in_files", category: "Find", label: "Find / Replace in Files...", default_combo: Some(k(true, true, false, F)), chord_hint: "", editor_only: false },
        // Goto & Navigation
        BindingDef { id: "goto_anything", category: "Goto", label: "Goto Anything...", default_combo: Some(k(true, false, false, P)), chord_hint: "", editor_only: false },
        BindingDef { id: "goto_symbol", category: "Goto", label: "Goto Symbol...", default_combo: Some(k(true, false, false, R)), chord_hint: "", editor_only: false },
        BindingDef { id: "goto_line", category: "Goto", label: "Goto Line...", default_combo: Some(k(true, false, false, G)), chord_hint: "", editor_only: false },
        BindingDef { id: "goto_bracket", category: "Goto", label: "Goto Matching Bracket", default_combo: Some(k(true, false, false, M)), chord_hint: "", editor_only: true },
        BindingDef { id: "goto_back", category: "Goto", label: "Jump Back", default_combo: Some(k(false, false, true, Minus)), chord_hint: "", editor_only: false },
        BindingDef { id: "goto_forward", category: "Goto", label: "Jump Forward", default_combo: Some(k(false, true, true, Minus)), chord_hint: "", editor_only: false },
        BindingDef { id: "tab_next", category: "Goto", label: "Next Tab", default_combo: Some(k(true, false, false, PageDown)), chord_hint: "Ctrl+Tab", editor_only: false },
        BindingDef { id: "tab_prev", category: "Goto", label: "Previous Tab", default_combo: Some(k(true, false, false, PageUp)), chord_hint: "Ctrl+Shift+Tab", editor_only: false },
        BindingDef { id: "pane_next", category: "Goto", label: "Focus Next Pane", default_combo: Some(k(false, false, false, F6)), chord_hint: "", editor_only: false },
        // Bookmarks & Sort
        BindingDef { id: "bookmark_toggle", category: "Bookmarks", label: "Toggle Bookmark", default_combo: Some(k(true, false, false, F2)), chord_hint: "", editor_only: false },
        BindingDef { id: "bookmark_next", category: "Bookmarks", label: "Next Bookmark", default_combo: Some(k(false, false, false, F2)), chord_hint: "", editor_only: false },
        BindingDef { id: "bookmark_prev", category: "Bookmarks", label: "Previous Bookmark", default_combo: Some(k(false, true, false, F2)), chord_hint: "", editor_only: false },
        BindingDef { id: "bookmark_clear", category: "Bookmarks", label: "Clear All Bookmarks", default_combo: Some(k(true, true, false, F2)), chord_hint: "", editor_only: false },
        BindingDef { id: "sort_asc_i", category: "Line Ops", label: "Sort Lines (Case Insensitive)", default_combo: Some(k(false, false, false, F9)), chord_hint: "", editor_only: false },
        BindingDef { id: "sort_asc_s", category: "Line Ops", label: "Sort Lines (Case Sensitive)", default_combo: Some(k(true, false, false, F9)), chord_hint: "", editor_only: false },
        BindingDef { id: "sort_desc_i", category: "Line Ops", label: "Sort Lines Descending", default_combo: Some(k(false, true, false, F9)), chord_hint: "", editor_only: false },
        BindingDef { id: "sort_num_asc", category: "Line Ops", label: "Sort Lines Numeric", default_combo: Some(k(false, false, true, F9)), chord_hint: "", editor_only: false },
        BindingDef { id: "sort_reverse", category: "Line Ops", label: "Reverse Lines", default_combo: Some(k(true, true, false, F9)), chord_hint: "", editor_only: false },
        BindingDef { id: "sort_shuffle", category: "Line Ops", label: "Shuffle Lines", default_combo: Some(k(false, true, true, F9)), chord_hint: "", editor_only: false },
        BindingDef { id: "line_rem_empty", category: "Line Ops", label: "Remove Empty Lines", default_combo: Some(k(false, true, true, E)), chord_hint: "", editor_only: false },
        BindingDef { id: "line_rem_blank", category: "Line Ops", label: "Remove Blank-Only Lines", default_combo: Some(k(false, true, true, L)), chord_hint: "", editor_only: false },
        BindingDef { id: "line_rem_dup", category: "Line Ops", label: "Remove Duplicate Lines", default_combo: Some(k(false, true, true, D)), chord_hint: "", editor_only: false },
        BindingDef { id: "line_rem_cdup", category: "Line Ops", label: "Remove Consecutive Duplicates", default_combo: Some(k(false, true, true, C)), chord_hint: "", editor_only: false },
        BindingDef { id: "blank_trim_trail", category: "Blank Ops", label: "Trim Trailing Whitespace", default_combo: Some(k(true, false, true, Space)), chord_hint: "", editor_only: false },
        BindingDef { id: "blank_trim_lead", category: "Blank Ops", label: "Trim Leading Whitespace", default_combo: None, chord_hint: "", editor_only: false },
        BindingDef { id: "blank_trim_both", category: "Blank Ops", label: "Trim Leading & Trailing", default_combo: None, chord_hint: "", editor_only: false },
        BindingDef { id: "blank_tabs_to_spaces", category: "Blank Ops", label: "TAB to Space", default_combo: None, chord_hint: "", editor_only: false },
        BindingDef { id: "blank_spaces_to_tabs", category: "Blank Ops", label: "Space to TAB (Leading)", default_combo: None, chord_hint: "", editor_only: false },
        BindingDef { id: "blank_eol_to_space", category: "Blank Ops", label: "EOL to Space", default_combo: None, chord_hint: "", editor_only: false },
        BindingDef { id: "eol_lf", category: "Blank Ops", label: "Convert EOL to LF (Unix)", default_combo: None, chord_hint: "", editor_only: false },
        BindingDef { id: "eol_crlf", category: "Blank Ops", label: "Convert EOL to CRLF (Windows)", default_combo: None, chord_hint: "", editor_only: false },
        BindingDef { id: "eol_cr", category: "Blank Ops", label: "Convert EOL to CR (Classic)", default_combo: None, chord_hint: "", editor_only: false },
        BindingDef { id: "case_upper", category: "Case", label: "UPPERCASE", default_combo: None, chord_hint: "Ctrl+K, Ctrl+U", editor_only: false },
        BindingDef { id: "case_lower", category: "Case", label: "lowercase", default_combo: None, chord_hint: "Ctrl+K, Ctrl+L", editor_only: false },
        BindingDef { id: "case_title", category: "Case", label: "Proper / Title Case", default_combo: None, chord_hint: "Ctrl+K, Ctrl+P", editor_only: false },
        BindingDef { id: "case_sentence", category: "Case", label: "Sentence case", default_combo: None, chord_hint: "", editor_only: false },
        BindingDef { id: "case_invert", category: "Case", label: "iNVERT cASE", default_combo: None, chord_hint: "Ctrl+K, Ctrl+I", editor_only: false },
        BindingDef { id: "case_random", category: "Case", label: "rAnDoM cAsE", default_combo: None, chord_hint: "", editor_only: false },
        // View & Layout
        BindingDef { id: "view_sidebar", category: "View", label: "Toggle Sidebar", default_combo: Some(k(true, false, false, B)), chord_hint: "Ctrl+K, Ctrl+B", editor_only: false },
        BindingDef { id: "view_minimap", category: "View", label: "Toggle Minimap", default_combo: None, chord_hint: "Ctrl+K, Ctrl+M", editor_only: false },
        BindingDef { id: "view_word_wrap", category: "View", label: "Toggle Word Wrap", default_combo: Some(k(false, false, true, Z)), chord_hint: "", editor_only: false },
        BindingDef { id: "view_whitespace", category: "View", label: "Show White Space & TAB", default_combo: None, chord_hint: "Ctrl+K, Ctrl+W", editor_only: false },
        BindingDef { id: "view_eol", category: "View", label: "Show End of Line", default_combo: None, chord_hint: "Ctrl+K, Ctrl+E", editor_only: false },
        BindingDef { id: "view_hex", category: "View", label: "Toggle Hex View", default_combo: Some(k(true, false, true, H)), chord_hint: "", editor_only: false },
        BindingDef { id: "view_tail", category: "View", label: "Toggle Tail / Monitor Mode", default_combo: Some(k(true, false, true, T)), chord_hint: "", editor_only: false },
        BindingDef { id: "view_distraction_free", category: "View", label: "Toggle Distraction Free", default_combo: Some(k(false, true, false, F11)), chord_hint: "", editor_only: false },
        BindingDef { id: "view_fullscreen", category: "View", label: "Toggle Fullscreen", default_combo: Some(k(false, false, false, F11)), chord_hint: "", editor_only: false },
        BindingDef { id: "view_zoom_in", category: "View", label: "Zoom In Font", default_combo: Some(k(true, false, false, Equals)), chord_hint: "", editor_only: false },
        BindingDef { id: "view_zoom_out", category: "View", label: "Zoom Out Font", default_combo: Some(k(true, false, false, Minus)), chord_hint: "", editor_only: false },
        BindingDef { id: "view_zoom_reset", category: "View", label: "Reset Font Zoom", default_combo: Some(k(true, false, false, Num0)), chord_hint: "", editor_only: false },
        BindingDef { id: "pref_syntax", category: "View", label: "Set Syntax / Language...", default_combo: Some(k(true, false, true, Y)), chord_hint: "", editor_only: false },
        BindingDef { id: "pref_theme", category: "View", label: "Select Color Scheme...", default_combo: None, chord_hint: "Ctrl+K, Ctrl+T", editor_only: false },
        BindingDef { id: "layout_1", category: "Layout", label: "Single Pane", default_combo: Some(k(false, true, true, Num1)), chord_hint: "", editor_only: false },
        BindingDef { id: "layout_2col", category: "Layout", label: "2 Columns", default_combo: Some(k(false, true, true, Num2)), chord_hint: "", editor_only: false },
        BindingDef { id: "layout_3col", category: "Layout", label: "3 Columns", default_combo: Some(k(false, true, true, Num3)), chord_hint: "", editor_only: false },
        BindingDef { id: "layout_4col", category: "Layout", label: "4 Columns", default_combo: Some(k(false, true, true, Num4)), chord_hint: "", editor_only: false },
        BindingDef { id: "layout_grid", category: "Layout", label: "Grid (2x2)", default_combo: Some(k(false, true, true, Num5)), chord_hint: "", editor_only: false },
        BindingDef { id: "layout_2row", category: "Layout", label: "2 Rows", default_combo: Some(k(false, true, true, Num8)), chord_hint: "", editor_only: false },
        BindingDef { id: "pane_clone", category: "Layout", label: "Clone File to Other Pane", default_combo: Some(k(true, false, true, C)), chord_hint: "", editor_only: false },
        // Macro & Tools
        BindingDef { id: "macro_record", category: "Macro", label: "Start / Stop Recording", default_combo: Some(k(true, true, false, R)), chord_hint: "", editor_only: false },
        BindingDef { id: "macro_play", category: "Macro", label: "Playback Once", default_combo: Some(k(true, true, false, Q)), chord_hint: "", editor_only: false },
        BindingDef { id: "macro_run_n", category: "Macro", label: "Run Macro Multiple Times...", default_combo: Some(k(true, false, true, Q)), chord_hint: "", editor_only: false },
        BindingDef { id: "macro_save_named", category: "Macro", label: "Save Current Macro...", default_combo: Some(k(true, false, true, W)), chord_hint: "", editor_only: false },
        BindingDef { id: "cmd_palette", category: "Tools", label: "Command Palette...", default_combo: Some(k(true, true, false, P)), chord_hint: "", editor_only: false },
        BindingDef { id: "pref_keybindings", category: "Tools", label: "Keyboard Shortcuts / Key Bindings...", default_combo: Some(k(false, false, false, F1)), chord_hint: "Ctrl+K, Ctrl+S", editor_only: false },
        BindingDef { id: "tool_summary", category: "Tools", label: "Document Summary / Stats...", default_combo: Some(k(true, false, true, I)), chord_hint: "", editor_only: false },
        BindingDef { id: "tool_json_pretty", category: "Tools", label: "JSON Pretty Print", default_combo: Some(k(true, false, true, J)), chord_hint: "", editor_only: false },
        BindingDef { id: "tool_json_minify", category: "Tools", label: "JSON Minify", default_combo: Some(k(true, false, true, M)), chord_hint: "", editor_only: false },
        BindingDef { id: "tool_b64_enc", category: "Tools", label: "Base64 Encode", default_combo: Some(k(true, false, true, B)), chord_hint: "", editor_only: false },
        BindingDef { id: "tool_b64_dec", category: "Tools", label: "Base64 Decode", default_combo: Some(k(false, true, true, B)), chord_hint: "", editor_only: false },
        BindingDef { id: "tool_url_enc", category: "Tools", label: "URL Encode", default_combo: Some(k(true, false, true, U)), chord_hint: "", editor_only: false },
        BindingDef { id: "tool_url_dec", category: "Tools", label: "URL Decode", default_combo: Some(k(false, true, true, U)), chord_hint: "", editor_only: false },
        BindingDef { id: "tool_hashes", category: "Tools", label: "MD5 / SHA-1 / SHA-256 Digest...", default_combo: Some(k(true, false, true, G)), chord_hint: "", editor_only: false },
        BindingDef { id: "tool_ascii", category: "Tools", label: "Character / ASCII Panel...", default_combo: Some(k(true, false, true, A)), chord_hint: "", editor_only: false },
        BindingDef { id: "tool_clipboard", category: "Tools", label: "Clipboard History Ring...", default_combo: Some(k(true, true, false, V)), chord_hint: "", editor_only: false },
        BindingDef { id: "diff_disk", category: "Diff", label: "Compare Active Tab vs Disk", default_combo: Some(k(true, false, true, K)), chord_hint: "", editor_only: false },
        BindingDef { id: "diff_tabs", category: "Diff", label: "Compare Active Tab vs Next Tab", default_combo: Some(k(true, false, true, X)), chord_hint: "", editor_only: false },
        BindingDef { id: "diff_pick_files", category: "Diff", label: "Compare Two Disk Files...", default_combo: Some(k(true, false, true, F)), chord_hint: "", editor_only: false },
        BindingDef { id: "style_1", category: "Style", label: "Style Token 1 (Blue)", default_combo: Some(k(false, false, true, Num1)), chord_hint: "", editor_only: false },
        BindingDef { id: "style_2", category: "Style", label: "Style Token 2 (Amber)", default_combo: Some(k(false, false, true, Num2)), chord_hint: "", editor_only: false },
        BindingDef { id: "style_3", category: "Style", label: "Style Token 3 (Green)", default_combo: Some(k(false, false, true, Num3)), chord_hint: "", editor_only: false },
        BindingDef { id: "style_4", category: "Style", label: "Style Token 4 (Magenta)", default_combo: Some(k(false, false, true, Num4)), chord_hint: "", editor_only: false },
        BindingDef { id: "style_5", category: "Style", label: "Style Token 5 (Red)", default_combo: Some(k(false, false, true, Num5)), chord_hint: "", editor_only: false },
        BindingDef { id: "style_clear", category: "Style", label: "Clear All Style Tokens", default_combo: Some(k(false, false, true, Num0)), chord_hint: "", editor_only: false },
    ]
}

#[derive(Debug, Clone)]
pub struct KeyBindings {
    pub defs: Vec<BindingDef>,
    pub overrides: HashMap<String, Option<KeyCombo>>,
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self::load()
    }
}

impl KeyBindings {
    pub fn file_path() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("TextVK").join("keybindings.json"))
    }

    pub fn load() -> Self {
        let defs = all_binding_defs();
        let overrides = Self::file_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        Self { defs, overrides }
    }

    pub fn save(&self) {
        if let Some(p) = Self::file_path() {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string_pretty(&self.overrides) {
                let _ = fs::write(p, json);
            }
        }
    }

    pub fn combo_for(&self, id: &str) -> Option<KeyCombo> {
        if let Some(ov) = self.overrides.get(id) {
            return ov.clone();
        }
        self.defs
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| d.default_combo.clone())
    }

    pub fn shortcut_label(&self, id: &str) -> String {
        if let Some(c) = self.combo_for(id) {
            return c.display();
        }
        self.defs
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.chord_hint.to_string())
            .unwrap_or_default()
    }

    pub fn set_binding(&mut self, id: &str, combo: Option<KeyCombo>) {
        self.overrides.insert(id.to_string(), combo);
        self.save();
    }

    pub fn reset_all(&mut self) {
        self.overrides.clear();
        self.save();
    }

    /// Match a key press against active keybindings, returning the command id if matched.
    pub fn find_match(&self, key: Key, mods: egui::Modifiers, editor_focused: bool) -> Option<&'static str> {
        for def in &self.defs {
            if def.editor_only && !editor_focused {
                continue;
            }
            if let Some(combo) = self.combo_for(def.id) {
                if combo.matches(key, mods) {
                    return Some(def.id);
                }
            }
        }
        None
    }
}
