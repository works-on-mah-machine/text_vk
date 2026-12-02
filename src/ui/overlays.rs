use crate::diff::{DiffRowKind, LocalDiffView};
use crate::keybindings::{KeyBindings, KeyCombo};
use crate::syntax::symbols::SymbolEntry;
use crate::tools::HashResult;
use crate::ui::theme::UiTheme;
use eframe::egui::{self, Color32, Key, RichText, Stroke, Vec2};
use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaletteMode {
    #[default]
    Closed,
    CommandPalette,
    GotoAnything,
    GotoSymbol,
    GotoLine,
    SyntaxPicker,
    ThemePicker,
    KeyBindings,
    MacroRunN,
    SaveNamedMacro,
    ColumnEditor,
    SummaryStats,
    HashInspector,
    AsciiPanel,
    ClipboardRing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NumberBase {
    #[default]
    Dec,
    Hex,
    Oct,
    Bin,
}

#[derive(Debug, Clone)]
pub struct ColumnEditorConfig {
    pub is_number_mode: bool,
    pub text: String,
    pub initial: i64,
    pub increase_by: i64,
    pub repeat: usize,
    pub leading_zeros: bool,
    pub pad_width: usize,
    pub base: NumberBase,
    pub lines_if_single_caret: usize,
}

impl Default for ColumnEditorConfig {
    fn default() -> Self {
        Self {
            is_number_mode: true,
            text: String::new(),
            initial: 1,
            increase_by: 1,
            repeat: 1,
            leading_zeros: false,
            pad_width: 3,
            base: NumberBase::Dec,
            lines_if_single_caret: 10,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SummaryStatsInfo {
    pub title: String,
    pub backend: String,
    pub bytes: usize,
    pub chars: usize,
    pub lines: usize,
    pub words: usize,
    pub encoding: String,
    pub eol: String,
}

#[derive(Debug, Clone)]
pub enum GotoItem {
    OpenTab { doc_id: u64, title: String, subtitle: String },
    WorkspaceFile { path: PathBuf, rel_display: String },
}

#[derive(Default)]
pub struct OverlayState {
    pub mode: PaletteMode,
    pub query: String,
    pub selected: usize,
    pub request_focus: bool,
    pub capturing_binding_id: Option<String>,
    pub macro_repeat_count: usize,
    pub macro_name_input: String,
    pub column_cfg: ColumnEditorConfig,
    pub summary_info: Option<SummaryStatsInfo>,
    pub hash_result: Option<HashResult>,
}

pub enum OverlayAction {
    None,
    ExecuteCommand(String),
    SetSyntax(String),
    SetTheme(String),
    OpenTab(u64),
    OpenFile(PathBuf, Option<usize>),
    GotoLine(usize),
    RunMacroTimes(usize),
    RunMacroToEof,
    SaveNamedMacro(String),
    ApplyColumnEditor(ColumnEditorConfig),
    InsertText(String),
}

pub fn show_overlays(
    ctx: &egui::Context,
    state: &mut OverlayState,
    keybindings: &mut KeyBindings,
    goto_items: &[GotoItem],
    symbols: &[SymbolEntry],
    active_doc_lines: &[(usize, String)],
    clipboard_ring: &[String],
    syntax_names: &[String],
    theme_names: &[&'static str],
    theme: &UiTheme,
) -> OverlayAction {
    if state.mode == PaletteMode::Closed {
        return OverlayAction::None;
    }
    let mut action = OverlayAction::None;

    if state.capturing_binding_id.is_none() && ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.mode = PaletteMode::Closed;
        return OverlayAction::None;
    }

    match state.mode {
        PaletteMode::CommandPalette
        | PaletteMode::GotoAnything
        | PaletteMode::GotoSymbol
        | PaletteMode::GotoLine
        | PaletteMode::SyntaxPicker
        | PaletteMode::ThemePicker => {
            egui::Window::new("palette_overlay")
                .title_bar(false)
                .resizable(false)
                .collapsible(false)
                .anchor(egui::Align2::CENTER_TOP, egui::Vec2::new(0.0, 48.0))
                .min_width(580.0)
                .max_width(580.0)
                .frame(
                    egui::Frame::new()
                        .fill(theme.sidebar_bg)
                        .stroke(Stroke::new(1.0, theme.accent))
                        .corner_radius(6.0)
                        .inner_margin(egui::Margin::same(10)),
                )
                .show(ctx, |ui| {
                    let hint = match state.mode {
                        PaletteMode::CommandPalette => "Type a command...",
                        PaletteMode::GotoAnything => "Open file, :line, @symbol, or #text...",
                        PaletteMode::GotoSymbol => "Jump to symbol...",
                        PaletteMode::GotoLine => "Enter line number (e.g. 142)...",
                        PaletteMode::SyntaxPicker => "Select syntax highlighting language...",
                        PaletteMode::ThemePicker => "Select color scheme...",
                        _ => "",
                    };
                    let input = ui.add(
                        egui::TextEdit::singleline(&mut state.query)
                            .hint_text(hint)
                            .desired_width(f32::INFINITY),
                    );
                    if state.request_focus {
                        input.request_focus();
                        state.request_focus = false;
                    }
                    if input.changed() {
                        state.selected = 0;
                    }

                    let matcher = SkimMatcherV2::default();
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    if ui.input(|i| i.key_pressed(Key::ArrowDown)) {
                        state.selected += 1;
                    }
                    if ui.input(|i| i.key_pressed(Key::ArrowUp)) && state.selected > 0 {
                        state.selected -= 1;
                    }

                    ui.add_space(6.0);

                    match state.mode {
                        PaletteMode::GotoLine => {
                            let parsed = state.query.trim().trim_start_matches(':').parse::<usize>().ok();
                            ui.label(
                                RichText::new(match parsed {
                                    Some(l) => format!("Press Enter to jump to line {l}"),
                                    None => "Enter a 1-based line number".to_string(),
                                })
                                .small()
                                .color(theme.text_muted),
                            );
                            if enter {
                                if let Some(l) = parsed {
                                    action = OverlayAction::GotoLine(l);
                                    state.mode = PaletteMode::Closed;
                                }
                            }
                        }
                        PaletteMode::CommandPalette => {
                            let mut scored: Vec<(i64, usize)> = keybindings
                                .defs
                                .iter()
                                .enumerate()
                                .filter_map(|(idx, def)| {
                                    let hay = format!("{}: {}", def.category, def.label);
                                    if state.query.trim().is_empty() {
                                        Some((0, idx))
                                    } else {
                                        matcher.fuzzy_match(&hay, &state.query).map(|s| (s, idx))
                                    }
                                })
                                .collect();
                            scored.sort_by(|a, b| b.0.cmp(&a.0));
                            scored.truncate(14);
                            if !scored.is_empty() {
                                state.selected = state.selected.min(scored.len() - 1);
                            }

                            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                for (row_idx, (_, def_idx)) in scored.iter().enumerate() {
                                    let def = &keybindings.defs[*def_idx];
                                    let is_sel = row_idx == state.selected;
                                    let shortcut = keybindings.shortcut_label(def.id);
                                    let label = format!("{}: {}", def.category, def.label);
                                    let row_resp = ui.horizontal(|ui| {
                                        let r = ui.selectable_label(is_sel, label);
                                        if !shortcut.is_empty() {
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.label(RichText::new(shortcut).small().monospace().color(theme.accent));
                                            });
                                        }
                                        r
                                    });
                                    if row_resp.inner.clicked() || (enter && is_sel) {
                                        action = OverlayAction::ExecuteCommand(def.id.to_string());
                                        state.mode = PaletteMode::Closed;
                                    }
                                }
                            });
                        }
                        PaletteMode::SyntaxPicker => {
                            let mut scored: Vec<(i64, &String)> = syntax_names
                                .iter()
                                .filter_map(|s| {
                                    if state.query.trim().is_empty() {
                                        Some((0, s))
                                    } else {
                                        matcher.fuzzy_match(s, &state.query).map(|sc| (sc, s))
                                    }
                                })
                                .collect();
                            scored.sort_by(|a, b| b.0.cmp(&a.0));
                            scored.truncate(16);
                            if !scored.is_empty() {
                                state.selected = state.selected.min(scored.len() - 1);
                            }
                            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                for (row_idx, (_, syn_name)) in scored.iter().enumerate() {
                                    let is_sel = row_idx == state.selected;
                                    if ui.selectable_label(is_sel, *syn_name).clicked() || (enter && is_sel) {
                                        action = OverlayAction::SetSyntax((*syn_name).clone());
                                        state.mode = PaletteMode::Closed;
                                    }
                                }
                            });
                        }
                        PaletteMode::ThemePicker => {
                            let mut scored: Vec<(i64, &'static str)> = theme_names
                                .iter()
                                .copied()
                                .filter_map(|t| {
                                    if state.query.trim().is_empty() {
                                        Some((0, t))
                                    } else {
                                        matcher.fuzzy_match(t, &state.query).map(|sc| (sc, t))
                                    }
                                })
                                .collect();
                            scored.sort_by(|a, b| b.0.cmp(&a.0));
                            if !scored.is_empty() {
                                state.selected = state.selected.min(scored.len() - 1);
                            }
                            egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                                for (row_idx, (_, tname)) in scored.iter().enumerate() {
                                    let is_sel = row_idx == state.selected;
                                    if ui.selectable_label(is_sel, *tname).clicked() || (enter && is_sel) {
                                        action = OverlayAction::SetTheme(tname.to_string());
                                        state.mode = PaletteMode::Closed;
                                    }
                                }
                            });
                        }
                        PaletteMode::GotoAnything => {
                            let q = state.query.trim();
                            if let Some(sym_q) = q.strip_prefix('@') {
                                let mut scored: Vec<(i64, &SymbolEntry)> = symbols
                                    .iter()
                                    .filter_map(|sym| {
                                        if sym_q.is_empty() {
                                            Some((0, sym))
                                        } else {
                                            matcher.fuzzy_match(&sym.name, sym_q).map(|s| (s, sym))
                                        }
                                    })
                                    .collect();
                                scored.sort_by(|a, b| b.0.cmp(&a.0));
                                scored.truncate(20);
                                if !scored.is_empty() {
                                    state.selected = state.selected.min(scored.len() - 1);
                                }
                                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                    for (idx, (_, sym)) in scored.iter().enumerate() {
                                        let is_sel = idx == state.selected;
                                        if ui
                                            .selectable_label(
                                                is_sel,
                                                format!("@[{}] {}  (line {})", sym.kind, sym.name, sym.line_1based),
                                            )
                                            .clicked()
                                            || (enter && is_sel)
                                        {
                                            action = OverlayAction::GotoLine(sym.line_1based);
                                            state.mode = PaletteMode::Closed;
                                        }
                                    }
                                });
                            } else if let Some(txt_q) = q.strip_prefix('#') {
                                let low = txt_q.to_lowercase();
                                let matches: Vec<&(usize, String)> = active_doc_lines
                                    .iter()
                                    .filter(|(_, line)| {
                                        txt_q.is_empty() || line.to_lowercase().contains(&low)
                                    })
                                    .take(40)
                                    .collect();
                                if !matches.is_empty() {
                                    state.selected = state.selected.min(matches.len() - 1);
                                }
                                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                    for (idx, (line_num, preview)) in matches.iter().enumerate() {
                                        let is_sel = idx == state.selected;
                                        let disp: String = preview.trim().chars().take(72).collect();
                                        if ui
                                            .selectable_label(
                                                is_sel,
                                                RichText::new(format!("#{line_num}: {disp}")).monospace(),
                                            )
                                            .clicked()
                                            || (enter && is_sel)
                                        {
                                            action = OverlayAction::GotoLine(*line_num);
                                            state.mode = PaletteMode::Closed;
                                        }
                                    }
                                });
                            } else {
                                let (file_part, line_opt) = if let Some((f, l)) = q.split_once(':') {
                                    (f.trim(), l.trim().parse::<usize>().ok())
                                } else {
                                    (q, None)
                                };
                                if file_part.is_empty() && line_opt.is_some() {
                                    ui.label(
                                        RichText::new(format!("Press Enter to go to line {}", line_opt.unwrap()))
                                            .small()
                                            .color(theme.accent),
                                    );
                                    if enter {
                                        action = OverlayAction::GotoLine(line_opt.unwrap());
                                        state.mode = PaletteMode::Closed;
                                    }
                                } else {
                                    let mut scored: Vec<(i64, &GotoItem)> = goto_items
                                        .iter()
                                        .filter_map(|it| {
                                            let hay = match it {
                                                GotoItem::OpenTab { title, subtitle, .. } => format!("{title} {subtitle}"),
                                                GotoItem::WorkspaceFile { rel_display, .. } => rel_display.clone(),
                                            };
                                            if file_part.is_empty() {
                                                Some((0, it))
                                            } else {
                                                matcher.fuzzy_match(&hay, file_part).map(|s| (s, it))
                                            }
                                        })
                                        .collect();
                                    scored.sort_by(|a, b| b.0.cmp(&a.0));
                                    scored.truncate(18);
                                    if !scored.is_empty() {
                                        state.selected = state.selected.min(scored.len() - 1);
                                    }

                                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                        for (idx, (_, it)) in scored.iter().enumerate() {
                                            let is_sel = idx == state.selected;
                                            let label = match it {
                                                GotoItem::OpenTab { title, subtitle, .. } => format!("[Open] {title}  —  {subtitle}"),
                                                GotoItem::WorkspaceFile { rel_display, .. } => rel_display.clone(),
                                            };
                                            let resp = ui.selectable_label(is_sel, label);
                                            if resp.clicked() || (enter && is_sel) {
                                                match it {
                                                    GotoItem::OpenTab { doc_id, .. } => {
                                                        action = OverlayAction::OpenTab(*doc_id);
                                                    }
                                                    GotoItem::WorkspaceFile { path, .. } => {
                                                        action = OverlayAction::OpenFile(path.clone(), line_opt);
                                                    }
                                                }
                                                state.mode = PaletteMode::Closed;
                                            }
                                        }
                                    });
                                }
                            }
                        }
                        PaletteMode::GotoSymbol => {
                            let mut scored: Vec<(i64, &SymbolEntry)> = symbols
                                .iter()
                                .filter_map(|sym| {
                                    if state.query.trim().is_empty() {
                                        Some((0, sym))
                                    } else {
                                        matcher.fuzzy_match(&sym.name, &state.query).map(|s| (s, sym))
                                    }
                                })
                                .collect();
                            scored.sort_by(|a, b| b.0.cmp(&a.0));
                            scored.truncate(20);
                            if !scored.is_empty() {
                                state.selected = state.selected.min(scored.len() - 1);
                            }
                            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                                for (idx, (_, sym)) in scored.iter().enumerate() {
                                    let is_sel = idx == state.selected;
                                    let resp = ui.selectable_label(
                                        is_sel,
                                        format!("[{}] {}  (line {})", sym.kind, sym.name, sym.line_1based),
                                    );
                                    if resp.clicked() || (enter && is_sel) {
                                        action = OverlayAction::GotoLine(sym.line_1based);
                                        state.mode = PaletteMode::Closed;
                                    }
                                }
                            });
                        }
                        _ => {}
                    }
                });
        }
        PaletteMode::KeyBindings => {
            // If capturing a new keybinding, listen for the next non-modifier key press
            if let Some(target_id) = state.capturing_binding_id.clone() {
                let events = ctx.input(|i| i.events.clone());
                for ev in events {
                    if let egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = ev
                    {
                        if key == Key::Escape && !modifiers.ctrl && !modifiers.alt && !modifiers.shift {
                            state.capturing_binding_id = None;
                            break;
                        }
                        let combo = KeyCombo::new(modifiers.ctrl, modifiers.shift, modifiers.alt, key);
                        keybindings.set_binding(&target_id, Some(combo));
                        state.capturing_binding_id = None;
                        break;
                    }
                }
            }

            egui::Window::new("Keyboard Shortcuts & Key Bindings (F1 / Ctrl+K, Ctrl+S)")
                .collapsible(false)
                .resizable(true)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .default_size(Vec2::new(680.0, 480.0))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let search = ui.add(
                            egui::TextEdit::singleline(&mut state.query)
                                .hint_text("Filter by command, category, or shortcut...")
                                .desired_width(360.0),
                        );
                        if state.request_focus {
                            search.request_focus();
                            state.request_focus = false;
                        }
                        if ui.button("Reset All Defaults").clicked() {
                            keybindings.reset_all();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Close").clicked() {
                                state.capturing_binding_id = None;
                                state.mode = PaletteMode::Closed;
                            }
                        });
                    });

                    if let Some(ref cid) = state.capturing_binding_id {
                        ui.label(
                            RichText::new(format!(
                                "Press any key combination to bind '{cid}' (Esc to cancel)..."
                            ))
                            .strong()
                            .color(theme.accent),
                        );
                    } else {
                        ui.label(
                            RichText::new("Chords: Ctrl+K then B Sidebar | D Skip Next | U/L/P/I Case | T Theme | M Minimap | W/E Whitespace/EOL | 0 Unfold | K/Backspace Del")
                                .small()
                                .color(theme.text_muted),
                        );
                    }
                    ui.separator();

                    let q = state.query.trim().to_lowercase();
                    let defs_snapshot = keybindings.defs.clone();
                    egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                        egui::Grid::new("kb_grid").striped(true).num_columns(4).show(ui, |ui| {
                            ui.strong("Category");
                            ui.strong("Command");
                            ui.strong("Shortcut");
                            ui.strong("Actions");
                            ui.end_row();

                            for def in &defs_snapshot {
                                let sc = keybindings.shortcut_label(def.id);
                                if !q.is_empty()
                                    && !def.label.to_lowercase().contains(&q)
                                    && !def.category.to_lowercase().contains(&q)
                                    && !sc.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                ui.label(RichText::new(def.category).small().color(theme.text_muted));
                                ui.label(def.label);
                                let sc_text = if sc.is_empty() { "—" } else { &sc };
                                ui.label(RichText::new(sc_text).monospace().color(theme.accent));
                                ui.horizontal(|ui| {
                                    let is_cap = state.capturing_binding_id.as_deref() == Some(def.id);
                                    if ui.small_button(if is_cap { "Listening..." } else { "Rebind" }).clicked() {
                                        state.capturing_binding_id = Some(def.id.to_string());
                                    }
                                    if keybindings.combo_for(def.id).is_some() && ui.small_button("Clear").clicked() {
                                        keybindings.set_binding(def.id, None);
                                    }
                                });
                                ui.end_row();
                            }
                        });
                    });
                });
        }
        PaletteMode::MacroRunN => {
            egui::Window::new("Run Macro Multiple Times")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Repeat count:");
                        ui.add(egui::DragValue::new(&mut state.macro_repeat_count).range(1..=10000));
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Run N Times").clicked() {
                            action = OverlayAction::RunMacroTimes(state.macro_repeat_count.max(1));
                            state.mode = PaletteMode::Closed;
                        }
                        if ui.button("Run Until End of File").clicked() {
                            action = OverlayAction::RunMacroToEof;
                            state.mode = PaletteMode::Closed;
                        }
                        if ui.button("Cancel").clicked() {
                            state.mode = PaletteMode::Closed;
                        }
                    });
                });
        }
        PaletteMode::SaveNamedMacro => {
            egui::Window::new("Save Macro")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Macro Name:");
                        ui.add(egui::TextEdit::singleline(&mut state.macro_name_input).desired_width(220.0));
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() && !state.macro_name_input.trim().is_empty() {
                            action = OverlayAction::SaveNamedMacro(state.macro_name_input.trim().to_string());
                            state.mode = PaletteMode::Closed;
                        }
                        if ui.button("Cancel").clicked() {
                            state.mode = PaletteMode::Closed;
                        }
                    });
                });
        }
        PaletteMode::ColumnEditor => {
            egui::Window::new("Column Editor (Alt+C)")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut state.column_cfg.is_number_mode, false, "Text to Insert");
                        ui.radio_value(&mut state.column_cfg.is_number_mode, true, "Number to Insert");
                    });
                    ui.separator();
                    if !state.column_cfg.is_number_mode {
                        ui.horizontal(|ui| {
                            ui.label("Text:");
                            ui.text_edit_singleline(&mut state.column_cfg.text);
                        });
                    } else {
                        egui::Grid::new("col_num_grid").show(ui, |ui| {
                            ui.label("Initial number:");
                            ui.add(egui::DragValue::new(&mut state.column_cfg.initial));
                            ui.end_row();
                            ui.label("Increase by:");
                            ui.add(egui::DragValue::new(&mut state.column_cfg.increase_by));
                            ui.end_row();
                            ui.label("Repeat:");
                            ui.add(egui::DragValue::new(&mut state.column_cfg.repeat).range(1..=100));
                            ui.end_row();
                            ui.label("Format:");
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut state.column_cfg.base, NumberBase::Dec, "Dec");
                                ui.radio_value(&mut state.column_cfg.base, NumberBase::Hex, "Hex");
                                ui.radio_value(&mut state.column_cfg.base, NumberBase::Oct, "Oct");
                                ui.radio_value(&mut state.column_cfg.base, NumberBase::Bin, "Bin");
                            });
                            ui.end_row();
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut state.column_cfg.leading_zeros, "Leading zeros, width:");
                            ui.add(egui::DragValue::new(&mut state.column_cfg.pad_width).range(1..=16));
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label("Lines if single caret:");
                        ui.add(egui::DragValue::new(&mut state.column_cfg.lines_if_single_caret).range(1..=10000));
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Apply").clicked() {
                            action = OverlayAction::ApplyColumnEditor(state.column_cfg.clone());
                            state.mode = PaletteMode::Closed;
                        }
                        if ui.button("Cancel").clicked() {
                            state.mode = PaletteMode::Closed;
                        }
                    });
                });
        }
        PaletteMode::SummaryStats => {
            egui::Window::new("Document Summary")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    if let Some(ref info) = state.summary_info {
                        egui::Grid::new("summary_grid").striped(true).show(ui, |ui| {
                            ui.strong("Document:"); ui.label(&info.title); ui.end_row();
                            ui.strong("Storage Backend:"); ui.label(&info.backend); ui.end_row();
                            ui.strong("Lines:"); ui.label(format!("{}", info.lines)); ui.end_row();
                            ui.strong("Words:"); ui.label(if info.words == 0 && info.bytes > 32 * 1024 * 1024 { "N/A (Mmap >32MB, select text for word count)".into() } else { format!("{}", info.words) }); ui.end_row();
                            ui.strong("Characters:"); ui.label(format!("{}", info.chars)); ui.end_row();
                            ui.strong("Bytes:"); ui.label(format!("{}", info.bytes)); ui.end_row();
                            ui.strong("Encoding / EOL:"); ui.label(format!("{} / {}", info.encoding, info.eol)); ui.end_row();
                        });
                    }
                    ui.add_space(8.0);
                    if ui.button("Close").clicked() {
                        state.mode = PaletteMode::Closed;
                    }
                });
        }
        PaletteMode::HashInspector => {
            egui::Window::new("Hash / Digest Inspector")
                .collapsible(false)
                .resizable(true)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .show(ctx, |ui| {
                    if let Some(ref h) = state.hash_result {
                        ui.label(format!("Bytes hashed: {}", h.byte_len));
                        ui.separator();
                        for (name, val) in [("MD5", &h.md5), ("SHA-1", &h.sha1), ("SHA-256", &h.sha256)] {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("{name}:")).strong());
                                let mut copy = val.clone();
                                ui.add(egui::TextEdit::singleline(&mut copy).desired_width(420.0));
                                if ui.button("Copy").clicked() {
                                    if let Ok(mut cb) = arboard::Clipboard::new() {
                                        let _ = cb.set_text(val.clone());
                                    }
                                }
                            });
                        }
                    }
                    ui.add_space(6.0);
                    if ui.button("Close").clicked() {
                        state.mode = PaletteMode::Closed;
                    }
                });
        }
        PaletteMode::AsciiPanel => {
            egui::Window::new("Character / ASCII Panel")
                .collapsible(false)
                .resizable(true)
                .default_size(Vec2::new(420.0, 360.0))
                .show(ctx, |ui| {
                    ui.label(RichText::new("Click any character to insert at carets").small().color(theme.text_muted));
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        egui::Grid::new("ascii_grid").striped(true).show(ui, |ui| {
                            ui.strong("Dec");
                            ui.strong("Hex");
                            ui.strong("Char");
                            ui.strong("Dec");
                            ui.strong("Hex");
                            ui.strong("Char");
                            ui.end_row();
                            for row in 32u8..80u8 {
                                for col in [row, row + 48] {
                                    if col <= 126 {
                                        let ch = col as char;
                                        ui.label(format!("{col}"));
                                        ui.label(format!("0x{col:02X}"));
                                        if ui.button(format!(" {ch} ")).clicked() {
                                            action = OverlayAction::InsertText(ch.to_string());
                                        }
                                    }
                                }
                                ui.end_row();
                            }
                        });
                    });
                    if ui.button("Close").clicked() {
                        state.mode = PaletteMode::Closed;
                    }
                });
        }
        PaletteMode::ClipboardRing => {
            egui::Window::new("Clipboard History Ring (Up/Down + Enter)")
                .collapsible(false)
                .resizable(true)
                .default_size(Vec2::new(460.0, 290.0))
                .show(ctx, |ui| {
                    if clipboard_ring.is_empty() {
                        ui.label("No local clipboard history yet.");
                    } else {
                        let rev_items: Vec<&String> = clipboard_ring.iter().rev().collect();
                        if ui.input(|i| i.key_pressed(Key::ArrowDown)) && state.selected + 1 < rev_items.len() {
                            state.selected += 1;
                        }
                        if ui.input(|i| i.key_pressed(Key::ArrowUp)) && state.selected > 0 {
                            state.selected -= 1;
                        }
                        state.selected = state.selected.min(rev_items.len().saturating_sub(1));
                        let enter = ui.input(|i| i.key_pressed(Key::Enter));

                        egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                            for (idx, item) in rev_items.iter().enumerate() {
                                let preview: String = item.replace('\n', "⏎ ").chars().take(72).collect();
                                let is_sel = idx == state.selected;
                                if ui.selectable_label(is_sel, RichText::new(preview).monospace()).clicked()
                                    || (enter && is_sel)
                                {
                                    action = OverlayAction::InsertText((*item).clone());
                                    state.mode = PaletteMode::Closed;
                                }
                            }
                        });
                    }
                    if ui.button("Close").clicked() {
                        state.mode = PaletteMode::Closed;
                    }
                });
        }
        PaletteMode::Closed => {}
    }

    action
}

pub fn format_column_number(val: i64, cfg: &ColumnEditorConfig) -> String {
    let raw = match cfg.base {
        NumberBase::Dec => format!("{val}"),
        NumberBase::Hex => format!("{val:X}"),
        NumberBase::Oct => format!("{val:o}"),
        NumberBase::Bin => format!("{val:b}"),
    };
    if cfg.leading_zeros && raw.len() < cfg.pad_width {
        if let Some(rest) = raw.strip_prefix('-') {
            format!("-{:0>width$}", rest, width = cfg.pad_width.saturating_sub(1))
        } else {
            format!("{raw:0>width$}", width = cfg.pad_width)
        }
    } else {
        raw
    }
}

pub fn show_diff_view(
    ui: &mut egui::Ui,
    diff: &mut LocalDiffView,
    theme: &UiTheme,
    close_requested: &mut bool,
) {
    let avail = ui.available_rect_before_wrap();
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        *close_requested = true;
    }
    let next_hunk_key = ui.input(|i| (i.key_pressed(Key::F7) && !i.modifiers.shift) || i.key_pressed(Key::ArrowDown));
    let prev_hunk_key = ui.input(|i| (i.key_pressed(Key::F7) && i.modifiers.shift) || i.key_pressed(Key::ArrowUp));

    egui::Frame::new().fill(theme.editor_bg).show(ui, |ui| {
        ui.set_min_size(avail.size());
        ui.horizontal(|ui| {
            ui.strong(format!("Compare: {}  ↔  {}", diff.left_title, diff.right_title));
            ui.separator();
            ui.label(RichText::new(format!("{} hunks", diff.hunk_rows.len())).small().color(theme.accent));
            if ui.button("Prev Hunk (Shift+F7)").clicked() || prev_hunk_key {
                if let Some(r) = diff.prev_hunk() {
                    diff.scroll_row = r.saturating_sub(4) as f32;
                }
            }
            if ui.button("Next Hunk (F7)").clicked() || next_hunk_key {
                if let Some(r) = diff.next_hunk() {
                    diff.scroll_row = r.saturating_sub(4) as f32;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Close Diff (Esc)").clicked() {
                    *close_requested = true;
                }
            });
        });
        ui.separator();

        let rect = ui.available_rect_before_wrap();
        let _ = ui.allocate_rect(rect, egui::Sense::hover());
        let line_h = 20.0;
        let max_row = diff.rows.len().saturating_sub(1) as f32;
        if rect.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or(egui::Pos2::new(-1.0, -1.0))) {
            let dy = ui.input(|i| i.smooth_scroll_delta.y);
            if dy != 0.0 {
                diff.scroll_row = (diff.scroll_row - dy / line_h).clamp(0.0, max_row);
            }
        }

        let painter = ui.painter_at(rect);
        let half_w = rect.width() * 0.5;
        let start = (diff.scroll_row.floor() as usize).min(diff.rows.len());
        let count = ((rect.height() / line_h).ceil() as usize) + 1;
        let end = (start + count).min(diff.rows.len());
        let font = egui::FontId::monospace(13.0);

        for (offset, row) in diff.rows[start..end].iter().enumerate() {
            let y = rect.min.y + offset as f32 * line_h;
            let left_rect = egui::Rect::from_min_size(egui::Pos2::new(rect.min.x, y), egui::Vec2::new(half_w - 1.0, line_h));
            let right_rect = egui::Rect::from_min_size(egui::Pos2::new(rect.min.x + half_w + 1.0, y), egui::Vec2::new(half_w - 1.0, line_h));

            let (l_bg, r_bg) = match row.kind {
                DiffRowKind::Equal => (theme.editor_bg, theme.editor_bg),
                DiffRowKind::Removed => (Color32::from_rgba_unmultiplied(190, 55, 55, 55), theme.gutter_bg),
                DiffRowKind::Added => (theme.gutter_bg, Color32::from_rgba_unmultiplied(55, 165, 80, 55)),
                DiffRowKind::Modified => (
                    Color32::from_rgba_unmultiplied(190, 120, 40, 55),
                    Color32::from_rgba_unmultiplied(55, 165, 80, 55),
                ),
            };
            painter.rect_filled(left_rect, 0.0, l_bg);
            painter.rect_filled(right_rect, 0.0, r_bg);

            let l_num = row.left_line.map(|n| format!("{n:>4} ")).unwrap_or_else(|| "     ".into());
            let r_num = row.right_line.map(|n| format!("{n:>4} ")).unwrap_or_else(|| "     ".into());
            painter.text(
                egui::Pos2::new(left_rect.min.x + 6.0, left_rect.center().y),
                egui::Align2::LEFT_CENTER,
                format!("{l_num}{}", row.left_text),
                font.clone(),
                theme.text_primary,
            );
            painter.text(
                egui::Pos2::new(right_rect.min.x + 6.0, right_rect.center().y),
                egui::Align2::LEFT_CENTER,
                format!("{r_num}{}", row.right_text),
                font.clone(),
                theme.text_primary,
            );
        }
        painter.line_segment(
            [egui::Pos2::new(rect.min.x + half_w, rect.min.y), egui::Pos2::new(rect.min.x + half_w, rect.max.y)],
            Stroke::new(1.0, theme.border),
        );
    });
}
