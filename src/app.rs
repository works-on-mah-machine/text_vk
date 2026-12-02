use eframe::egui::{self, Color32, Key, Pos2, RichText, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use text_vk::buffer::edit_ops::{CaseMode, SortMode};
use text_vk::buffer::history::{MacroAction, MacroRecorder};
use text_vk::buffer::selection::{find_matching_bracket, word_range_at, MoveKind, Region, SelectionSet};
use text_vk::buffer::{Document, EolKind, TextEncoding};
use text_vk::diff::LocalDiffView;
use text_vk::keybindings::KeyBindings;
use text_vk::search::{
    find_all_and_select, find_next_in_doc, replace_current_and_next, replace_in_folder,
    search_in_folder,
};
use text_vk::syntax::symbols::extract_symbols;
use text_vk::syntax::{DocumentSyntaxCache, SyntaxEngine};
use text_vk::tools::{
    base64_decode, base64_encode, compute_hashes, json_minify, json_pretty, url_decode, url_encode,
};
use text_vk::ui::editor_view::{
    collect_buffer_completions, ensure_caret_visible, handle_editor_key_events, show_editor_canvas,
    EditorDisplaySettings, EditorInteractionState, LineGalleyCache,
};
use text_vk::ui::find_panel::{show_find_panel, FindPanelAction, FindPanelMode, FindPanelState};
use text_vk::ui::overlays::{
    format_column_number, show_diff_view, show_overlays, ColumnEditorConfig, GotoItem,
    OverlayAction, OverlayState, PaletteMode, SummaryStatsInfo,
};
use text_vk::ui::theme::UiTheme;
use walkdir::WalkDir;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneLayout {
    Single,
    Cols2,
    Cols3,
    Cols4,
    Rows2,
    Grid2x2,
}

impl PaneLayout {
    pub fn pane_count(&self) -> usize {
        match self {
            PaneLayout::Single => 1,
            PaneLayout::Cols2 | PaneLayout::Rows2 => 2,
            PaneLayout::Cols3 => 3,
            PaneLayout::Cols4 | PaneLayout::Grid2x2 => 4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaneState {
    pub tabs: Vec<u64>,
    pub active_tab: Option<u64>,
}

impl Default for PaneState {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            active_tab: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Files,
    Symbols,
}

#[derive(Debug, Serialize, Deserialize)]
struct SessionSnapshot {
    theme_name: String,
    font_size: f32,
    show_sidebar: bool,
    show_minimap: bool,
    show_whitespace: bool,
    show_eol: bool,
    layout: PaneLayout,
    active_pane: usize,
    workspace_folders: Vec<PathBuf>,
    docs: Vec<SavedDocEntry>,
    panes: Vec<PaneState>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SavedDocEntry {
    id: u64,
    path: Option<PathBuf>,
    title: String,
    unsaved_text: Option<String>,
    selection: SelectionSet,
    scroll_line: f32,
    word_wrap: bool,
    tab_size: usize,
    use_spaces: bool,
    syntax_override: Option<String>,
    tail_mode: bool,
}

pub struct TextVkApp {
    docs: HashMap<u64, Document>,
    next_doc_id: u64,
    untitled_counter: usize,
    panes: Vec<PaneState>,
    active_pane: usize,
    layout: PaneLayout,

    syntax_engine: SyntaxEngine,
    syntax_caches: HashMap<u64, DocumentSyntaxCache>,
    galley_cache: LineGalleyCache,
    interaction: EditorInteractionState,

    theme: UiTheme,
    display: EditorDisplaySettings,
    show_sidebar: bool,
    sidebar_tab: SidebarTab,
    distraction_free: bool,
    workspace_folders: Vec<PathBuf>,
    expanded_dirs: HashSet<PathBuf>,
    workspace_file_index: Vec<PathBuf>,

    find_panel: FindPanelState,
    overlay: OverlayState,
    diff_view: Option<LocalDiffView>,
    macro_recorder: MacroRecorder,
    named_macros: HashMap<String, Vec<MacroAction>>,
    keybindings: KeyBindings,
    recently_closed_paths: Vec<PathBuf>,
    pending_close_confirm: Option<(usize, u64)>,
    pending_close_queue: Vec<(usize, u64)>,
    clipboard_ring: Vec<String>,
    chord_ctrl_k: Option<Instant>,

    status_toast: Option<(String, Instant)>,
    last_disk_poll: Instant,
    last_session_save: Instant,
}

impl TextVkApp {
    pub fn new(cc: &eframe::CreationContext<'_>, cli_args: Vec<PathBuf>) -> Self {
        let mut app = Self {
            docs: HashMap::new(),
            next_doc_id: 1,
            untitled_counter: 1,
            panes: vec![PaneState::default()],
            active_pane: 0,
            layout: PaneLayout::Single,
            syntax_engine: SyntaxEngine::new(),
            syntax_caches: HashMap::new(),
            galley_cache: LineGalleyCache::default(),
            interaction: EditorInteractionState::default(),
            theme: UiTheme::mariana(),
            display: EditorDisplaySettings::default(),
            show_sidebar: true,
            sidebar_tab: SidebarTab::Files,
            distraction_free: false,
            workspace_folders: Vec::new(),
            expanded_dirs: HashSet::new(),
            workspace_file_index: Vec::new(),
            find_panel: FindPanelState::default(),
            overlay: OverlayState {
                macro_repeat_count: 5,
                ..Default::default()
            },
            diff_view: None,
            macro_recorder: MacroRecorder::default(),
            named_macros: HashMap::new(),
            keybindings: KeyBindings::load(),
            recently_closed_paths: Vec::new(),
            pending_close_confirm: None,
            pending_close_queue: Vec::new(),
            clipboard_ring: Vec::new(),
            chord_ctrl_k: None,
            status_toast: None,
            last_disk_poll: Instant::now(),
            last_session_save: Instant::now(),
        };

        app.restore_session();
        app.load_named_macros();

        for arg in cli_args {
            if arg.is_dir() {
                app.add_workspace_folder(arg);
            } else if arg.exists() {
                app.open_file_in_active_pane(&arg, false, None);
            }
        }

        if app.docs.is_empty() {
            app.new_tab();
        }

        app.theme.apply_to_egui(&cc.egui_ctx);
        app.syntax_engine.active_theme_name = app.theme.syntect_theme.to_string();
        app
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
    }

    fn active_doc_id(&self) -> Option<u64> {
        self.panes
            .get(self.active_pane)
            .and_then(|p| p.active_tab)
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_doc_id;
        self.next_doc_id += 1;
        id
    }

    fn new_tab(&mut self) -> u64 {
        let id = self.alloc_id();
        let title = format!("untitled {}", self.untitled_counter);
        self.untitled_counter += 1;
        let doc = Document::new_untitled(id, title);
        self.docs.insert(id, doc);
        self.syntax_caches.insert(id, DocumentSyntaxCache::new(id));
        if let Some(p) = self.panes.get_mut(self.active_pane) {
            p.tabs.push(id);
            p.active_tab = Some(id);
        }
        id
    }

    fn open_file_in_active_pane(&mut self, path: &Path, preview: bool, goto_line: Option<usize>) {
        // Check if already open in active pane or any pane
        let canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if let Some((&existing_id, _)) = self.docs.iter().find(|(_, d)| {
            d.path
                .as_ref()
                .map(|p| p.canonicalize().unwrap_or_else(|_| p.clone()) == canon)
                .unwrap_or(false)
        }) {
            if let Some(d) = self.docs.get_mut(&existing_id) {
                if !preview {
                    d.is_preview = false;
                }
                if let Some(l) = goto_line {
                    d.goto_line_col(l, 1);
                }
            }
            self.focus_doc_id(existing_id);
            return;
        }

        // Replace existing preview tab in active pane if opening another preview
        if preview {
            if let Some(p) = self.panes.get(self.active_pane) {
                if let Some(prev_id) = p.tabs.iter().copied().find(|id| {
                    self.docs
                        .get(id)
                        .map(|d| d.is_preview && !d.is_dirty())
                        .unwrap_or(false)
                }) {
                    self.close_tab_in_pane(self.active_pane, prev_id);
                }
            }
        }

        let id = self.alloc_id();
        match Document::open_from_disk(id, path) {
            Ok(mut doc) => {
                doc.is_preview = preview;
                if let Some(l) = goto_line {
                    doc.goto_line_col(l, 1);
                }
                let is_large = doc.is_large_file;
                self.docs.insert(id, doc);
                self.syntax_caches.insert(id, DocumentSyntaxCache::new(id));
                if let Some(p) = self.panes.get_mut(self.active_pane) {
                    p.tabs.push(id);
                    p.active_tab = Some(id);
                }
                if is_large {
                    self.toast("Opened in Large-File Fast Mode");
                }
            }
            Err(e) => {
                self.toast(e);
            }
        }
    }

    fn focus_doc_id(&mut self, doc_id: u64) {
        for (pi, pane) in self.panes.iter_mut().enumerate() {
            if pane.tabs.contains(&doc_id) {
                self.active_pane = pi;
                pane.active_tab = Some(doc_id);
                return;
            }
        }
        if let Some(p) = self.panes.get_mut(self.active_pane) {
            p.tabs.push(doc_id);
            p.active_tab = Some(doc_id);
        }
    }

    fn request_close_tab(&mut self, pane_idx: usize, doc_id: u64) {
        let pane_refs = self
            .panes
            .iter()
            .filter(|p| p.tabs.contains(&doc_id))
            .count();
        let is_dirty = self.docs.get(&doc_id).map(|d| d.is_dirty()).unwrap_or(false);
        if is_dirty && pane_refs <= 1 {
            if self.pending_close_confirm.is_none() {
                self.pending_close_confirm = Some((pane_idx, doc_id));
            } else if !self.pending_close_queue.contains(&(pane_idx, doc_id)) {
                self.pending_close_queue.push((pane_idx, doc_id));
            }
        } else {
            self.close_tab_in_pane(pane_idx, doc_id);
        }
    }

    fn request_close_others(&mut self, pane_idx: usize, keep_doc_id: u64) {
        let Some(pane) = self.panes.get(pane_idx) else {
            return;
        };
        let others: Vec<u64> = pane
            .tabs
            .iter()
            .copied()
            .filter(|&x| x != keep_doc_id)
            .collect();
        for oid in others {
            self.request_close_tab(pane_idx, oid);
        }
    }

    fn advance_close_queue(&mut self) {
        while self.pending_close_confirm.is_none() && !self.pending_close_queue.is_empty() {
            let (pi, did) = self.pending_close_queue.remove(0);
            self.request_close_tab(pi, did);
        }
    }

    fn close_tab_in_pane(&mut self, pane_idx: usize, doc_id: u64) {
        if let Some(pane) = self.panes.get_mut(pane_idx) {
            if let Some(pos) = pane.tabs.iter().position(|&id| id == doc_id) {
                pane.tabs.remove(pos);
                if pane.active_tab == Some(doc_id) {
                    pane.active_tab = pane
                        .tabs
                        .get(pos)
                        .copied()
                        .or_else(|| pos.checked_sub(1).and_then(|i| pane.tabs.get(i).copied()));
                }
            }
        }
        // Only drop document if no other pane still references (cloned) it
        let still_referenced = self.panes.iter().any(|p| p.tabs.contains(&doc_id));
        if !still_referenced {
            if let Some(removed) = self.docs.remove(&doc_id) {
                if let Some(p) = removed.path {
                    self.recently_closed_paths.push(p);
                    if self.recently_closed_paths.len() > 20 {
                        self.recently_closed_paths.remove(0);
                    }
                }
            }
            self.syntax_caches.remove(&doc_id);
        }
        if self.docs.is_empty() {
            self.new_tab();
        }
    }

    fn save_doc_by_id(&mut self, id: u64, save_as: bool) -> bool {
        let needs_dialog = save_as
            || self
                .docs
                .get(&id)
                .map(|d| d.path.is_none())
                .unwrap_or(false);
        let chosen_path = if needs_dialog {
            rfd::FileDialog::new().save_file()
        } else {
            None
        };
        if needs_dialog && chosen_path.is_none() {
            return false;
        }
        let mut ok = false;
        if let Some(doc) = self.docs.get_mut(&id) {
            let res = doc.save_to_disk(chosen_path.as_deref());
            let title = doc.title.clone();
            match res {
                Ok(()) => {
                    self.toast(format!("Saved {title}"));
                    ok = true;
                }
                Err(e) => self.toast(e),
            }
        }
        if ok {
            self.save_session();
        }
        ok
    }

    fn save_active_doc(&mut self, save_as: bool) {
        if let Some(id) = self.active_doc_id() {
            self.save_doc_by_id(id, save_as);
        }
    }

    fn cycle_tab_in_active_pane(&mut self, delta: isize) {
        let Some(pane) = self.panes.get_mut(self.active_pane) else {
            return;
        };
        if pane.tabs.len() <= 1 {
            return;
        }
        let cur = pane
            .active_tab
            .and_then(|id| pane.tabs.iter().position(|&t| t == id))
            .unwrap_or(0) as isize;
        let n = pane.tabs.len() as isize;
        let next = ((cur + delta) % n + n) % n;
        pane.active_tab = pane.tabs.get(next as usize).copied();
    }

    fn switch_to_tab_index(&mut self, idx_0based: usize) {
        let Some(pane) = self.panes.get_mut(self.active_pane) else {
            return;
        };
        if pane.tabs.is_empty() {
            return;
        }
        let target = if idx_0based == 8 {
            pane.tabs.last().copied()
        } else {
            pane.tabs.get(idx_0based).copied()
        };
        if target.is_some() {
            pane.active_tab = target;
        }
    }

    fn draw_close_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some((pane_idx, doc_id)) = self.pending_close_confirm else {
            return;
        };
        let Some(doc) = self.docs.get(&doc_id) else {
            self.pending_close_confirm = None;
            self.advance_close_queue();
            return;
        };
        let doc_title = doc.title.clone();
        let doc_path = doc
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "Unsaved buffer (no file on disk)".to_string());

        let enter = ctx.input(|i| i.key_pressed(Key::Enter));
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));

        let mut choice: Option<u8> = None; // 1 = Save, 2 = Don't Save, 3 = Cancel
        if esc {
            choice = Some(3);
        } else if enter {
            choice = Some(1);
        }

        let screen = ctx.content_rect();
        egui::Area::new(egui::Id::unique("close_confirm_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    screen,
                    0.0,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 140),
                );
            });

        egui::Window::new("Unsaved Changes")
            .id(egui::Id::unique("close_confirm_dialog"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .collapsible(false)
            .resizable(false)
            .fixed_size(Vec2::new(430.0, 0.0))
            .frame(
                egui::Frame::window(&ctx.global_style())
                    .fill(self.theme.chrome_bg)
                    .stroke(Stroke::new(1.5, self.theme.accent)),
            )
            .show(ctx, |ui| {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("Save changes to \"{doc_title}\" before closing?"))
                        .strong()
                        .size(15.0)
                        .color(self.theme.text_primary),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(doc_path)
                        .small()
                        .color(self.theme.text_muted),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Your changes will be lost if you don't save them.")
                        .small()
                        .color(self.theme.text_muted),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("  Save  ").strong().color(Color32::WHITE),
                            )
                            .fill(self.theme.accent),
                        )
                        .clicked()
                    {
                        choice = Some(1);
                    }
                    if ui.button("  Don't Save  ").clicked() {
                        choice = Some(2);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("  Cancel  ").clicked() {
                            choice = Some(3);
                        }
                    });
                });
            });

        match choice {
            Some(1) => {
                if self.save_doc_by_id(doc_id, false) {
                    self.pending_close_confirm = None;
                    self.close_tab_in_pane(pane_idx, doc_id);
                    self.advance_close_queue();
                }
            }
            Some(2) => {
                self.pending_close_confirm = None;
                self.close_tab_in_pane(pane_idx, doc_id);
                self.advance_close_queue();
            }
            Some(3) => {
                self.pending_close_confirm = None;
                self.pending_close_queue.clear();
            }
            _ => {}
        }
    }

    fn save_all_docs(&mut self) {
        let ids: Vec<u64> = self
            .docs
            .iter()
            .filter(|(_, d)| d.is_dirty() && d.path.is_some())
            .map(|(&id, _)| id)
            .collect();
        let count = ids.len();
        for id in ids {
            if let Some(doc) = self.docs.get_mut(&id) {
                let _ = doc.save_to_disk(None);
            }
        }
        self.toast(format!("Saved {count} file(s)"));
        self.save_session();
    }

    fn set_layout(&mut self, new_layout: PaneLayout) {
        self.layout = new_layout;
        let needed = new_layout.pane_count();
        while self.panes.len() < needed {
            self.panes.push(PaneState::default());
        }
        if self.panes.len() > needed {
            let extra: Vec<PaneState> = self.panes.drain(needed..).collect();
            for ep in extra {
                for tid in ep.tabs {
                    if !self.panes[0].tabs.contains(&tid) {
                        self.panes[0].tabs.push(tid);
                    }
                }
            }
        }
        if self.active_pane >= needed {
            self.active_pane = needed - 1;
        }
    }

    fn clone_active_to_other_pane(&mut self) {
        let Some(doc_id) = self.active_doc_id() else {
            return;
        };
        if self.panes.len() < 2 {
            self.set_layout(PaneLayout::Cols2);
        }
        let target = (self.active_pane + 1) % self.panes.len();
        if !self.panes[target].tabs.contains(&doc_id) {
            self.panes[target].tabs.push(doc_id);
        }
        self.panes[target].active_tab = Some(doc_id);
        self.active_pane = target;
        self.toast("Cloned view to adjacent pane");
    }

    fn add_workspace_folder(&mut self, dir: PathBuf) {
        if !self.workspace_folders.contains(&dir) {
            self.expanded_dirs.insert(dir.clone());
            self.workspace_folders.push(dir);
            self.rebuild_workspace_file_index();
        }
    }

    fn rebuild_workspace_file_index(&mut self) {
        self.workspace_file_index.clear();
        for root in &self.workspace_folders {
            for entry in WalkDir::new(root)
                .max_depth(6)
                .into_iter()
                .filter_entry(|e| {
                    let n = e.file_name().to_string_lossy();
                    !(e.file_type().is_dir()
                        && (n == ".git" || n == "target" || n == "node_modules"))
                })
                .filter_map(|e| e.ok())
            {
                if entry.file_type().is_file() {
                    self.workspace_file_index.push(entry.into_path());
                    if self.workspace_file_index.len() >= 5000 {
                        return;
                    }
                }
            }
        }
    }

    fn execute_command(&mut self, cmd_id: &str, ctx: &egui::Context) {
        match cmd_id {
            "file_new" => {
                self.new_tab();
            }
            "file_open" => {
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    for f in files {
                        self.open_file_in_active_pane(&f, false, None);
                    }
                }
            }
            "file_open_folder" => {
                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                    self.add_workspace_folder(dir);
                    self.show_sidebar = true;
                }
            }
            "file_save" => self.save_active_doc(false),
            "file_save_as" => self.save_active_doc(true),
            "file_save_all" => self.save_all_docs(),
            "file_reload" => {
                if let Some(id) = self.active_doc_id() {
                    if let Some(doc) = self.docs.get_mut(&id) {
                        match doc.reload_from_disk() {
                            Ok(()) => self.toast("Reloaded from disk"),
                            Err(e) => self.toast(e),
                        }
                    }
                }
            }
            "file_close" => {
                if let Some(id) = self.active_doc_id() {
                    self.request_close_tab(self.active_pane, id);
                }
            }
            "file_reopen_closed" => {
                if let Some(p) = self.recently_closed_paths.pop() {
                    if p.exists() {
                        self.open_file_in_active_pane(&p, false, None);
                    }
                } else {
                    self.toast("No recently closed file");
                }
            }
            "tab_next" => self.cycle_tab_in_active_pane(1),
            "tab_prev" => self.cycle_tab_in_active_pane(-1),
            "edit_undo" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.undo();
                }
            }
            "edit_redo" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.redo();
                }
            }
            "edit_soft_undo" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.jump_back();
                }
            }
            "edit_soft_redo" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.jump_forward();
                }
            }
            "edit_duplicate" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.duplicate_line_or_selection();
                    self.macro_recorder.record(MacroAction::DuplicateLine);
                }
            }
            "edit_delete_line" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.delete_lines();
                    self.macro_recorder.record(MacroAction::DeleteLine);
                }
            }
            "edit_delete_to_eol" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    let mut edits = Vec::new();
                    for r in &doc.selection.regions {
                        let line_idx = doc.rope.char_to_line(r.head);
                        let le = doc.rope.line_content_end(line_idx);
                        if r.head < le {
                            edits.push((r.head, le, String::new()));
                        }
                    }
                    if !edits.is_empty() {
                        doc.apply_edits(edits, None, None);
                    }
                }
            }
            "edit_delete_to_bol" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    let mut edits = Vec::new();
                    for r in &doc.selection.regions {
                        let line_idx = doc.rope.char_to_line(r.head);
                        let ls = doc.rope.line_to_char(line_idx);
                        if ls < r.head {
                            edits.push((ls, r.head, String::new()));
                        }
                    }
                    if !edits.is_empty() {
                        doc.apply_edits(edits, None, None);
                    }
                }
            }
            "edit_insert_line_after" => self.run_on_active(|d| d.insert_line_after()),
            "edit_insert_line_before" => self.run_on_active(|d| d.insert_line_before()),
            "edit_move_line_up" => self.run_on_active(|d| d.swap_lines(true)),
            "edit_move_line_down" => self.run_on_active(|d| d.swap_lines(false)),
            "edit_indent" => {
                self.run_on_active(|d| d.indent_lines());
                self.macro_recorder.record(MacroAction::Indent);
            }
            "edit_unindent" => {
                self.run_on_active(|d| d.unindent_lines());
                self.macro_recorder.record(MacroAction::Unindent);
            }
            "edit_fold_toggle" => {
                self.run_on_active(|d| {
                    let (line, _) = d.caret_line_col();
                    d.toggle_fold_at(line);
                });
            }
            "edit_unfold_at" => {
                self.run_on_active(|d| {
                    let (line, _) = d.caret_line_col();
                    d.folded_lines.remove(&line);
                });
            }
            "edit_unfold_all" => self.run_on_active(|d| d.folded_lines.clear()),
            "edit_join_lines" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.join_lines();
                    self.macro_recorder.record(MacroAction::JoinLines);
                }
            }
            "edit_comment" => {
                if let Some(id) = self.active_doc_id() {
                    let prefix = self
                        .docs
                        .get(&id)
                        .map(|d| self.syntax_engine.comment_prefix_for(d))
                        .unwrap_or("//");
                    if let Some(doc) = self.docs.get_mut(&id) {
                        doc.toggle_line_comment(prefix);
                        self.macro_recorder.record(MacroAction::ToggleComment);
                    }
                }
            }
            "edit_block_comment" => {
                if let Some(id) = self.active_doc_id() {
                    let (open, close) = self
                        .docs
                        .get(&id)
                        .map(|d| self.syntax_engine.block_comment_for(d))
                        .unwrap_or(("/*", "*/"));
                    if let Some(doc) = self.docs.get_mut(&id) {
                        doc.toggle_block_comment(open, close);
                    }
                }
            }
            "tool_column_editor" => {
                self.overlay.mode = PaletteMode::ColumnEditor;
            }
            "sel_quick_add" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.selection.quick_add_next(&doc.rope);
                }
            }
            "sel_skip_next" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.selection.skip_and_add_next(&doc.rope);
                }
            }
            "sel_all_occ" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.selection.select_all_occurrences(&doc.rope);
                }
            }
            "sel_split_lines" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.selection.split_into_lines(&doc.rope);
                }
            }
            "sel_expand_line" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.selection.expand_to_line(&doc.rope);
                }
            }
            "sel_expand_brackets" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.selection.expand_to_brackets(&doc.rope);
                }
            }
            "find_open" => self.open_find_panel(FindPanelMode::Find),
            "find_replace" => self.open_find_panel(FindPanelMode::Replace),
            "find_incremental" => self.open_find_panel(FindPanelMode::Incremental),
            "find_in_files" => self.open_find_panel(FindPanelMode::FindInFiles),
            "goto_anything" => {
                self.overlay.mode = PaletteMode::GotoAnything;
                self.overlay.query.clear();
                self.overlay.selected = 0;
                self.overlay.request_focus = true;
            }
            "goto_line" => {
                self.overlay.mode = PaletteMode::GotoLine;
                self.overlay.query.clear();
                self.overlay.request_focus = true;
            }
            "goto_symbol" => {
                self.overlay.mode = PaletteMode::GotoSymbol;
                self.overlay.query.clear();
                self.overlay.selected = 0;
                self.overlay.request_focus = true;
            }
            "goto_bracket" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    let head = doc.selection.primary_region().head;
                    if let Some(mb) = find_matching_bracket(&doc.rope, head) {
                        doc.history.record_selection_jump(&doc.selection);
                        doc.selection = SelectionSet::caret(mb);
                    }
                }
            }
            "goto_back" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.jump_back();
                }
            }
            "goto_forward" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    doc.jump_forward();
                }
            }
            "sort_asc_i" => self.run_on_active(|d| d.sort_lines(SortMode::AscInsensitive)),
            "sort_asc_s" => self.run_on_active(|d| d.sort_lines(SortMode::AscSensitive)),
            "sort_desc_i" => self.run_on_active(|d| d.sort_lines(SortMode::DescInsensitive)),
            "sort_num_asc" => self.run_on_active(|d| d.sort_lines(SortMode::NumericAsc)),
            "sort_reverse" => self.run_on_active(|d| d.sort_lines(SortMode::Reverse)),
            "sort_shuffle" => self.run_on_active(|d| d.sort_lines(SortMode::Shuffle)),
            "line_rem_empty" => self.run_on_active(|d| d.remove_empty_lines(false)),
            "line_rem_blank" => self.run_on_active(|d| d.remove_empty_lines(true)),
            "line_rem_dup" => self.run_on_active(|d| d.remove_duplicate_lines(false)),
            "line_rem_cdup" => self.run_on_active(|d| d.remove_duplicate_lines(true)),
            "blank_trim_trail" => self.run_on_active(|d| d.trim_whitespace(false, true)),
            "blank_trim_lead" => self.run_on_active(|d| d.trim_whitespace(true, false)),
            "blank_trim_both" => self.run_on_active(|d| d.trim_whitespace(true, true)),
            "blank_tabs_to_spaces" => self.run_on_active(|d| d.tabs_to_spaces()),
            "blank_spaces_to_tabs" => self.run_on_active(|d| d.spaces_to_tabs(true)),
            "blank_eol_to_space" => self.run_on_active(|d| d.eol_to_space()),
            "eol_lf" => self.run_on_active(|d| d.convert_eol(EolKind::Lf)),
            "eol_crlf" => self.run_on_active(|d| d.convert_eol(EolKind::Crlf)),
            "eol_cr" => self.run_on_active(|d| d.convert_eol(EolKind::Cr)),
            "case_upper" => self.run_on_active(|d| d.transform_case(CaseMode::Upper)),
            "case_lower" => self.run_on_active(|d| d.transform_case(CaseMode::Lower)),
            "case_title" => self.run_on_active(|d| d.transform_case(CaseMode::ProperTitle)),
            "case_sentence" => self.run_on_active(|d| d.transform_case(CaseMode::Sentence)),
            "case_invert" => self.run_on_active(|d| d.transform_case(CaseMode::Invert)),
            "case_random" => self.run_on_active(|d| d.transform_case(CaseMode::Random)),
            "view_sidebar" => self.show_sidebar = !self.show_sidebar,
            "view_minimap" => self.display.show_minimap = !self.display.show_minimap,
            "view_word_wrap" => self.run_on_active(|d| d.word_wrap = !d.word_wrap),
            "view_whitespace" => self.display.show_whitespace = !self.display.show_whitespace,
            "view_eol" => self.display.show_eol = !self.display.show_eol,
            "view_hex" => self.run_on_active(|d| d.hex_mode = !d.hex_mode),
            "view_tail" => {
                self.run_on_active(|d| d.tail_mode = !d.tail_mode);
                self.toast("Toggled Tail / Monitoring mode");
            }
            "view_distraction_free" => {
                self.distraction_free = !self.distraction_free;
                if self.distraction_free {
                    self.show_sidebar = false;
                }
            }
            "layout_1" => self.set_layout(PaneLayout::Single),
            "layout_2col" => self.set_layout(PaneLayout::Cols2),
            "layout_3col" => self.set_layout(PaneLayout::Cols3),
            "layout_4col" => self.set_layout(PaneLayout::Cols4),
            "layout_2row" => self.set_layout(PaneLayout::Rows2),
            "layout_grid" => self.set_layout(PaneLayout::Grid2x2),
            "view_fullscreen" => {
                let is_fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!is_fs));
            }
            "view_zoom_in" => {
                self.display.font_size = (self.display.font_size + 1.0).min(36.0);
            }
            "view_zoom_out" => {
                self.display.font_size = (self.display.font_size - 1.0).max(8.0);
            }
            "view_zoom_reset" => {
                self.display.font_size = 14.0;
            }
            "pref_syntax" => {
                self.overlay.mode = PaletteMode::SyntaxPicker;
                self.overlay.query.clear();
                self.overlay.selected = 0;
                self.overlay.request_focus = true;
            }
            "pref_theme" => {
                self.overlay.mode = PaletteMode::ThemePicker;
                self.overlay.query.clear();
                self.overlay.selected = 0;
                self.overlay.request_focus = true;
            }
            "pane_next" => {
                if !self.panes.is_empty() {
                    self.active_pane = (self.active_pane + 1) % self.panes.len();
                }
            }
            "bookmark_clear" => self.run_on_active(|d| d.bookmarks.clear()),
            "cmd_palette" => {
                self.overlay.mode = PaletteMode::CommandPalette;
                self.overlay.query.clear();
                self.overlay.selected = 0;
                self.overlay.request_focus = true;
            }
            "pref_keybindings" => {
                self.overlay.mode = PaletteMode::KeyBindings;
                self.overlay.query.clear();
                self.overlay.capturing_binding_id = None;
                self.overlay.request_focus = true;
            }
            "pane_clone" => self.clone_active_to_other_pane(),
            "bookmark_toggle" => {
                self.run_on_active(|d| {
                    let (line, _) = d.caret_line_col();
                    d.toggle_bookmark(line);
                });
            }
            "bookmark_next" => {
                self.run_on_active(|d| {
                    let (line, _) = d.caret_line_col();
                    if let Some(next) = d.next_bookmark(line) {
                        d.goto_line_col(next + 1, 1);
                    }
                });
            }
            "bookmark_prev" => {
                self.run_on_active(|d| {
                    let (line, _) = d.caret_line_col();
                    if let Some(prev) = d.prev_bookmark(line) {
                        d.goto_line_col(prev + 1, 1);
                    }
                });
            }
            "macro_record" => {
                let rec = self.macro_recorder.toggle();
                self.toast(if rec {
                    "Macro recording started..."
                } else {
                    "Macro recording stopped"
                });
            }
            "macro_play" => self.replay_macro(1),
            "macro_run_n" => {
                self.overlay.mode = PaletteMode::MacroRunN;
            }
            "macro_save_named" => {
                if self.macro_recorder.actions.is_empty() {
                    self.toast("Record a macro first before saving");
                } else {
                    self.overlay.macro_name_input.clear();
                    self.overlay.mode = PaletteMode::SaveNamedMacro;
                }
            }
            "tool_summary" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get(&id)) {
                    let (bytes, chars, lines, words) = doc.summary_stats();
                    self.overlay.summary_info = Some(SummaryStatsInfo {
                        title: doc.title.clone(),
                        backend: if doc.rope.is_mmap() {
                            "Memory-Mapped Piece Table (Mmap)".into()
                        } else {
                            "Rope (In-Memory)".into()
                        },
                        bytes,
                        chars,
                        lines,
                        words,
                        encoding: doc.encoding.label().into(),
                        eol: doc.eol.label().into(),
                    });
                    self.overlay.mode = PaletteMode::SummaryStats;
                }
            }
            "tool_json_pretty" => self.transform_sel_or_doc(|s| json_pretty(s)),
            "tool_json_minify" => self.transform_sel_or_doc(|s| json_minify(s)),
            "tool_b64_enc" => self.transform_sel_or_doc(|s| Ok(base64_encode(s))),
            "tool_b64_dec" => self.transform_sel_or_doc(|s| base64_decode(s)),
            "tool_url_enc" => self.transform_sel_or_doc(|s| Ok(url_encode(s))),
            "tool_url_dec" => self.transform_sel_or_doc(|s| url_decode(s)),
            "tool_hashes" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get(&id)) {
                    let sel = doc.selected_text();
                    let data = if sel.is_empty() {
                        if doc.rope.is_mmap() && doc.rope.len_bytes() > 128 * 1024 * 1024 {
                            self.toast("Select a region to hash inside >128 MB mapped file");
                            return;
                        }
                        doc.rope.to_string_lossy()
                    } else {
                        sel
                    };
                    self.overlay.hash_result = Some(compute_hashes(data.as_bytes()));
                    self.overlay.mode = PaletteMode::HashInspector;
                }
            }
            "tool_ascii" => {
                self.overlay.mode = PaletteMode::AsciiPanel;
            }
            "tool_clipboard" => {
                self.overlay.mode = PaletteMode::ClipboardRing;
            }
            "diff_disk" => {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get(&id)) {
                    if doc.rope.is_mmap() && doc.rope.len_bytes() > 64 * 1024 * 1024 {
                        self.toast("Side-by-side full diff is disabled for >64 MB mapped files");
                    } else if let Some(ref p) = doc.path {
                        match fs::read_to_string(p) {
                            Ok(disk_txt) => {
                                let buf_txt = doc.rope.to_string_lossy();
                                self.diff_view = Some(LocalDiffView::compute(
                                    format!("{} (Disk)", doc.title),
                                    &disk_txt,
                                    format!("{} (Buffer)", doc.title),
                                    &buf_txt,
                                ));
                            }
                            Err(e) => self.toast(format!("Diff read failed: {e}")),
                        }
                    } else {
                        self.toast("Save file first to diff against disk");
                    }
                }
            }
            "diff_tabs" => {
                if let Some(pane) = self.panes.get(self.active_pane) {
                    if pane.tabs.len() >= 2 {
                        let a_id = pane.active_tab.unwrap_or(pane.tabs[0]);
                        let a_idx = pane.tabs.iter().position(|&x| x == a_id).unwrap_or(0);
                        let b_id = pane.tabs[(a_idx + 1) % pane.tabs.len()];
                        if let (Some(da), Some(db)) = (self.docs.get(&a_id), self.docs.get(&b_id)) {
                            self.diff_view = Some(LocalDiffView::compute(
                                da.title.clone(),
                                &da.rope.to_string_lossy(),
                                db.title.clone(),
                                &db.rope.to_string_lossy(),
                            ));
                        }
                    } else {
                        self.toast("Open at least 2 tabs to compare");
                    }
                }
            }
            "diff_pick_files" => {
                if let Some(f1) = rfd::FileDialog::new().set_title("Select Left File").pick_file() {
                    if let Some(f2) = rfd::FileDialog::new().set_title("Select Right File").pick_file() {
                        match (fs::read_to_string(&f1), fs::read_to_string(&f2)) {
                            (Ok(t1), Ok(t2)) => {
                                let n1 = f1.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                                let n2 = f2.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                                self.diff_view = Some(LocalDiffView::compute(n1, &t1, n2, &t2));
                            }
                            _ => self.toast("Could not read both files as UTF-8 for diff"),
                        }
                    }
                }
            }
            "style_1" => self.mark_style_token(0),
            "style_2" => self.mark_style_token(1),
            "style_3" => self.mark_style_token(2),
            "style_4" => self.mark_style_token(3),
            "style_5" => self.mark_style_token(4),
            "style_clear" => self.run_on_active(|d| d.clear_style_tokens()),
            _ => {
                let _ = ctx;
            }
        }
    }

    fn run_on_active<F: FnOnce(&mut Document)>(&mut self, f: F) {
        if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
            f(doc);
        }
    }

    fn mark_style_token(&mut self, style_idx: usize) {
        if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
            let mut term = doc.selected_text();
            if term.is_empty() {
                if let Some((ws, we)) = word_range_at(&doc.rope, doc.selection.primary_region().head) {
                    term = doc.rope.slice_string(ws, we);
                }
            }
            if !term.is_empty() {
                doc.add_style_token(term, style_idx, false);
            }
        }
    }

    fn transform_sel_or_doc<F: FnMut(&str) -> Result<String, String>>(&mut self, mut f: F) {
        let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) else {
            return;
        };
        let has_selection = doc.selection.regions.iter().any(|r| !r.is_empty());
        if !has_selection {
            if doc.rope.is_mmap() && doc.rope.len_bytes() > 128 * 1024 * 1024 {
                self.toast("Select text to transform inside >128 MB mapped file");
                return;
            }
            let len = doc.rope.len_chars();
            let input = doc.rope.to_string_lossy();
            match f(&input) {
                Ok(out) => doc.apply_edits(vec![(0, len, out)], None, None),
                Err(err) => self.toast(err),
            }
            return;
        }

        let mut edits = Vec::new();
        for r in &doc.selection.regions {
            if r.is_empty() {
                continue;
            }
            let input = doc.rope.slice_string(r.start(), r.end());
            match f(&input) {
                Ok(out) => edits.push((r.start(), r.end(), out)),
                Err(err) => {
                    self.toast(err);
                    return;
                }
            }
        }
        doc.apply_edits(edits, None, None);
    }

    fn open_find_panel(&mut self, mode: FindPanelMode) {
        if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get(&id)) {
            let sel = doc.selected_text();
            if !sel.is_empty() && !sel.contains('\n') {
                self.find_panel.opts.query = sel;
            }
            if self.find_panel.folder_input.is_empty() {
                if let Some(first_dir) = self.workspace_folders.first() {
                    self.find_panel.folder_input = first_dir.display().to_string();
                } else if let Some(ref p) = doc.path {
                    if let Some(parent) = p.parent() {
                        self.find_panel.folder_input = parent.display().to_string();
                    }
                }
            }
        }
        self.find_panel.mode = mode;
        self.find_panel.request_focus = true;
    }

    fn replay_macro(&mut self, times: usize) {
        if self.macro_recorder.actions.is_empty() {
            self.toast("No macro recorded");
            return;
        }
        let actions = self.macro_recorder.actions.clone();
        let Some(id) = self.active_doc_id() else {
            return;
        };
        let comment_prefix = self
            .docs
            .get(&id)
            .map(|d| self.syntax_engine.comment_prefix_for(d))
            .unwrap_or("//");
        if let Some(doc) = self.docs.get_mut(&id) {
            for _ in 0..times {
                apply_macro_once(doc, &actions, comment_prefix);
            }
        }
    }

    fn replay_macro_until_eof(&mut self) {
        if self.macro_recorder.actions.is_empty() {
            return;
        }
        let actions = self.macro_recorder.actions.clone();
        let Some(id) = self.active_doc_id() else {
            return;
        };
        let comment_prefix = self
            .docs
            .get(&id)
            .map(|d| self.syntax_engine.comment_prefix_for(d))
            .unwrap_or("//");
        if let Some(doc) = self.docs.get_mut(&id) {
            let mut safety = 0usize;
            while doc.selection.primary_region().head < doc.rope.len_chars() && safety < 5000 {
                let prev_pos = doc.selection.primary_region().head;
                let prev_len = doc.rope.len_chars();
                apply_macro_once(doc, &actions, comment_prefix);
                if doc.selection.primary_region().head == prev_pos && doc.rope.len_chars() == prev_len {
                    break;
                }
                safety += 1;
            }
        }
    }

    fn handle_global_shortcuts(&mut self, ctx: &egui::Context) {
        if self.overlay.capturing_binding_id.is_some() || self.pending_close_confirm.is_some() {
            return;
        }

        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            if let egui::Event::Copy | egui::Event::Cut = ev {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get(&id)) {
                    let s = doc.selected_text();
                    if !s.is_empty() && self.clipboard_ring.last() != Some(&s) {
                        self.clipboard_ring.push(s);
                        if self.clipboard_ring.len() > 30 {
                            self.clipboard_ring.remove(0);
                        }
                    }
                }
            }
        }

        // Ctrl+K chord timeout (1.5s)
        if let Some(t) = self.chord_ctrl_k {
            if t.elapsed() > Duration::from_millis(1500) {
                self.chord_ctrl_k = None;
            }
        }

        let any_widget_focused = ctx.memory(|m| m.focused().is_some());
        let editor_focused = !any_widget_focused && self.overlay.mode == PaletteMode::Closed;

        let input_keys: Vec<(Key, egui::Modifiers)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some((*key, *modifiers)),
                    _ => None,
                })
                .collect()
        });

        for (key, mods) in input_keys {
            // Handle second half of Ctrl+K chord
            if self.chord_ctrl_k.is_some() {
                self.chord_ctrl_k = None;
                if mods.ctrl && !mods.alt {
                    match key {
                        Key::B => {
                            self.execute_command("view_sidebar", ctx);
                            return;
                        }
                        Key::D => {
                            self.execute_command("sel_skip_next", ctx);
                            return;
                        }
                        Key::U => {
                            self.execute_command("case_upper", ctx);
                            return;
                        }
                        Key::L => {
                            self.execute_command("case_lower", ctx);
                            return;
                        }
                        Key::P => {
                            self.execute_command("case_title", ctx);
                            return;
                        }
                        Key::I => {
                            self.execute_command("case_invert", ctx);
                            return;
                        }
                        Key::S => {
                            self.execute_command("pref_keybindings", ctx);
                            return;
                        }
                        Key::T => {
                            self.execute_command("pref_theme", ctx);
                            return;
                        }
                        Key::M => {
                            self.execute_command("view_minimap", ctx);
                            return;
                        }
                        Key::W => {
                            self.execute_command("view_whitespace", ctx);
                            return;
                        }
                        Key::E => {
                            self.execute_command("view_eol", ctx);
                            return;
                        }
                        Key::Num0 => {
                            self.execute_command("edit_unfold_all", ctx);
                            return;
                        }
                        Key::K => {
                            self.execute_command("edit_delete_to_eol", ctx);
                            return;
                        }
                        Key::Backspace => {
                            self.execute_command("edit_delete_to_bol", ctx);
                            return;
                        }
                        _ => {}
                    }
                } else if key == Key::Backspace && !mods.alt {
                    self.execute_command("edit_delete_to_bol", ctx);
                    return;
                }
            }

            // Tab switching via Ctrl+Tab / Ctrl+Shift+Tab and Ctrl+F4 close
            if mods.ctrl && !mods.alt && key == Key::Tab {
                self.cycle_tab_in_active_pane(if mods.shift { -1 } else { 1 });
                return;
            }
            if mods.ctrl && !mods.alt && !mods.shift && key == Key::F4 {
                self.execute_command("file_close", ctx);
                return;
            }

            // Let Find panel keep local Alt shortcuts (Regex/Case/WholeWord/Selection/FindAll) when focused
            if self.find_panel.mode != FindPanelMode::Closed
                && any_widget_focused
                && mods.alt
                && !mods.ctrl
                && matches!(key, Key::R | Key::C | Key::W | Key::L | Key::S | Key::Enter)
            {
                continue;
            }

            // User-customizable KeyBindings table
            if let Some(cmd_id) = self.keybindings.find_match(key, mods, editor_focused) {
                self.execute_command(cmd_id, ctx);
                continue;
            }

            // Start Ctrl+K chord if unassigned directly
            if mods.ctrl && !mods.alt && !mods.shift && key == Key::K {
                self.chord_ctrl_k = Some(Instant::now());
                continue;
            }

            // Secondary Redo alias (Ctrl+Shift+Z)
            if mods.ctrl && mods.shift && !mods.alt && key == Key::Z && editor_focused {
                self.execute_command("edit_redo", ctx);
                continue;
            }

            // F3 / Shift+F3 Find Next / Previous (Alt+F3 handled above via KeyBindings)
            if key == Key::F3 && !mods.ctrl && !mods.alt {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                    let _ = find_next_in_doc(doc, &self.find_panel.opts, !mods.shift);
                }
                continue;
            }

            // Ctrl+1..9 tab switching
            if mods.ctrl && !mods.alt && !mods.shift {
                let tab_idx = match key {
                    Key::Num1 => Some(0),
                    Key::Num2 => Some(1),
                    Key::Num3 => Some(2),
                    Key::Num4 => Some(3),
                    Key::Num5 => Some(4),
                    Key::Num6 => Some(5),
                    Key::Num7 => Some(6),
                    Key::Num8 => Some(7),
                    Key::Num9 => Some(8),
                    _ => None,
                };
                if let Some(idx) = tab_idx {
                    self.switch_to_tab_index(idx);
                    continue;
                }
            }

            // Ctrl+Space local autocomplete
            if mods.ctrl && !mods.alt && !mods.shift && key == Key::Space && editor_focused {
                if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get(&id)) {
                    let head = doc.selection.primary_region().head;
                    let prefix: String = word_range_at(&doc.rope, head)
                        .map(|(ws, _)| doc.rope.slice_string(ws, head))
                        .unwrap_or_default();
                    let items = collect_buffer_completions(doc, &prefix);
                    if !items.is_empty() {
                        self.interaction.autocomplete_items = items;
                        self.interaction.autocomplete_selected = 0;
                        self.interaction.autocomplete_open = true;
                    }
                }
            }
        }
    }

    fn poll_disk_and_tail(&mut self) {
        if self.last_disk_poll.elapsed() < Duration::from_millis(600) {
            return;
        }
        self.last_disk_poll = Instant::now();
        let ids: Vec<u64> = self.docs.keys().copied().collect();
        for id in ids {
            let Some(doc) = self.docs.get_mut(&id) else {
                continue;
            };
            let Some(ref path) = doc.path.clone() else {
                continue;
            };
            let Ok(meta) = fs::metadata(path) else {
                continue;
            };
            let mod_time = meta.modified().ok();
            let size = meta.len();
            if mod_time != doc.last_modified || size != doc.last_file_size {
                if doc.tail_mode || !doc.is_dirty() {
                    let was_tail = doc.tail_mode;
                    if doc.reload_from_disk().is_ok() && was_tail {
                        let total = doc.rope.len_lines();
                        doc.scroll_line = total.saturating_sub(15) as f32;
                        let end = doc.rope.len_chars();
                        doc.selection = SelectionSet::caret(end);
                    }
                }
            }
        }
    }

    fn macros_file_path() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("TextVK").join("macros.json"))
    }

    fn load_named_macros(&mut self) {
        let Some(p) = Self::macros_file_path() else {
            return;
        };
        if let Ok(raw) = fs::read_to_string(p) {
            if let Ok(map) = serde_json::from_str::<HashMap<String, Vec<MacroAction>>>(&raw) {
                self.named_macros = map;
            }
        }
    }

    fn save_named_macros(&self) {
        let Some(p) = Self::macros_file_path() else {
            return;
        };
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.named_macros) {
            let _ = fs::write(p, json);
        }
    }

    fn apply_column_editor(&mut self, cfg: &ColumnEditorConfig) {
        let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) else {
            return;
        };
        if doc.read_only || doc.hex_mode {
            return;
        }
        let regions: Vec<Region> = if doc.selection.len() > 1 {
            doc.selection.regions.clone()
        } else {
            // Single caret: extend column positions downward for `lines_if_single_caret`
            let p = doc.selection.primary_region();
            let start_line = doc.rope.char_to_line(p.head);
            let col = p.head - doc.rope.line_to_char(start_line);
            let end_line = (start_line + cfg.lines_if_single_caret.saturating_sub(1))
                .min(doc.rope.len_lines().saturating_sub(1));
            (start_line..=end_line)
                .map(|li| {
                    let ls = doc.rope.line_to_char(li);
                    let le = doc.rope.line_content_end(li);
                    let pos = (ls + col).min(le);
                    Region::caret(pos)
                })
                .collect()
        };

        let mut edits = Vec::with_capacity(regions.len());
        let repeat = cfg.repeat.max(1);
        for (idx, r) in regions.iter().enumerate() {
            let val = if cfg.is_number_mode {
                let step_idx = (idx / repeat) as i64;
                format_column_number(cfg.initial + step_idx * cfg.increase_by, cfg)
            } else {
                cfg.text.clone()
            };
            edits.push((r.start(), r.end(), val));
        }
        doc.apply_edits(edits, None, None);
    }

    fn session_file_path() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("TextVK").join("session.json"))
    }

    fn save_session(&self) {
        let Some(path) = Self::session_file_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let docs: Vec<SavedDocEntry> = self
            .docs
            .values()
            .filter(|d| !d.is_large_file && !d.rope.is_mmap())
            .map(|d| SavedDocEntry {
                id: d.id,
                path: d.path.clone(),
                title: d.title.clone(),
                unsaved_text: if d.path.is_none() || d.is_dirty() {
                    Some(d.rope.to_string_lossy())
                } else {
                    None
                },
                selection: d.selection.clone(),
                scroll_line: d.scroll_line,
                word_wrap: d.word_wrap,
                tab_size: d.tab_size,
                use_spaces: d.use_spaces,
                syntax_override: d.syntax_override.clone(),
                tail_mode: d.tail_mode,
            })
            .collect();
        let snap = SessionSnapshot {
            theme_name: self.theme.name.to_string(),
            font_size: self.display.font_size,
            show_sidebar: self.show_sidebar,
            show_minimap: self.display.show_minimap,
            show_whitespace: self.display.show_whitespace,
            show_eol: self.display.show_eol,
            layout: self.layout,
            active_pane: self.active_pane,
            workspace_folders: self.workspace_folders.clone(),
            docs,
            panes: self.panes.clone(),
        };
        if let Ok(json) = serde_json::to_string_pretty(&snap) {
            let _ = fs::write(path, json);
        }
    }

    fn restore_session(&mut self) {
        let Some(path) = Self::session_file_path() else {
            return;
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return;
        };
        let Ok(snap) = serde_json::from_str::<SessionSnapshot>(&raw) else {
            return;
        };
        self.theme = UiTheme::by_name(&snap.theme_name);
        self.display.font_size = snap.font_size.clamp(8.0, 32.0);
        self.show_sidebar = snap.show_sidebar;
        self.display.show_minimap = snap.show_minimap;
        self.display.show_whitespace = snap.show_whitespace;
        self.display.show_eol = snap.show_eol;
        self.layout = snap.layout;
        self.active_pane = snap.active_pane;
        for dir in snap.workspace_folders {
            if dir.is_dir() {
                self.expanded_dirs.insert(dir.clone());
                self.workspace_folders.push(dir);
            }
        }
        self.rebuild_workspace_file_index();

        let mut max_id = 0u64;
        for sd in snap.docs {
            max_id = max_id.max(sd.id);
            let mut doc = if let Some(ref text) = sd.unsaved_text {
                let mut d = Document::from_text(sd.id, sd.title, text);
                d.path = sd.path;
                d
            } else if let Some(ref p) = sd.path {
                match Document::open_from_disk(sd.id, p) {
                    Ok(d) => d,
                    Err(_) => continue,
                }
            } else {
                Document::new_untitled(sd.id, sd.title)
            };
            doc.selection = sd.selection;
            doc.selection.clamp(doc.rope.len_chars());
            doc.scroll_line = sd.scroll_line;
            doc.word_wrap = sd.word_wrap;
            doc.tab_size = sd.tab_size;
            doc.use_spaces = sd.use_spaces;
            doc.syntax_override = sd.syntax_override;
            doc.tail_mode = sd.tail_mode;
            self.docs.insert(sd.id, doc);
            self.syntax_caches.insert(sd.id, DocumentSyntaxCache::new(sd.id));
        }
        self.next_doc_id = max_id + 1;
        if !snap.panes.is_empty() {
            self.panes = snap
                .panes
                .into_iter()
                .map(|mut p| {
                    p.tabs.retain(|id| self.docs.contains_key(id));
                    p.active_tab = p.active_tab.filter(|id| self.docs.contains_key(id)).or_else(|| p.tabs.first().copied());
                    p
                })
                .collect();
        }
        if self.active_pane >= self.panes.len() {
            self.active_pane = 0;
        }
    }

    fn draw_menu_bar(&mut self, ui: &mut egui::Ui) {
        if self.distraction_free {
            return;
        }
        let ctx_owned = ui.ctx().clone();
        let ctx = &ctx_owned;
        egui::Panel::top("menu_bar")
            .exact_size(26.0)
            .frame(egui::Frame::new().fill(self.theme.chrome_bg).inner_margin(egui::Margin::symmetric(8, 2)))
            .show(ui, |ui| {
                egui::MenuBar::new().ui(ui, |ui| {
                    ui.label(RichText::new("TEXT VK").strong().color(self.theme.accent));
                    ui.separator();

                    ui.menu_button("File", |ui| {
                        if kb_menu_btn(ui, &self.keybindings, "file_new", "New File") { self.execute_command("file_new", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "file_open", "Open File...") { self.execute_command("file_open", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "file_open_folder", "Open Folder...") { self.execute_command("file_open_folder", ctx); ui.close(); }
                        ui.separator();
                        if kb_menu_btn(ui, &self.keybindings, "file_save", "Save") { self.execute_command("file_save", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "file_save_as", "Save As...") { self.execute_command("file_save_as", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "file_save_all", "Save All") { self.execute_command("file_save_all", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "file_reload", "Reload from Disk") { self.execute_command("file_reload", ctx); ui.close(); }
                        ui.separator();
                        if kb_menu_btn(ui, &self.keybindings, "file_reopen_closed", "Reopen Closed Tab") { self.execute_command("file_reopen_closed", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "file_close", "Close Tab") { self.execute_command("file_close", ctx); ui.close(); }
                    });

                    ui.menu_button("Edit", |ui| {
                        if kb_menu_btn(ui, &self.keybindings, "edit_undo", "Undo") { self.execute_command("edit_undo", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_redo", "Redo") { self.execute_command("edit_redo", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_soft_undo", "Soft Undo") { self.execute_command("edit_soft_undo", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_soft_redo", "Soft Redo") { self.execute_command("edit_soft_redo", ctx); ui.close(); }
                        ui.separator();
                        if kb_menu_btn(ui, &self.keybindings, "edit_duplicate", "Duplicate Line / Sel") { self.execute_command("edit_duplicate", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_delete_line", "Delete Line") { self.execute_command("edit_delete_line", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_delete_to_eol", "Delete to Line End") { self.execute_command("edit_delete_to_eol", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_delete_to_bol", "Delete to Line Start") { self.execute_command("edit_delete_to_bol", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_insert_line_after", "Insert Line After") { self.execute_command("edit_insert_line_after", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_insert_line_before", "Insert Line Before") { self.execute_command("edit_insert_line_before", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_move_line_up", "Move Line Up") { self.execute_command("edit_move_line_up", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_move_line_down", "Move Line Down") { self.execute_command("edit_move_line_down", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_indent", "Indent") { self.execute_command("edit_indent", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_unindent", "Unindent") { self.execute_command("edit_unindent", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_fold_toggle", "Toggle Fold") { self.execute_command("edit_fold_toggle", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_unfold_all", "Unfold All") { self.execute_command("edit_unfold_all", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_join_lines", "Join Lines") { self.execute_command("edit_join_lines", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_comment", "Toggle Line Comment") { self.execute_command("edit_comment", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "edit_block_comment", "Toggle Block Comment") { self.execute_command("edit_block_comment", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "tool_column_editor", "Column Editor...") { self.execute_command("tool_column_editor", ctx); ui.close(); }
                        ui.separator();
                        ui.menu_button("Line Operations", |ui| {
                            if kb_menu_btn(ui, &self.keybindings, "sort_asc_i", "Sort Ascending") { self.execute_command("sort_asc_i", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "sort_asc_s", "Sort Ascending Case-Sensitive") { self.execute_command("sort_asc_s", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "sort_desc_i", "Sort Descending") { self.execute_command("sort_desc_i", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "sort_num_asc", "Sort Numeric") { self.execute_command("sort_num_asc", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "sort_reverse", "Reverse Lines") { self.execute_command("sort_reverse", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "sort_shuffle", "Shuffle Lines") { self.execute_command("sort_shuffle", ctx); ui.close(); }
                            ui.separator();
                            if kb_menu_btn(ui, &self.keybindings, "line_rem_empty", "Remove Empty Lines") { self.execute_command("line_rem_empty", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "line_rem_blank", "Remove Blank-Only Lines") { self.execute_command("line_rem_blank", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "line_rem_dup", "Remove Duplicate Lines") { self.execute_command("line_rem_dup", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "line_rem_cdup", "Remove Consecutive Duplicates") { self.execute_command("line_rem_cdup", ctx); ui.close(); }
                        });
                        ui.menu_button("Blank Operations", |ui| {
                            if kb_menu_btn(ui, &self.keybindings, "blank_trim_trail", "Trim Trailing Space") { self.execute_command("blank_trim_trail", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "blank_trim_lead", "Trim Leading Space") { self.execute_command("blank_trim_lead", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "blank_trim_both", "Trim Leading & Trailing") { self.execute_command("blank_trim_both", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "blank_tabs_to_spaces", "TAB to Space") { self.execute_command("blank_tabs_to_spaces", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "blank_spaces_to_tabs", "Space to TAB (Leading)") { self.execute_command("blank_spaces_to_tabs", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "blank_eol_to_space", "EOL to Space") { self.execute_command("blank_eol_to_space", ctx); ui.close(); }
                        });
                        ui.menu_button("Convert Case", |ui| {
                            if kb_menu_btn(ui, &self.keybindings, "case_upper", "UPPERCASE") { self.execute_command("case_upper", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "case_lower", "lowercase") { self.execute_command("case_lower", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "case_title", "Proper / Title Case") { self.execute_command("case_title", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "case_sentence", "Sentence case") { self.execute_command("case_sentence", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "case_invert", "iNVERT cASE") { self.execute_command("case_invert", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "case_random", "rAnDoM cAsE") { self.execute_command("case_random", ctx); ui.close(); }
                        });
                    });

                    ui.menu_button("Selection", |ui| {
                        if kb_menu_btn(ui, &self.keybindings, "sel_quick_add", "Quick Add Next") { self.execute_command("sel_quick_add", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "sel_skip_next", "Skip & Add Next") { self.execute_command("sel_skip_next", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "sel_all_occ", "Select All Occurrences") { self.execute_command("sel_all_occ", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "sel_split_lines", "Split into Lines") { self.execute_command("sel_split_lines", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "sel_expand_line", "Expand to Line") { self.execute_command("sel_expand_line", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "sel_expand_brackets", "Expand to Brackets") { self.execute_command("sel_expand_brackets", ctx); ui.close(); }
                    });

                    ui.menu_button("Find", |ui| {
                        if kb_menu_btn(ui, &self.keybindings, "find_open", "Find...") { self.execute_command("find_open", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "find_replace", "Replace...") { self.execute_command("find_replace", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "find_incremental", "Incremental Find") { self.execute_command("find_incremental", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "find_in_files", "Find in Files...") { self.execute_command("find_in_files", ctx); ui.close(); }
                        ui.separator();
                        ui.menu_button("Style Tokens (Mark)", |ui| {
                            if kb_menu_btn(ui, &self.keybindings, "style_1", "Style 1 (Blue)") { self.execute_command("style_1", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "style_2", "Style 2 (Amber)") { self.execute_command("style_2", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "style_3", "Style 3 (Green)") { self.execute_command("style_3", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "style_4", "Style 4 (Magenta)") { self.execute_command("style_4", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "style_5", "Style 5 (Red)") { self.execute_command("style_5", ctx); ui.close(); }
                            ui.separator();
                            if kb_menu_btn(ui, &self.keybindings, "style_clear", "Clear All Styles") { self.execute_command("style_clear", ctx); ui.close(); }
                        });
                    });

                    ui.menu_button("View", |ui| {
                        if kb_menu_btn(ui, &self.keybindings, "view_sidebar", "Toggle Sidebar") { self.execute_command("view_sidebar", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "view_minimap", "Toggle Minimap") { self.execute_command("view_minimap", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "view_word_wrap", "Word Wrap") { self.execute_command("view_word_wrap", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "view_whitespace", "Show White Space & TAB") { self.execute_command("view_whitespace", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "view_eol", "Show End of Line") { self.execute_command("view_eol", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "view_hex", "Hex View Toggle") { self.execute_command("view_hex", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "view_tail", "Tail / Monitor Mode") { self.execute_command("view_tail", ctx); ui.close(); }
                        ui.separator();
                        if kb_menu_btn(ui, &self.keybindings, "view_zoom_in", "Zoom In") { self.execute_command("view_zoom_in", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "view_zoom_out", "Zoom Out") { self.execute_command("view_zoom_out", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "view_zoom_reset", "Reset Zoom") { self.execute_command("view_zoom_reset", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "pref_syntax", "Set Syntax / Language...") { self.execute_command("pref_syntax", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "pref_theme", "Select Color Scheme...") { self.execute_command("pref_theme", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "view_fullscreen", "Toggle Fullscreen") { self.execute_command("view_fullscreen", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "view_distraction_free", "Distraction Free") { self.execute_command("view_distraction_free", ctx); ui.close(); }
                        ui.separator();
                        ui.menu_button("Layout (Panes)", |ui| {
                            if kb_menu_btn(ui, &self.keybindings, "layout_1", "Single") { self.execute_command("layout_1", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "layout_2col", "2 Columns") { self.execute_command("layout_2col", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "layout_3col", "3 Columns") { self.execute_command("layout_3col", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "layout_4col", "4 Columns") { self.execute_command("layout_4col", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "layout_2row", "2 Rows") { self.execute_command("layout_2row", ctx); ui.close(); }
                            if kb_menu_btn(ui, &self.keybindings, "layout_grid", "Grid 2x2") { self.execute_command("layout_grid", ctx); ui.close(); }
                            ui.separator();
                            if kb_menu_btn(ui, &self.keybindings, "pane_clone", "Clone File to Other Pane") { self.execute_command("pane_clone", ctx); ui.close(); }
                        });
                        ui.menu_button("Color Scheme", |ui| {
                            for t in UiTheme::all() {
                                if ui.button(t.name).clicked() {
                                    self.theme = t;
                                    self.theme.apply_to_egui(ctx);
                                    self.syntax_engine.active_theme_name = self.theme.syntect_theme.to_string();
                                    ui.close();
                                }
                            }
                        });
                    });

                    ui.menu_button("Goto", |ui| {
                        if kb_menu_btn(ui, &self.keybindings, "goto_anything", "Goto Anything...") { self.execute_command("goto_anything", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "goto_symbol", "Goto Symbol...") { self.execute_command("goto_symbol", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "goto_line", "Goto Line...") { self.execute_command("goto_line", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "goto_bracket", "Goto Matching Bracket") { self.execute_command("goto_bracket", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "goto_back", "Jump Back") { self.execute_command("goto_back", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "goto_forward", "Jump Forward") { self.execute_command("goto_forward", ctx); ui.close(); }
                        ui.separator();
                        if kb_menu_btn(ui, &self.keybindings, "tab_next", "Next Tab") { self.execute_command("tab_next", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "tab_prev", "Previous Tab") { self.execute_command("tab_prev", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "pane_next", "Focus Next Pane") { self.execute_command("pane_next", ctx); ui.close(); }
                        ui.separator();
                        if kb_menu_btn(ui, &self.keybindings, "bookmark_toggle", "Toggle Bookmark") { self.execute_command("bookmark_toggle", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "bookmark_next", "Next Bookmark") { self.execute_command("bookmark_next", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "bookmark_prev", "Previous Bookmark") { self.execute_command("bookmark_prev", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "bookmark_clear", "Clear All Bookmarks") { self.execute_command("bookmark_clear", ctx); ui.close(); }
                    });

                    ui.menu_button("Tools", |ui| {
                        if kb_menu_btn(ui, &self.keybindings, "cmd_palette", "Command Palette...") { self.execute_command("cmd_palette", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "pref_keybindings", "Key Bindings / Shortcuts...") { self.execute_command("pref_keybindings", ctx); ui.close(); }
                        ui.separator();
                        if kb_menu_btn(ui, &self.keybindings, "tool_json_pretty", "JSON Pretty Print") { self.execute_command("tool_json_pretty", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "tool_json_minify", "JSON Minify") { self.execute_command("tool_json_minify", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "tool_b64_enc", "Base64 Encode") { self.execute_command("tool_b64_enc", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "tool_b64_dec", "Base64 Decode") { self.execute_command("tool_b64_dec", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "tool_url_enc", "URL Encode") { self.execute_command("tool_url_enc", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "tool_url_dec", "URL Decode") { self.execute_command("tool_url_dec", ctx); ui.close(); }
                        ui.separator();
                        if kb_menu_btn(ui, &self.keybindings, "tool_summary", "Document Summary / Stats...") { self.execute_command("tool_summary", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "tool_hashes", "MD5 / SHA-1 / SHA-256 Digest...") { self.execute_command("tool_hashes", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "tool_ascii", "Character / ASCII Panel...") { self.execute_command("tool_ascii", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "tool_clipboard", "Clipboard History Ring...") { self.execute_command("tool_clipboard", ctx); ui.close(); }
                        ui.separator();
                        if kb_menu_btn(ui, &self.keybindings, "diff_disk", "Compare Active Tab vs Disk") { self.execute_command("diff_disk", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "diff_tabs", "Compare Active Tab vs Next Tab") { self.execute_command("diff_tabs", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "diff_pick_files", "Compare Two Disk Files...") { self.execute_command("diff_pick_files", ctx); ui.close(); }
                    });

                    ui.menu_button("Macro", |ui| {
                        let rec_label = if self.macro_recorder.recording {
                            "Stop Recording"
                        } else {
                            "Start Recording"
                        };
                        if kb_menu_btn(ui, &self.keybindings, "macro_record", rec_label) { self.execute_command("macro_record", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "macro_play", "Playback Once") { self.execute_command("macro_play", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "macro_run_n", "Run Macro Multiple Times...") { self.execute_command("macro_run_n", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "macro_save_named", "Save Current Macro...") { self.execute_command("macro_save_named", ctx); ui.close(); }
                        if !self.named_macros.is_empty() {
                            ui.separator();
                            ui.menu_button("Play Saved Macro", |ui| {
                                let mut names: Vec<String> = self.named_macros.keys().cloned().collect();
                                names.sort();
                                for name in names {
                                    if ui.button(&name).clicked() {
                                        if let Some(acts) = self.named_macros.get(&name).cloned() {
                                            if let Some(id) = self.active_doc_id() {
                                                let pfx = self.docs.get(&id).map(|d| self.syntax_engine.comment_prefix_for(d)).unwrap_or("//");
                                                if let Some(doc) = self.docs.get_mut(&id) {
                                                    apply_macro_once(doc, &acts, pfx);
                                                }
                                            }
                                        }
                                        ui.close();
                                    }
                                }
                            });
                        }
                    });

                    ui.menu_button("Help", |ui| {
                        if kb_menu_btn(ui, &self.keybindings, "pref_keybindings", "Keyboard Shortcuts / Key Bindings...") { self.execute_command("pref_keybindings", ctx); ui.close(); }
                        if kb_menu_btn(ui, &self.keybindings, "cmd_palette", "Command Palette...") { self.execute_command("cmd_palette", ctx); ui.close(); }
                        ui.separator();
                        if kb_menu_btn(ui, &self.keybindings, "tool_summary", "Document Summary / Stats...") { self.execute_command("tool_summary", ctx); ui.close(); }
                    });
                });
            });
    }

    fn draw_sidebar(&mut self, ui: &mut egui::Ui) {
        if !self.show_sidebar || self.distraction_free {
            return;
        }
        egui::Panel::left("sidebar")
            .default_size(235.0)
            .min_size(160.0)
            .max_size(420.0)
            .frame(
                egui::Frame::new()
                    .fill(self.theme.sidebar_bg)
                    .stroke(Stroke::new(1.0, self.theme.border))
                    .inner_margin(egui::Margin::same(6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.sidebar_tab, SidebarTab::Files, "Files");
                    ui.selectable_value(&mut self.sidebar_tab, SidebarTab::Symbols, "Symbols");
                });
                ui.separator();

                match self.sidebar_tab {
                    SidebarTab::Files => {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            ui.label(RichText::new("OPEN FILES").small().strong().color(self.theme.text_muted));
                            let open_list: Vec<(u64, String, bool)> = self
                                .docs
                                .values()
                                .map(|d| (d.id, d.display_name(), self.active_doc_id() == Some(d.id)))
                                .collect();
                            for (id, label, active) in open_list {
                                if ui.selectable_label(active, label).clicked() {
                                    self.focus_doc_id(id);
                                }
                            }

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("FOLDERS").small().strong().color(self.theme.text_muted));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("+").on_hover_text("Add Folder").clicked() {
                                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                            self.add_workspace_folder(dir);
                                        }
                                    }
                                });
                            });

                            let folders = self.workspace_folders.clone();
                            for dir in folders {
                                self.draw_dir_tree(ui, &dir, 0);
                            }
                        });
                    }
                    SidebarTab::Symbols => {
                        let symbols = self
                            .active_doc_id()
                            .and_then(|id| self.docs.get(&id))
                            .map(extract_symbols)
                            .unwrap_or_default();
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            if symbols.is_empty() {
                                ui.label(RichText::new("No symbols found").small().color(self.theme.text_muted));
                            } else {
                                for sym in symbols {
                                    let label = format!("[{}] {}", sym.kind, sym.name);
                                    if ui.selectable_label(false, label).clicked() {
                                        if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                                            doc.goto_line_col(sym.line_1based, 1);
                                            doc.scroll_line = sym.line_1based.saturating_sub(5) as f32;
                                        }
                                    }
                                }
                            }
                        });
                    }
                }
            });
    }

    fn draw_dir_tree(&mut self, ui: &mut egui::Ui, dir: &Path, depth: usize) {
        if depth > 6 {
            return;
        }
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| dir.display().to_string());
        let expanded = self.expanded_dirs.contains(dir);
        let arrow = if expanded { "▾" } else { "▸" };
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 10.0);
            if ui
                .selectable_label(false, RichText::new(format!("{arrow} {name}")).strong().color(self.theme.text_primary))
                .clicked()
            {
                if expanded {
                    self.expanded_dirs.remove(dir);
                } else {
                    self.expanded_dirs.insert(dir.to_path_buf());
                }
            }
        });
        if !expanded {
            return;
        }

        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|x| x.path())).collect();
        entries.sort_by(|a, b| {
            b.is_dir()
                .cmp(&a.is_dir())
                .then_with(|| a.file_name().cmp(&b.file_name()))
        });
        for child in entries {
            let cname = child
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if cname == ".git" || cname == "target" || cname == "node_modules" {
                continue;
            }
            if child.is_dir() {
                self.draw_dir_tree(ui, &child, depth + 1);
            } else {
                ui.horizontal(|ui| {
                    ui.add_space((depth + 1) as f32 * 10.0);
                    let resp = ui.selectable_label(false, RichText::new(&cname).color(self.theme.text_muted));
                    if resp.double_clicked() {
                        self.open_file_in_active_pane(&child, false, None);
                    } else if resp.clicked() {
                        self.open_file_in_active_pane(&child, true, None);
                    }
                });
            }
        }
    }

    fn draw_status_bar(&mut self, ui: &mut egui::Ui) {
        if self.distraction_free {
            return;
        }
        egui::Panel::bottom("status_bar")
            .exact_size(24.0)
            .frame(
                egui::Frame::new()
                    .fill(self.theme.statusbar_bg)
                    .stroke(Stroke::new(1.0, self.theme.border))
                    .inner_margin(egui::Margin::symmetric(10, 2)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(id) = self.active_doc_id() {
                        if let Some(doc) = self.docs.get(&id) {
                            let (line, col) = doc.caret_line_col();
                            ui.label(
                                RichText::new(format!("Line {}, Column {}", line + 1, col + 1))
                                    .small()
                                    .color(self.theme.text_primary),
                            );
                            if doc.selection.len() > 1 {
                                ui.separator();
                                ui.label(
                                    RichText::new(format!("{} selection regions", doc.selection.len()))
                                        .small()
                                        .color(self.theme.accent),
                                );
                            } else if !doc.selection.primary_region().is_empty() {
                                ui.separator();
                                ui.label(
                                    RichText::new(format!(
                                        "{} chars selected",
                                        doc.selection.primary_region().len()
                                    ))
                                    .small()
                                    .color(self.theme.text_muted),
                                );
                            }
                            if doc.tail_mode {
                                ui.separator();
                                ui.label(RichText::new("TAIL").small().strong().color(self.theme.accent));
                            }
                            if doc.hex_mode {
                                ui.separator();
                                ui.label(RichText::new("HEX").small().strong().color(self.theme.accent));
                            }
                            if doc.rope.is_mmap() {
                                ui.separator();
                                let lbl = if doc.rope.is_indexing() { "MMAP (indexing...)" } else { "MMAP" };
                                ui.label(RichText::new(lbl).small().strong().color(self.theme.accent));
                            }
                        }
                    }

                    if self.chord_ctrl_k.is_some() {
                        ui.separator();
                        ui.label(RichText::new("CHORD: Ctrl+K ...").small().strong().color(self.theme.accent));
                    }

                    if self.macro_recorder.recording {
                        ui.separator();
                        ui.label(RichText::new("● REC MACRO").small().strong().color(Color32::from_rgb(240, 95, 95)));
                    }

                    if let Some((ref msg, ts)) = self.status_toast {
                        if ts.elapsed() < Duration::from_secs(4) {
                            ui.separator();
                            ui.label(RichText::new(msg).small().color(self.theme.accent));
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let Some(id) = self.active_doc_id() else {
                            return;
                        };
                        let Some(doc) = self.docs.get(&id) else {
                            return;
                        };
                        let syn_name = self.syntax_engine.resolve_syntax(doc).name.clone();
                        let enc_label = doc.encoding.label();
                        let eol_label = doc.eol.label();
                        let indent_label = if doc.use_spaces {
                            format!("Spaces: {}", doc.tab_size)
                        } else {
                            format!("Tab Size: {}", doc.tab_size)
                        };

                        let syntaxes = self.syntax_engine.syntax_names();
                        let wrap_lbl = if doc.word_wrap { "Wrap" } else { "NoWrap" };
                        if ui.button(RichText::new(wrap_lbl).small()).clicked() {
                            if let Some(d) = self.docs.get_mut(&id) {
                                d.word_wrap = !d.word_wrap;
                            }
                        }
                        egui::ComboBox::from_id_salt("status_syntax")
                            .selected_text(RichText::new(syn_name).small())
                            .width(120.0)
                            .show_ui(ui, |ui| {
                                for s in syntaxes {
                                    if let Some(doc_mut) = self.docs.get_mut(&id) {
                                        let cur = doc_mut.syntax_override.as_deref() == Some(s.as_str());
                                        if ui.selectable_label(cur, &s).clicked() {
                                            doc_mut.syntax_override = Some(s);
                                        }
                                    }
                                }
                            });

                        ui.menu_button(RichText::new(enc_label).small(), |ui| {
                            for &enc in TextEncoding::all() {
                                if ui.button(enc.label()).clicked() {
                                    if let Some(d) = self.docs.get_mut(&id) {
                                        d.encoding = enc;
                                    }
                                    ui.close();
                                }
                            }
                        });

                        ui.menu_button(RichText::new(eol_label).small(), |ui| {
                            for (lbl, kind) in [("CRLF (Windows)", EolKind::Crlf), ("LF (Unix)", EolKind::Lf), ("CR (Classic)", EolKind::Cr)] {
                                if ui.button(lbl).clicked() {
                                    if let Some(d) = self.docs.get_mut(&id) {
                                        d.convert_eol(kind);
                                    }
                                    ui.close();
                                }
                            }
                        });

                        ui.menu_button(RichText::new(indent_label).small(), |ui| {
                            if ui.button("Indent Using Spaces").clicked() {
                                if let Some(d) = self.docs.get_mut(&id) {
                                    d.use_spaces = !d.use_spaces;
                                }
                                ui.close();
                            }
                            for sz in [2usize, 4, 8] {
                                if ui.button(format!("Tab Width: {sz}")).clicked() {
                                    if let Some(d) = self.docs.get_mut(&id) {
                                        d.tab_size = sz;
                                    }
                                    ui.close();
                                }
                            }
                        });
                    });
                });
            });
    }

    fn draw_pane(&mut self, ui: &mut egui::Ui, pane_idx: usize, ctx: &egui::Context) {
        let is_active_pane = pane_idx == self.active_pane;
        let tabs = self.panes[pane_idx].tabs.clone();
        let active_tab = self.panes[pane_idx].active_tab;

        egui::Frame::new()
            .fill(self.theme.editor_bg)
            .stroke(Stroke::new(
                1.0,
                if is_active_pane && self.panes.len() > 1 {
                    self.theme.accent.gamma_multiply(0.55)
                } else {
                    self.theme.border
                },
            ))
            .show(ui, |ui| {
                // Sleek Sublime-style Tab Bar
                egui::Frame::new()
                    .fill(self.theme.chrome_bg)
                    .inner_margin(egui::Margin::symmetric(4, 2))
                    .show(ui, |ui| {
                        egui::ScrollArea::horizontal()
                            .id_salt(("tab_scroll", pane_idx))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    for tid in tabs {
                                        let Some(doc) = self.docs.get(&tid) else {
                                            continue;
                                        };
                                        let is_active = Some(tid) == active_tab;
                                        let mut title = RichText::new(doc.display_name()).small().color(if is_active {
                                            self.theme.text_primary
                                        } else {
                                            self.theme.text_muted
                                        });
                                        if doc.is_preview {
                                            title = title.italics();
                                        }

                                        let is_dirty = doc.is_dirty();
                                        let tab_bg = if is_active {
                                            self.theme.tab_active_bg
                                        } else {
                                            self.theme.tab_inactive_bg
                                        };

                                        let frame_resp = egui::Frame::new()
                                            .fill(tab_bg)
                                            .corner_radius(egui::CornerRadius {
                                                nw: 5,
                                                ne: 5,
                                                sw: 0,
                                                se: 0,
                                            })
                                            .stroke(Stroke::new(
                                                if is_active { 1.0 } else { 0.5 },
                                                self.theme.border.gamma_multiply(if is_active { 0.9 } else { 0.5 }),
                                            ))
                                            .inner_margin(egui::Margin::symmetric(10, 5))
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    let lbl_resp = ui.add(
                                                        egui::Label::new(title).sense(egui::Sense::click_and_drag()),
                                                    );
                                                    let close_col = if is_dirty {
                                                        self.theme.accent
                                                    } else {
                                                        self.theme.text_muted
                                                    };
                                                    let close_resp = ui.add(
                                                        egui::Button::new(RichText::new("×").small().color(close_col))
                                                            .frame(false),
                                                    );
                                                    (lbl_resp, close_resp)
                                                })
                                                .inner
                                            });
                                        if is_active {
                                            let r = frame_resp.response.rect;
                                            let bar_col = if is_active_pane {
                                                self.theme.accent
                                            } else {
                                                self.theme.accent.gamma_multiply(0.45)
                                            };
                                            ui.painter().line_segment(
                                                [Pos2::new(r.min.x + 2.0, r.min.y + 1.0), Pos2::new(r.max.x - 2.0, r.min.y + 1.0)],
                                                Stroke::new(2.0, bar_col),
                                            );
                                        }
                                        let (lbl_resp, close_resp) = frame_resp.inner;
                                        lbl_resp.dnd_set_drag_payload((pane_idx, tid));
                                        if let Some(payload) = lbl_resp.dnd_release_payload::<(usize, u64)>() {
                                            let (src_pane, src_tid) = *payload;
                                            if src_tid != tid {
                                                if let Some(sp) = self.panes.get_mut(src_pane) {
                                                    sp.tabs.retain(|&x| x != src_tid);
                                                    if sp.active_tab == Some(src_tid) {
                                                        sp.active_tab = sp.tabs.first().copied();
                                                    }
                                                }
                                                if let Some(dp) = self.panes.get_mut(pane_idx) {
                                                    dp.tabs.retain(|&x| x != src_tid);
                                                    let ins = dp.tabs.iter().position(|&x| x == tid).unwrap_or(dp.tabs.len());
                                                    dp.tabs.insert(ins, src_tid);
                                                    dp.active_tab = Some(src_tid);
                                                }
                                                self.active_pane = pane_idx;
                                            }
                                        }
                                        if lbl_resp.clicked() {
                                            self.active_pane = pane_idx;
                                            self.panes[pane_idx].active_tab = Some(tid);
                                        }
                                        if lbl_resp.double_clicked() {
                                            if let Some(d) = self.docs.get_mut(&tid) {
                                                d.is_preview = false;
                                            }
                                        }
                                        if lbl_resp.middle_clicked() || close_resp.clicked() {
                                            self.request_close_tab(pane_idx, tid);
                                            continue;
                                        }
                                        lbl_resp.context_menu(|ui| {
                                            if ui.button("Close").clicked() {
                                                self.request_close_tab(pane_idx, tid);
                                                ui.close();
                                            }
                                            if ui.button("Close Others").clicked() {
                                                self.request_close_others(pane_idx, tid);
                                                ui.close();
                                            }
                                            if ui.button("Clone to Other Pane").clicked() {
                                                self.active_pane = pane_idx;
                                                self.panes[pane_idx].active_tab = Some(tid);
                                                self.clone_active_to_other_pane();
                                                ui.close();
                                            }
                                            if ui.button("Toggle Tail Mode").clicked() {
                                                if let Some(d) = self.docs.get_mut(&tid) {
                                                    d.tail_mode = !d.tail_mode;
                                                }
                                                ui.close();
                                            }
                                            if ui.button("Toggle Hex View").clicked() {
                                                if let Some(d) = self.docs.get_mut(&tid) {
                                                    d.hex_mode = !d.hex_mode;
                                                }
                                                ui.close();
                                            }
                                            if ui.button("Copy File Path").clicked() {
                                                if let Some(p) = self.docs.get(&tid).and_then(|d| d.path.as_ref()) {
                                                    if let Ok(mut cb) = arboard::Clipboard::new() {
                                                        let _ = cb.set_text(p.display().to_string());
                                                    }
                                                }
                                                ui.close();
                                            }
                                        });
                                    }

                                    if ui.button("+").on_hover_text("New Tab (Ctrl+N)").clicked() {
                                        self.active_pane = pane_idx;
                                        self.new_tab();
                                    }
                                });
                            });
                    });

                // Editor Canvas for active tab in this pane
                if let Some(doc_id) = self.panes[pane_idx].active_tab {
                    let mut focus_clicked = false;
                    let search_opts = if self.find_panel.mode != FindPanelMode::Closed {
                        Some(&self.find_panel.opts)
                    } else {
                        None
                    };
                    let viewport_h = ui.available_height();

                    if let Some(doc) = self.docs.get_mut(&doc_id) {
                        let cache = self
                            .syntax_caches
                            .entry(doc_id)
                            .or_insert_with(|| DocumentSyntaxCache::new(doc_id));
                        show_editor_canvas(
                            ui,
                            doc,
                            &self.syntax_engine,
                            cache,
                            &mut self.galley_cache,
                            &mut self.interaction,
                            search_opts,
                            &self.display,
                            &self.theme,
                            is_active_pane,
                            &mut focus_clicked,
                        );

                        if is_active_pane && self.overlay.mode == PaletteMode::Closed && !self.find_panel.request_focus {
                            // Only route typing to editor when no TextEdit widget (find bar/palette) currently has keyboard focus
                            let any_widget_focused = ctx.memory(|m| m.focused().is_some());
                            if !any_widget_focused {
                                let comment_prefix = self.syntax_engine.comment_prefix_for(doc);
                                let mut edited = false;
                                handle_editor_key_events(
                                    ctx,
                                    doc,
                                    &mut self.interaction,
                                    comment_prefix,
                                    &mut edited,
                                    &mut self.macro_recorder.actions,
                                    self.macro_recorder.recording,
                                );
                                if edited {
                                    doc.is_preview = false;
                                    ensure_caret_visible(doc, viewport_h, self.display.font_size);
                                }
                            }
                        }
                    }

                    if focus_clicked {
                        self.active_pane = pane_idx;
                    }
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new("Text VK — Ctrl+N New File | Ctrl+O Open | Ctrl+P Goto Anything | Ctrl+Shift+P Command Palette")
                                .color(self.theme.text_muted),
                        );
                    });
                }
            });
    }
}

impl eframe::App for TextVkApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx_owned = ui.ctx().clone();
        let ctx = &ctx_owned;
        self.poll_disk_and_tail();
        if self.active_doc_id().and_then(|id| self.docs.get(&id)).map(|d| d.rope.is_indexing()).unwrap_or(false) {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
        if self.last_session_save.elapsed() > Duration::from_secs(15) {
            self.save_session();
            self.last_session_save = Instant::now();
        }

        // Handle dropped files onto window
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        for p in dropped {
            if p.is_dir() {
                self.add_workspace_folder(p);
            } else {
                self.open_file_in_active_pane(&p, false, None);
            }
        }

        self.handle_global_shortcuts(ctx);
        self.draw_menu_bar(ui);
        self.draw_sidebar(ui);
        self.draw_status_bar(ui);

        // Bottom Find / Replace / Find in Files panel
        if self.find_panel.mode != FindPanelMode::Closed {
            egui::Panel::bottom("find_panel")
                .frame(egui::Frame::new().fill(self.theme.sidebar_bg))
                .show(ui, |ui| {
                    let act = show_find_panel(ui, &mut self.find_panel, &self.theme);
                    match act {
                        FindPanelAction::FindNext => {
                            if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                                match find_next_in_doc(doc, &self.find_panel.opts, true) {
                                    Ok(Some(_)) => {
                                        self.find_panel.status_msg.clear();
                                        let (l, _) = doc.caret_line_col();
                                        doc.scroll_line = l.saturating_sub(6) as f32;
                                    }
                                    Ok(None) => self.find_panel.status_msg = "No match".into(),
                                    Err(e) => self.find_panel.status_msg = e,
                                }
                            }
                        }
                        FindPanelAction::FindPrev => {
                            if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                                match find_next_in_doc(doc, &self.find_panel.opts, false) {
                                    Ok(Some(_)) => {
                                        self.find_panel.status_msg.clear();
                                        let (l, _) = doc.caret_line_col();
                                        doc.scroll_line = l.saturating_sub(6) as f32;
                                    }
                                    Ok(None) => self.find_panel.status_msg = "No match".into(),
                                    Err(e) => self.find_panel.status_msg = e,
                                }
                            }
                        }
                        FindPanelAction::IncrementalChanged => {
                            if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                                if doc.is_large_file || doc.rope.len_bytes() > 4 * 1024 * 1024 {
                                    let sl = (doc.scroll_line.floor() as usize).saturating_sub(25);
                                    let el = (sl + 120).min(doc.rope.len_lines().max(1));
                                    let sc = doc.rope.line_to_char(sl);
                                    let ec = if el < doc.rope.len_lines() {
                                        doc.rope.line_to_char(el)
                                    } else {
                                        doc.rope.len_chars()
                                    };
                                    self.find_panel.match_count =
                                        text_vk::search::find_matches_in_char_range(doc, &self.find_panel.opts, sc, ec, 5000)
                                            .map(|v| v.len())
                                            .unwrap_or(0);
                                } else {
                                    self.find_panel.match_count =
                                        text_vk::search::find_all_matches(doc, &self.find_panel.opts, 5000)
                                            .map(|v| v.len())
                                            .unwrap_or(0);
                                }
                                if self.find_panel.mode == FindPanelMode::Incremental {
                                    let _ = find_next_in_doc(doc, &self.find_panel.opts, true);
                                    let (l, _) = doc.caret_line_col();
                                    doc.scroll_line = l.saturating_sub(6) as f32;
                                }
                            }
                        }
                        FindPanelAction::FindAll => {
                            if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                                match find_all_and_select(doc, &self.find_panel.opts) {
                                    Ok(n) => {
                                        self.find_panel.status_msg = format!("Selected {n} occurrences");
                                        self.find_panel.mode = FindPanelMode::Closed;
                                    }
                                    Err(e) => self.find_panel.status_msg = e,
                                }
                            }
                        }
                        FindPanelAction::ReplaceOne => {
                            if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                                match replace_current_and_next(doc, &self.find_panel.opts) {
                                    Ok(_) => self.find_panel.status_msg.clear(),
                                    Err(e) => self.find_panel.status_msg = e,
                                }
                            }
                        }
                        FindPanelAction::ReplaceAll => {
                            let mut err_toast = None;
                            if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                                let opts = &self.find_panel.opts;
                                match doc.replace_all_text(
                                    &opts.query,
                                    &opts.replace,
                                    opts.case_sensitive,
                                    opts.whole_word,
                                    opts.use_regex,
                                    opts.in_selection,
                                ) {
                                    Ok(n) => self.find_panel.status_msg = format!("Replaced {n}"),
                                    Err(e) => {
                                        self.find_panel.status_msg = e.clone();
                                        err_toast = Some(e);
                                    }
                                }
                            }
                            if let Some(msg) = err_toast {
                                self.toast(msg);
                            }
                        }
                        FindPanelAction::RunFindInFiles(dir) => {
                            match search_in_folder(&dir, &self.find_panel.opts, 1500) {
                                Ok(res) => {
                                    self.find_panel.status_msg = format!("{} matches", res.len());
                                    self.find_panel.file_results = res;
                                }
                                Err(e) => self.find_panel.status_msg = e,
                            }
                        }
                        FindPanelAction::RunReplaceInFiles(dir) => {
                            match replace_in_folder(&dir, &self.find_panel.opts) {
                                Ok(sum) => {
                                    for p in &sum.modified_paths {
                                        let canon = p.canonicalize().unwrap_or_else(|_| p.clone());
                                        for doc in self.docs.values_mut() {
                                            if !doc.is_dirty() {
                                                if doc.path.as_ref().map(|dp| dp.canonicalize().unwrap_or_else(|_| dp.clone()) == canon).unwrap_or(false) {
                                                    let _ = doc.reload_from_disk();
                                                }
                                            }
                                        }
                                    }
                                    self.find_panel.status_msg = format!(
                                        "Replaced {} in {} file(s)",
                                        sum.total_replacements, sum.files_modified
                                    );
                                    if let Ok(res) = search_in_folder(&dir, &self.find_panel.opts, 1500) {
                                        self.find_panel.file_results = res;
                                    }
                                }
                                Err(e) => self.find_panel.status_msg = e,
                            }
                        }
                        FindPanelAction::OpenFileMatch(path, line, col) => {
                            self.open_file_in_active_pane(&path, false, Some(line));
                            if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                                doc.goto_line_col(line, col);
                                doc.scroll_line = line.saturating_sub(6) as f32;
                            }
                        }
                        FindPanelAction::Close => {
                            self.find_panel.mode = FindPanelMode::Closed;
                        }
                        FindPanelAction::None => {}
                    }
                });
        }

        // Main Editor / Diff Central Panel
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(self.theme.editor_bg))
            .show(ui, |ui| {
                if let Some(mut diff) = self.diff_view.take() {
                    let mut close_diff = false;
                    show_diff_view(ui, &mut diff, &self.theme, &mut close_diff);
                    if !close_diff {
                        self.diff_view = Some(diff);
                    }
                    return;
                }

                let avail = ui.available_rect_before_wrap();
                match self.layout {
                    PaneLayout::Single => {
                        self.draw_pane(ui, 0, ctx);
                    }
                    PaneLayout::Cols2 | PaneLayout::Cols3 | PaneLayout::Cols4 => {
                        let count = self.layout.pane_count();
                        let w = avail.width() / count as f32;
                        ui.horizontal(|ui| {
                            for i in 0..count {
                                ui.allocate_ui(Vec2::new(w, avail.height()), |ui| {
                                    self.draw_pane(ui, i, ctx);
                                });
                            }
                        });
                    }
                    PaneLayout::Rows2 => {
                        let h = avail.height() * 0.5;
                        ui.vertical(|ui| {
                            for i in 0..2 {
                                ui.allocate_ui(Vec2::new(avail.width(), h), |ui| {
                                    self.draw_pane(ui, i, ctx);
                                });
                            }
                        });
                    }
                    PaneLayout::Grid2x2 => {
                        let w = avail.width() * 0.5;
                        let h = avail.height() * 0.5;
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.allocate_ui(Vec2::new(w, h), |ui| self.draw_pane(ui, 0, ctx));
                                ui.allocate_ui(Vec2::new(w, h), |ui| self.draw_pane(ui, 1, ctx));
                            });
                            ui.horizontal(|ui| {
                                ui.allocate_ui(Vec2::new(w, h), |ui| self.draw_pane(ui, 2, ctx));
                                ui.allocate_ui(Vec2::new(w, h), |ui| self.draw_pane(ui, 3, ctx));
                            });
                        });
                    }
                }
            });

        self.draw_close_confirm_modal(ctx);

        // Floating Overlays (Command Palette, Goto Anything, Key Bindings, Diff tools, ASCII, Clipboard, Hash)
        if self.overlay.mode != PaletteMode::Closed {
            let mut goto_items = Vec::new();
            if self.overlay.mode == PaletteMode::GotoAnything {
                for d in self.docs.values() {
                    goto_items.push(GotoItem::OpenTab {
                        doc_id: d.id,
                        title: d.title.clone(),
                        subtitle: d
                            .path
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "Unsaved buffer".into()),
                    });
                }
                for p in &self.workspace_file_index {
                    goto_items.push(GotoItem::WorkspaceFile {
                        path: p.clone(),
                        rel_display: p.display().to_string(),
                    });
                }
            }
            let symbols = if matches!(self.overlay.mode, PaletteMode::GotoSymbol | PaletteMode::GotoAnything) {
                self.active_doc_id()
                    .and_then(|id| self.docs.get(&id))
                    .map(extract_symbols)
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let active_doc_lines: Vec<(usize, String)> = if self.overlay.mode == PaletteMode::GotoAnything && self.overlay.query.trim_start().starts_with('#') {
                self.active_doc_id()
                    .and_then(|id| self.docs.get(&id))
                    .map(|doc| {
                        let cap = doc.rope.len_lines().min(20_000);
                        (0..cap)
                            .map(|i| (i + 1, doc.rope.line_string(i)))
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

            let syntax_names = if self.overlay.mode == PaletteMode::SyntaxPicker {
                self.syntax_engine.syntax_names()
            } else {
                Vec::new()
            };
            let theme_names: Vec<&'static str> = UiTheme::all().into_iter().map(|t| t.name).collect();

            let act = show_overlays(
                ctx,
                &mut self.overlay,
                &mut self.keybindings,
                &goto_items,
                &symbols,
                &active_doc_lines,
                &self.clipboard_ring,
                &syntax_names,
                &theme_names,
                &self.theme,
            );
            match act {
                OverlayAction::ExecuteCommand(id) => self.execute_command(&id, ctx),
                OverlayAction::SetSyntax(syn) => {
                    if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                        doc.syntax_override = Some(syn.clone());
                        doc.bump_edit_version();
                        self.toast(format!("Syntax: {syn}"));
                    }
                }
                OverlayAction::SetTheme(name) => {
                    self.theme = UiTheme::by_name(&name);
                    self.theme.apply_to_egui(ctx);
                    self.syntax_engine.active_theme_name = self.theme.syntect_theme.to_string();
                    self.toast(format!("Color Scheme: {}", self.theme.name));
                }
                OverlayAction::OpenTab(id) => self.focus_doc_id(id),
                OverlayAction::OpenFile(p, line) => {
                    self.open_file_in_active_pane(&p, false, line);
                    if let Some(l) = line {
                        if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                            doc.scroll_line = l.saturating_sub(6) as f32;
                        }
                    }
                }
                OverlayAction::GotoLine(line) => {
                    if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                        doc.goto_line_col(line, 1);
                        doc.scroll_line = line.saturating_sub(6) as f32;
                    }
                }
                OverlayAction::RunMacroTimes(n) => self.replay_macro(n),
                OverlayAction::RunMacroToEof => self.replay_macro_until_eof(),
                OverlayAction::SaveNamedMacro(name) => {
                    self.named_macros.insert(name.clone(), self.macro_recorder.actions.clone());
                    self.save_named_macros();
                    self.toast(format!("Saved macro '{name}'"));
                }
                OverlayAction::ApplyColumnEditor(cfg) => {
                    self.apply_column_editor(&cfg);
                }
                OverlayAction::InsertText(t) => {
                    if let Some(doc) = self.active_doc_id().and_then(|id| self.docs.get_mut(&id)) {
                        doc.insert_text_smart(&t);
                    }
                }
                OverlayAction::None => {}
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_session();
    }
}

fn kb_menu_btn(ui: &mut egui::Ui, kb: &KeyBindings, cmd_id: &str, label: &str) -> bool {
    let sc = kb.shortcut_label(cmd_id);
    let btn = if sc.is_empty() {
        egui::Button::new(label)
    } else {
        egui::Button::new(label).shortcut_text(sc)
    };
    ui.add(btn).clicked()
}

fn apply_macro_once(doc: &mut Document, actions: &[MacroAction], comment_prefix: &str) {
    for act in actions {
        match act {
            MacroAction::InsertText(t) => doc.insert_text_smart(t),
            MacroAction::Newline => doc.insert_newline(),
            MacroAction::Backspace => doc.backspace(),
            MacroAction::Delete => doc.delete_forward(),
            MacroAction::DuplicateLine => doc.duplicate_line_or_selection(),
            MacroAction::DeleteLine => doc.delete_lines(),
            MacroAction::JoinLines => doc.join_lines(),
            MacroAction::ToggleComment => doc.toggle_line_comment(comment_prefix),
            MacroAction::Indent => doc.indent_lines(),
            MacroAction::Unindent => doc.unindent_lines(),
            MacroAction::ToUpper => doc.transform_case(CaseMode::Upper),
            MacroAction::ToLower => doc.transform_case(CaseMode::Lower),
            MacroAction::TrimTrailing => doc.trim_whitespace(false, true),
            MacroAction::SelectLine => doc.selection.expand_to_line(&doc.rope),
            MacroAction::QuickAddNext => {
                doc.selection.quick_add_next(&doc.rope);
            }
            MacroAction::Move(kind, extend) => {
                let mk = match kind.as_str() {
                    "left" => MoveKind::Left,
                    "right" => MoveKind::Right,
                    "up" => MoveKind::Up,
                    "down" => MoveKind::Down,
                    "home" => MoveKind::LineStartSmart,
                    "end" => MoveKind::LineEnd,
                    _ => continue,
                };
                doc.selection.move_all(&doc.rope, mk, *extend);
            }
        }
    }
}
