use crate::search::{FileSearchMatch, SearchOptions};
use crate::ui::theme::UiTheme;
use eframe::egui::{self, Color32, Key, RichText};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindPanelMode {
    Closed,
    Find,
    Replace,
    Incremental,
    FindInFiles,
}

#[derive(Debug)]
pub struct FindPanelState {
    pub mode: FindPanelMode,
    pub opts: SearchOptions,
    pub folder_input: String,
    pub file_results: Vec<FileSearchMatch>,
    pub status_msg: String,
    pub request_focus: bool,
    pub match_count: usize,
}

impl Default for FindPanelState {
    fn default() -> Self {
        Self {
            mode: FindPanelMode::Closed,
            opts: SearchOptions::default(),
            folder_input: String::new(),
            file_results: Vec::new(),
            status_msg: String::new(),
            request_focus: false,
            match_count: 0,
        }
    }
}

pub enum FindPanelAction {
    None,
    FindNext,
    FindPrev,
    FindAll,
    ReplaceOne,
    ReplaceAll,
    RunFindInFiles(PathBuf),
    RunReplaceInFiles(PathBuf),
    OpenFileMatch(PathBuf, usize, usize),
    IncrementalChanged,
    Close,
}

pub fn show_find_panel(
    ui: &mut egui::Ui,
    state: &mut FindPanelState,
    theme: &UiTheme,
) -> FindPanelAction {
    if state.mode == FindPanelMode::Closed {
        return FindPanelAction::None;
    }
    let mut action = FindPanelAction::None;

    egui::Frame::new()
        .fill(theme.sidebar_bg)
        .stroke(egui::Stroke::new(1.0, theme.border))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            // Find-panel keyboard shortcuts (Alt+R/C/W/L, Ctrl+Alt+Enter Replace All, Alt+Enter Find All)
            let mut alt_r = false;
            let mut alt_c = false;
            let mut alt_w = false;
            let mut alt_l = false;
            let mut ctrl_alt_enter = false;
            let mut alt_enter = false;
            ui.input(|i| {
                for ev in &i.events {
                    if let egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = ev
                    {
                        let alt_only = modifiers.alt && !modifiers.ctrl;
                        let ctrl_alt = modifiers.ctrl && modifiers.alt;
                        match key {
                            Key::R if alt_only => alt_r = true,
                            Key::C | Key::S if alt_only => alt_c = true,
                            Key::W if alt_only => alt_w = true,
                            Key::L if alt_only => alt_l = true,
                            Key::Enter if ctrl_alt => ctrl_alt_enter = true,
                            Key::Enter if alt_only => alt_enter = true,
                            _ => {}
                        }
                    }
                }
            });
            if alt_r {
                state.opts.use_regex = !state.opts.use_regex;
                action = FindPanelAction::IncrementalChanged;
            }
            if alt_c {
                state.opts.case_sensitive = !state.opts.case_sensitive;
                action = FindPanelAction::IncrementalChanged;
            }
            if alt_w {
                state.opts.whole_word = !state.opts.whole_word;
                action = FindPanelAction::IncrementalChanged;
            }
            if alt_l && state.mode != FindPanelMode::FindInFiles {
                state.opts.in_selection = !state.opts.in_selection;
                action = FindPanelAction::IncrementalChanged;
            }

            ui.horizontal(|ui| {
                toggle_pill(ui, ".*", "Regex (Alt+R)", &mut state.opts.use_regex, theme);
                toggle_pill(ui, "Aa", "Case Sensitive (Alt+C / Alt+S)", &mut state.opts.case_sensitive, theme);
                toggle_pill(ui, "\"w\"", "Whole Word (Alt+W)", &mut state.opts.whole_word, theme);
                toggle_pill(ui, "Wrap", "Wrap Around", &mut state.opts.wrap_around, theme);
                if state.mode != FindPanelMode::FindInFiles {
                    toggle_pill(ui, "Sel", "In Selection (Alt+L)", &mut state.opts.in_selection, theme);
                }

                ui.separator();

                let find_resp = ui.add(
                    egui::TextEdit::singleline(&mut state.opts.query)
                        .hint_text("Find...")
                        .desired_width(280.0),
                );
                if state.request_focus {
                    find_resp.request_focus();
                    state.request_focus = false;
                }
                if find_resp.changed() {
                    action = FindPanelAction::IncrementalChanged;
                }
                let find_enter = (find_resp.has_focus() || find_resp.lost_focus())
                    && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.alt && !i.modifiers.ctrl);
                if find_enter {
                    let shift = ui.input(|i| i.modifiers.shift);
                    action = if state.mode == FindPanelMode::FindInFiles {
                        FindPanelAction::RunFindInFiles(PathBuf::from(state.folder_input.trim()))
                    } else if shift {
                        FindPanelAction::FindPrev
                    } else {
                        FindPanelAction::FindNext
                    };
                    find_resp.request_focus();
                } else if alt_enter && state.mode != FindPanelMode::FindInFiles {
                    action = FindPanelAction::FindAll;
                }

                if state.mode != FindPanelMode::FindInFiles {
                    if ui.button("Find").on_hover_text("Find Next (Enter)").clicked() {
                        action = FindPanelAction::FindNext;
                    }
                    if ui.button("Prev").on_hover_text("Find Previous (Shift+Enter)").clicked() {
                        action = FindPanelAction::FindPrev;
                    }
                    if ui.button("Find All").on_hover_text("Select All Matches (Alt+Enter)").clicked() {
                        action = FindPanelAction::FindAll;
                    }
                } else if ui.button("Find in Files").clicked() {
                    action = FindPanelAction::RunFindInFiles(PathBuf::from(state.folder_input.trim()));
                }

                if state.match_count > 0 {
                    ui.label(
                        RichText::new(format!("{} matches", state.match_count))
                            .small()
                            .color(theme.accent),
                    );
                }
                if !state.status_msg.is_empty() {
                    ui.label(RichText::new(&state.status_msg).small().color(theme.text_muted));
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("✕").on_hover_text("Close (Esc)").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        action = FindPanelAction::Close;
                    }
                });
            });

            if state.mode == FindPanelMode::Replace {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Replace:").small().color(theme.text_muted));
                    let rep_resp = ui.add(
                        egui::TextEdit::singleline(&mut state.opts.replace)
                            .hint_text("Replace with...")
                            .desired_width(280.0),
                    );
                    if (rep_resp.has_focus() || rep_resp.lost_focus())
                        && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.alt && !i.modifiers.ctrl)
                    {
                        action = FindPanelAction::ReplaceOne;
                        rep_resp.request_focus();
                    }
                    if ui.button("Replace").on_hover_text("Replace Next (Enter)").clicked() {
                        action = FindPanelAction::ReplaceOne;
                    }
                    if ui.button("Replace All").on_hover_text("Replace All (Ctrl+Alt+Enter)").clicked() || ctrl_alt_enter {
                        action = FindPanelAction::ReplaceAll;
                    }
                });
            }

            if state.mode == FindPanelMode::FindInFiles {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Where:").small().color(theme.text_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.folder_input)
                            .hint_text("Folder path...")
                            .desired_width(280.0),
                    );
                    if ui.button("Browse...").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                            state.folder_input = dir.display().to_string();
                        }
                    }
                    ui.separator();
                    ui.label(RichText::new("Replace:").small().color(theme.text_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut state.opts.replace)
                            .hint_text("Replace in files...")
                            .desired_width(200.0),
                    );
                    if ui.button("Replace in Files").clicked() {
                        action = FindPanelAction::RunReplaceInFiles(PathBuf::from(state.folder_input.trim()));
                    }
                });

                if !state.file_results.is_empty() {
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical()
                        .max_height(150.0)
                        .show(ui, |ui| {
                            for m in &state.file_results {
                                let label = format!(
                                    "{}:{}: {}",
                                    m.path.file_name().and_then(|n| n.to_str()).unwrap_or(""),
                                    m.line_1based,
                                    m.preview.trim()
                                );
                                if ui
                                    .selectable_label(
                                        false,
                                        RichText::new(label).monospace().small().color(theme.text_primary),
                                    )
                                    .clicked()
                                {
                                    action = FindPanelAction::OpenFileMatch(
                                        m.path.clone(),
                                        m.line_1based,
                                        m.col_1based,
                                    );
                                }
                            }
                        });
                }
            }
        });

    action
}

fn toggle_pill(ui: &mut egui::Ui, label: &str, tip: &str, val: &mut bool, theme: &UiTheme) {
    let fill = if *val {
        theme.accent
    } else {
        theme.tab_inactive_bg
    };
    let fg = if *val {
        Color32::WHITE
    } else {
        theme.text_muted
    };
    let btn = egui::Button::new(RichText::new(label).small().color(fg)).fill(fill);
    if ui.add(btn).on_hover_text(tip).clicked() {
        *val = !*val;
    }
}
