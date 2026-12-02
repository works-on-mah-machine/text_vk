use crate::buffer::history::MacroAction;
use crate::buffer::selection::{
    find_matching_bracket, line_content_end, word_range_at, MoveKind, Region, SelectionSet,
};
use crate::buffer::Document;
use crate::search::{find_matches_in_char_range, SearchOptions};
use crate::syntax::{DocumentSyntaxCache, StyledSpan, SyntaxEngine};
use crate::tools::format_hex_line;
use crate::ui::theme::{UiTheme, STYLE_TOKEN_COLORS};
use eframe::egui::text::LayoutJob;
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontFamily, FontId, Galley, Key, PointerButton, Pos2, Rect,
    Sense, Stroke, TextFormat, Vec2,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct EditorDisplaySettings {
    pub font_size: f32,
    pub show_minimap: bool,
    pub show_whitespace: bool,
    pub show_eol: bool,
    pub show_indent_guides: bool,
    pub show_line_numbers: bool,
}

impl Default for EditorDisplaySettings {
    fn default() -> Self {
        Self {
            font_size: 14.0,
            show_minimap: true,
            show_whitespace: false,
            show_eol: false,
            show_indent_guides: true,
            show_line_numbers: true,
        }
    }
}

#[derive(Default)]
pub struct LineGalleyCache {
    entries: HashMap<(u64, u64, usize, usize, usize, usize, u32, String), Arc<Galley>>,
}

impl LineGalleyCache {
    pub fn clear_if_oversized(&mut self) {
        if self.entries.len() > 2500 {
            self.entries.clear();
        }
    }
}

#[derive(Debug, Default)]
pub struct EditorInteractionState {
    pub drag_anchor_char: Option<usize>,
    pub column_anchor: Option<(usize, usize)>,
    pub dragging_minimap: bool,
    pub autocomplete_items: Vec<String>,
    pub autocomplete_selected: usize,
    pub autocomplete_open: bool,
}

pub enum EditorViewEvent {
    None,
    Changed,
    RequestAutocomplete,
}

/// O(folds) virtual line mapping (zero allocation even on multi-GB files).
pub struct VisibleLineMap {
    total_lines: usize,
    hidden_ranges: Vec<(usize, usize)>, // sorted, non-overlapping (first_hidden, last_hidden inclusive)
    total_visible: usize,
}

impl VisibleLineMap {
    pub fn from_doc(doc: &Document) -> Self {
        let total_lines = doc.rope.len_lines().max(1);
        if doc.folded_lines.is_empty() {
            return Self {
                total_lines,
                hidden_ranges: Vec::new(),
                total_visible: total_lines,
            };
        }
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for &start in &doc.folded_lines {
            if let Some(end_l) = doc.fold_end_line(start) {
                let hs = start + 1;
                let he = end_l.min(total_lines.saturating_sub(1));
                if hs <= he {
                    if let Some(last) = ranges.last_mut() {
                        if hs <= last.1 + 1 {
                            last.1 = last.1.max(he);
                            continue;
                        }
                    }
                    ranges.push((hs, he));
                }
            }
        }
        let hidden_count: usize = ranges.iter().map(|(a, b)| b - a + 1).sum();
        Self {
            total_lines,
            hidden_ranges: ranges,
            total_visible: total_lines.saturating_sub(hidden_count).max(1),
        }
    }

    pub fn visible_count(&self) -> usize {
        self.total_visible
    }

    pub fn vis_to_doc(&self, vis_row: usize) -> usize {
        if self.hidden_ranges.is_empty() {
            return vis_row.min(self.total_lines.saturating_sub(1));
        }
        let mut doc_line = vis_row;
        for &(hs, he) in &self.hidden_ranges {
            if doc_line >= hs {
                doc_line += he - hs + 1;
            } else {
                break;
            }
        }
        doc_line.min(self.total_lines.saturating_sub(1))
    }

    pub fn doc_to_vis(&self, doc_line: usize) -> usize {
        if self.hidden_ranges.is_empty() {
            return doc_line.min(self.total_lines.saturating_sub(1));
        }
        let mut hidden_before = 0usize;
        for &(hs, he) in &self.hidden_ranges {
            if doc_line > he {
                hidden_before += he - hs + 1;
            } else if doc_line >= hs {
                hidden_before += doc_line - hs + 1;
                break;
            } else {
                break;
            }
        }
        doc_line.saturating_sub(hidden_before)
    }
}

#[derive(Debug, Clone)]
struct RenderedSegmentRow {
    doc_line: usize,
    seg_start_col: usize,
    seg_end_col: usize,
    seg_origin_x: f32,
    y_min: f32,
    y_max: f32,
}

pub fn show_editor_canvas(
    ui: &mut egui::Ui,
    doc: &mut Document,
    syntax_engine: &SyntaxEngine,
    syntax_cache: &mut DocumentSyntaxCache,
    galley_cache: &mut LineGalleyCache,
    interaction: &mut EditorInteractionState,
    search_opts: Option<&SearchOptions>,
    settings: &EditorDisplaySettings,
    theme: &UiTheme,
    is_focused_pane: bool,
    focus_clicked: &mut bool,
) -> EditorViewEvent {
    galley_cache.clear_if_oversized();
    let event = EditorViewEvent::None;

    let avail = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(avail, Sense::click_and_drag());
    let rect = response.rect;
    let canvas_hovered = response.hovered();

    if response.clicked() || response.drag_started() {
        *focus_clicked = true;
    }

    let font_id = FontId::new(settings.font_size, FontFamily::Monospace);
    let char_width = (ui
        .fonts_mut(|f| f.layout_no_wrap("MMMMMMMMMM".into(), font_id.clone(), Color32::WHITE).size().x)
        / 10.0)
        .max(5.0);
    let line_height = (settings.font_size * 1.45).round().max(14.0);

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, theme.editor_bg);

    if doc.hex_mode {
        draw_hex_view(
            ui,
            &painter,
            rect,
            doc,
            &font_id,
            line_height,
            theme,
            canvas_hovered,
        );
        return event;
    }

    let total_lines = doc.rope.len_lines().max(1);
    let digits = total_lines.to_string().len().max(3);
    let gutter_width = if settings.show_line_numbers {
        (digits as f32 * char_width) + 34.0
    } else {
        22.0
    };
    let minimap_width = if settings.show_minimap && rect.width() > 360.0 {
        86.0
    } else {
        0.0
    };

    let gutter_rect = Rect::from_min_max(
        rect.min,
        Pos2::new(rect.min.x + gutter_width, rect.max.y),
    );
    let minimap_rect = Rect::from_min_max(
        Pos2::new(rect.max.x - minimap_width, rect.min.y),
        rect.max,
    );
    let text_rect = Rect::from_min_max(
        Pos2::new(gutter_rect.max.x, rect.min.y),
        Pos2::new(minimap_rect.min.x, rect.max.y),
    );

    painter.rect_filled(gutter_rect, 0.0, theme.gutter_bg);
    painter.line_segment(
        [
            Pos2::new(gutter_rect.max.x, rect.min.y),
            Pos2::new(gutter_rect.max.x, rect.max.y),
        ],
        Stroke::new(1.0, theme.border),
    );

    let vis_map = VisibleLineMap::from_doc(doc);
    let visible_count = vis_map.visible_count();
    let max_scroll_row = (visible_count.saturating_sub(1)) as f32;
    doc.scroll_line = doc.scroll_line.clamp(0.0, max_scroll_row);

    if canvas_hovered {
        let scroll_delta = ui.input(|i| i.smooth_scroll_delta);
        if scroll_delta.y != 0.0 {
            doc.scroll_line =
                (doc.scroll_line - scroll_delta.y / line_height).clamp(0.0, max_scroll_row);
        }
        if !doc.word_wrap && scroll_delta.x != 0.0 {
            doc.scroll_x = (doc.scroll_x - scroll_delta.x).max(0.0);
        }
    }
    if doc.word_wrap {
        doc.scroll_x = 0.0;
    }

    let rows_on_screen = ((text_rect.height() / line_height).ceil() as usize) + 2;
    let first_vis_row = (doc.scroll_line.floor() as usize).min(visible_count.saturating_sub(1));
    let last_vis_row = (first_vis_row + rows_on_screen).min(visible_count);

    let first_doc_line = vis_map.vis_to_doc(first_vis_row);
    let last_doc_line = (vis_map.vis_to_doc(last_vis_row.saturating_sub(1)) + 1).min(total_lines);

    let highlighted = syntax_cache.highlight_range(
        doc,
        syntax_engine,
        first_doc_line,
        last_doc_line,
        theme.text_primary,
    );

    let vis_char_start = doc.rope.line_to_char(first_doc_line);
    let vis_char_end = if last_doc_line < total_lines {
        doc.rope.line_to_char(last_doc_line)
    } else {
        doc.rope.len_chars()
    };
    let search_matches: Vec<(usize, usize)> = if let Some(opts) = search_opts {
        if !opts.query.is_empty() {
            find_matches_in_char_range(doc, opts, vis_char_start, vis_char_end, 1000)
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };

    let primary = doc.selection.primary_region();
    let (active_line, _) = doc.caret_line_col();
    let matching_bracket = find_matching_bracket(&doc.rope, primary.head);
    let fold_starts = compute_fold_starts_in_range(doc, first_doc_line, last_doc_line);

    let text_painter = painter.with_clip_rect(text_rect);
    let gutter_painter = painter.with_clip_rect(gutter_rect);
    let scroll_subpixel_y = (doc.scroll_line - doc.scroll_line.floor()) * line_height;
    let pad_left = 8.0;
    let wrap_cols = ((text_rect.width() - pad_left - 16.0) / char_width)
        .floor()
        .max(16.0) as usize;

    let mut cur_y = text_rect.min.y - scroll_subpixel_y;
    let mut rendered_rows: Vec<RenderedSegmentRow> = Vec::with_capacity(rows_on_screen + 16);

    for vis_row in first_vis_row..last_vis_row {
        if cur_y > text_rect.max.y {
            break;
        }
        let doc_line = vis_map.vis_to_doc(vis_row);
        let ls = doc.rope.line_to_char(doc_line);
        let le = line_content_end(&doc.rope, doc_line);
        let line_len = le - ls;

        let (line_str, line_slice_base, seg_origin_x, segments): (String, usize, f32, Vec<(usize, usize)>) = if doc.word_wrap {
            let wrap_budget = (rows_on_screen * wrap_cols.max(16) + wrap_cols * 4)
                .clamp(4096, 32_768);
            let slice_len = line_len.min(wrap_budget);
            let s = doc.rope.slice_string(ls, ls + slice_len);
            let segs = wrap_line_segments(&s, wrap_cols, doc.tab_size);
            (s, 0, 0.0, segs)
        } else if line_len > 4096 {
            let approx_vis_cols = ((text_rect.width() / char_width).ceil() as usize) + 64;
            let h_start = if doc.scroll_x > 0.0 {
                ((doc.scroll_x / char_width).floor() as usize)
                    .saturating_sub(16)
                    .min(line_len)
            } else {
                0
            };
            let h_end = (h_start + approx_vis_cols.max(256)).min(line_len);
            let s = doc.rope.slice_string(ls + h_start, ls + h_end);
            (s, h_start, (h_start as f32) * char_width, vec![(h_start, h_end)])
        } else {
            let s = doc.rope.slice_string(ls, le);
            (s, 0, 0.0, vec![(0, line_len)])
        };

        let spans_opt = highlighted.get(&doc_line);

        for (seg_idx, (seg_start, seg_end)) in segments.iter().copied().enumerate() {
            if cur_y > text_rect.max.y {
                break;
            }
            let y = cur_y;
            let row_rect = Rect::from_min_size(
                Pos2::new(text_rect.min.x, y),
                Vec2::new(text_rect.width(), line_height),
            );
            rendered_rows.push(RenderedSegmentRow {
                doc_line,
                seg_start_col: seg_start,
                seg_end_col: seg_end,
                seg_origin_x,
                y_min: y,
                y_max: y + line_height,
            });

            // Active line highlight with subtle left gutter accent indicator
            if doc_line == active_line {
                text_painter.rect_filled(row_rect, 0.0, theme.active_line_bg);
                gutter_painter.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(gutter_rect.min.x, y),
                        Vec2::new(gutter_rect.width(), line_height),
                    ),
                    0.0,
                    theme.active_line_bg,
                );
                if is_focused_pane && seg_idx == 0 {
                    gutter_painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(gutter_rect.min.x, y + 1.0),
                            Vec2::new(2.5, (line_height - 2.0).max(2.0)),
                        ),
                        1.0,
                        theme.accent,
                    );
                }
            }

            // Gutter only on first visual row of logical line
            if seg_idx == 0 {
                if doc.bookmarks.contains(&doc_line) {
                    gutter_painter.circle_filled(
                        Pos2::new(gutter_rect.min.x + 8.0, y + line_height * 0.5),
                        3.5,
                        theme.bookmark_color,
                    );
                }
                if settings.show_line_numbers {
                    let num_color = if doc_line == active_line {
                        theme.text_primary
                    } else {
                        theme.text_muted
                    };
                    gutter_painter.text(
                        Pos2::new(gutter_rect.max.x - 16.0, y + line_height * 0.5),
                        Align2::RIGHT_CENTER,
                        format!("{}", doc_line + 1),
                        font_id.clone(),
                        num_color,
                    );
                }
                if doc.folded_lines.contains(&doc_line) {
                    gutter_painter.text(
                        Pos2::new(gutter_rect.max.x - 7.0, y + line_height * 0.5),
                        Align2::CENTER_CENTER,
                        "▸",
                        FontId::proportional(11.0),
                        theme.accent,
                    );
                } else if fold_starts.contains(&doc_line) {
                    gutter_painter.text(
                        Pos2::new(gutter_rect.max.x - 7.0, y + line_height * 0.5),
                        Align2::CENTER_CENTER,
                        "▾",
                        FontId::proportional(11.0),
                        theme.text_muted,
                    );
                }
            }

            let rel_seg_start = seg_start.saturating_sub(line_slice_base);
            let rel_seg_end = seg_end.saturating_sub(line_slice_base);
            let seg_str = slice_chars(&line_str, rel_seg_start, rel_seg_end);
            let seg_len = seg_end - seg_start;
            let tab_cols = compute_char_x_offsets(&seg_str, doc.tab_size, char_width);
            let row_base_x = text_rect.min.x + pad_left - doc.scroll_x + seg_origin_x;

            // Selections overlapping this segment
            let seg_char_start = ls + seg_start;
            let seg_char_end = ls + seg_end;
            let full_line_end = if doc_line + 1 < total_lines {
                doc.rope.line_to_char(doc_line + 1)
            } else {
                doc.rope.len_chars()
            };
            let is_last_seg = seg_idx + 1 == segments.len();

            for reg in &doc.selection.regions {
                if reg.is_empty() {
                    continue;
                }
                let rs = reg.start();
                let re = reg.end();
                if re <= seg_char_start || rs > seg_char_end {
                    continue;
                }
                if rs == seg_char_end && !(is_last_seg && re > le) {
                    continue;
                }
                let c0 = rs.saturating_sub(seg_char_start).min(seg_len);
                let c1 = re.saturating_sub(seg_char_start).min(seg_len);
                let x0 = row_base_x + tab_cols[c0];
                let mut x1 = row_base_x + tab_cols[c1];
                if is_last_seg && re > le && rs < full_line_end {
                    x1 += char_width * 0.6;
                }
                if x1 > x0 {
                    text_painter.rect_filled(
                        Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, y + line_height)),
                        2.5,
                        theme.selection_bg,
                    );
                }
            }

            // Search matches
            for &(ms, me) in &search_matches {
                if me <= seg_char_start || ms >= seg_char_end {
                    continue;
                }
                let c0 = ms.saturating_sub(seg_char_start).min(seg_len);
                let c1 = me.saturating_sub(seg_char_start).min(seg_len);
                let x0 = row_base_x + tab_cols[c0];
                let x1 = row_base_x + tab_cols[c1];
                text_painter.rect_filled(
                    Rect::from_min_max(Pos2::new(x0, y + 1.0), Pos2::new(x1, y + line_height - 1.0)),
                    2.0,
                    theme.search_match_bg,
                );
            }

            // Style Tokens 1..5
            if !doc.style_tokens.is_empty() && !seg_str.is_empty() {
                for tok in &doc.style_tokens {
                    let hay = if tok.case_sensitive {
                        seg_str.clone()
                    } else {
                        seg_str.to_lowercase()
                    };
                    let needle = if tok.case_sensitive {
                        tok.term.clone()
                    } else {
                        tok.term.to_lowercase()
                    };
                    if needle.is_empty() {
                        continue;
                    }
                    let mut b = 0;
                    while let Some(rel) = hay[b..].find(&needle) {
                        let bs = b + rel;
                        let be = bs + needle.len();
                        let c0 = hay[..bs].chars().count().min(seg_len);
                        let c1 = hay[..be].chars().count().min(seg_len);
                        let x0 = row_base_x + tab_cols[c0];
                        let x1 = row_base_x + tab_cols[c1];
                        text_painter.rect_filled(
                            Rect::from_min_max(Pos2::new(x0, y + 1.0), Pos2::new(x1, y + line_height - 1.0)),
                            2.0,
                            STYLE_TOKEN_COLORS[tok.style_idx % 5],
                        );
                        b = bs + needle.len().max(1);
                    }
                }
            }

            // Matching bracket highlight
            if let Some(mb) = matching_bracket {
                if mb >= seg_char_start && mb < seg_char_end {
                    let col = mb - seg_char_start;
                    let x0 = row_base_x + tab_cols[col];
                    let x1 = row_base_x + tab_cols[(col + 1).min(seg_len)];
                    text_painter.rect_filled(
                        Rect::from_min_max(Pos2::new(x0, y + 1.0), Pos2::new(x1, y + line_height - 1.0)),
                        2.0,
                        theme.bracket_match_bg,
                    );
                }
            }

            // Indent guides on first segment
            if seg_idx == 0 && line_slice_base == 0 && settings.show_indent_guides {
                let leading_cols = leading_visual_columns(&line_str, doc.tab_size);
                let mut step = doc.tab_size;
                while step < leading_cols {
                    let gx = text_rect.min.x + pad_left - doc.scroll_x + (step as f32) * char_width;
                    text_painter.line_segment(
                        [Pos2::new(gx, y), Pos2::new(gx, y + line_height)],
                        Stroke::new(1.0, theme.indent_guide),
                    );
                    step += doc.tab_size;
                }
            }

            // Galley (cached per doc/version/line/seg/start/end/font/theme)
            let cache_key = (
                doc.id,
                doc.edit_version,
                doc_line,
                seg_idx,
                seg_start,
                seg_end,
                settings.font_size.to_bits(),
                syntax_engine.active_theme_name.clone(),
            );
            let galley = if let Some(g) = galley_cache.entries.get(&cache_key) {
                g.clone()
            } else {
                let seg_spans = slice_spans_range(spans_opt, seg_start, seg_end);
                let job = build_line_layout_job(
                    &seg_str,
                    seg_spans.as_ref(),
                    doc.tab_size,
                    &font_id,
                    theme.text_primary,
                );
                let g = ui.fonts_mut(|f| f.layout_job(job));
                galley_cache.entries.insert(cache_key, g.clone());
                g
            };

            let text_pos = Pos2::new(
                row_base_x,
                y + (line_height - galley.size().y) * 0.5,
            );
            text_painter.galley(text_pos, galley, theme.text_primary);

            if settings.show_whitespace {
                for (ci, ch) in seg_str.chars().enumerate() {
                    if ch == ' ' {
                        let wx = row_base_x + tab_cols[ci] + char_width * 0.5;
                        text_painter.circle_filled(
                            Pos2::new(wx, y + line_height * 0.5),
                            1.2,
                            theme.whitespace_fg,
                        );
                    } else if ch == '\t' {
                        let wx = row_base_x + tab_cols[ci] + 2.0;
                        text_painter.text(
                            Pos2::new(wx, y + line_height * 0.5),
                            Align2::LEFT_CENTER,
                            "→",
                            font_id.clone(),
                            theme.whitespace_fg,
                        );
                    }
                }
            }
            if is_last_seg && settings.show_eol && doc_line + 1 < total_lines {
                let ex = row_base_x + tab_cols[seg_len] + 4.0;
                text_painter.text(
                    Pos2::new(ex, y + line_height * 0.5),
                    Align2::LEFT_CENTER,
                    doc.eol.label(),
                    FontId::monospace((settings.font_size * 0.72).max(9.0)),
                    theme.whitespace_fg,
                );
            }

            if is_last_seg && doc.folded_lines.contains(&doc_line) {
                let ex = row_base_x + tab_cols[seg_len] + 8.0;
                let badge = Rect::from_min_size(Pos2::new(ex, y + 2.0), Vec2::new(34.0, line_height - 4.0));
                text_painter.rect_filled(badge, 3.0, theme.tab_inactive_bg);
                text_painter.rect_stroke(badge, 3.0, Stroke::new(1.0, theme.border), egui::StrokeKind::Inside);
                text_painter.text(
                    badge.center(),
                    Align2::CENTER_CENTER,
                    "...",
                    font_id.clone(),
                    theme.accent,
                );
            }

            // Carets
            if is_focused_pane {
                let blink_on = ((ui.input(|i| i.time) * 2.0) as u64) % 2 == 0;
                if blink_on {
                    for reg in &doc.selection.regions {
                        let in_seg = if is_last_seg {
                            reg.head >= seg_char_start && reg.head <= seg_char_end
                        } else {
                            reg.head >= seg_char_start && reg.head < seg_char_end
                        };
                        if in_seg {
                            let col = reg.head - seg_char_start;
                            let cx = row_base_x + tab_cols[col];
                            text_painter.line_segment(
                                [Pos2::new(cx, y + 1.0), Pos2::new(cx, y + line_height - 1.0)],
                                Stroke::new(2.0, theme.caret),
                            );
                        }
                    }
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(450));
            }

            cur_y += line_height;
        }
    }

    if minimap_width > 0.0 {
        draw_minimap(
            ui,
            &painter,
            minimap_rect,
            doc,
            &vis_map,
            first_vis_row,
            rows_on_screen,
            interaction,
            theme,
            canvas_hovered,
        );
    }

    // Gutter click (bookmarks & folds)
    if canvas_hovered {
        if let Some(pointer_pos) = ui.input(|i| i.pointer.interact_pos()) {
            if gutter_rect.contains(pointer_pos) && ui.input(|i| i.pointer.primary_clicked()) {
                if let Some(row) = rendered_rows
                    .iter()
                    .find(|r| pointer_pos.y >= r.y_min && pointer_pos.y < r.y_max)
                {
                    if pointer_pos.x >= gutter_rect.max.x - 16.0 {
                        doc.toggle_fold_at(row.doc_line);
                    } else {
                        doc.toggle_bookmark(row.doc_line);
                    }
                }
            }
        }
    }

    if canvas_hovered
        && text_rect.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or(Pos2::new(-1.0, -1.0)))
    {
        ui.ctx().set_cursor_icon(CursorIcon::Text);
    }

    handle_text_mouse_input(
        ui,
        doc,
        text_rect,
        &vis_map,
        &rendered_rows,
        line_height,
        char_width,
        pad_left,
        interaction,
        canvas_hovered,
    );

    if interaction.autocomplete_open && !interaction.autocomplete_items.is_empty() && is_focused_pane {
        draw_autocomplete_popup(
            ui,
            doc,
            text_rect,
            &vis_map,
            first_vis_row,
            line_height,
            char_width,
            pad_left,
            interaction,
            theme,
        );
    }

    event
}

fn draw_hex_view(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    doc: &mut Document,
    font_id: &FontId,
    line_height: f32,
    theme: &UiTheme,
    canvas_hovered: bool,
) {
    let total_bytes = doc.rope.len_bytes();
    let total_rows = ((total_bytes + 15) / 16).max(1);
    let max_row = total_rows.saturating_sub(1) as f32;
    if canvas_hovered {
        let delta = ui.input(|i| i.smooth_scroll_delta.y);
        if delta != 0.0 {
            doc.scroll_line = (doc.scroll_line - delta / line_height).clamp(0.0, max_row);
        }
    }
    let first_row = (doc.scroll_line.floor() as usize).min(total_rows.saturating_sub(1));
    let vis_rows = ((rect.height() / line_height).ceil() as usize) + 2;
    let last_row = (first_row + vis_rows).min(total_rows);

    let header_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), line_height + 4.0));
    painter.rect_filled(header_rect, 0.0, theme.gutter_bg);
    painter.text(
        Pos2::new(rect.min.x + 12.0, header_rect.center().y),
        Align2::LEFT_CENTER,
        "OFFSET    00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F  |ASCII           |   (Read-Only Hex View)",
        font_id.clone(),
        theme.accent,
    );

    let start_y = header_rect.max.y + 4.0;
    for row in first_row..last_row {
        let byte_start = row * 16;
        let byte_end = (byte_start + 16).min(total_bytes);
        let slice_bytes = doc.rope.byte_slice_bytes(byte_start, byte_end);
        let line = format_hex_line(byte_start, &slice_bytes);
        let y = start_y + ((row - first_row) as f32) * line_height;
        painter.text(
            Pos2::new(rect.min.x + 12.0, y + line_height * 0.5),
            Align2::LEFT_CENTER,
            line,
            font_id.clone(),
            theme.text_primary,
        );
    }
}

fn draw_minimap(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    doc: &Document,
    vis_map: &VisibleLineMap,
    first_vis_row: usize,
    rows_on_screen: usize,
    interaction: &mut EditorInteractionState,
    theme: &UiTheme,
    canvas_hovered: bool,
) {
    painter.rect_filled(rect, 0.0, theme.minimap_bg);
    painter.line_segment(
        [rect.left_top(), rect.left_bottom()],
        Stroke::new(1.0, theme.border),
    );

    let total_vis = vis_map.visible_count().max(1);
    let max_sample = (rect.height() / 2.5).floor() as usize;
    let step = (total_vis / max_sample.max(1)).max(1);
    let mut y = rect.min.y + 2.0;

    let mut idx = 0usize;
    while idx < total_vis && y < rect.max.y - 2.0 {
        let doc_line = vis_map.vis_to_doc(idx);
        let ls = doc.rope.line_to_char(doc_line);
        let le = line_content_end(&doc.rope, doc_line);
        let line_s = doc.rope.slice_string(ls, ls + (le - ls).min(100));
        let trimmed = line_s.trim_start();
        if !trimmed.is_empty() {
            let lead = line_s.len() - trimmed.len();
            let x0 = rect.min.x + 6.0 + (lead as f32 * 0.65).min(30.0);
            let w = (trimmed.chars().count() as f32 * 0.85).min(rect.width() - (x0 - rect.min.x) - 4.0);
            if w > 1.0 {
                let col = if trimmed.starts_with("//") || trimmed.starts_with('#') {
                    theme.text_muted
                } else {
                    theme.text_primary.gamma_multiply(0.45)
                };
                painter.line_segment(
                    [Pos2::new(x0, y), Pos2::new(x0 + w, y)],
                    Stroke::new(1.4, col),
                );
            }
        }
        y += 2.5;
        idx += step;
    }

    let ratio_top = (first_vis_row as f32 / total_vis as f32).clamp(0.0, 1.0);
    let ratio_h = ((rows_on_screen as f32) / total_vis as f32).clamp(0.03, 1.0);
    let lens_top = rect.min.y + ratio_top * rect.height();
    let lens_h = (ratio_h * rect.height()).max(18.0).min(rect.height());
    let lens_rect = Rect::from_min_size(
        Pos2::new(rect.min.x, lens_top.min(rect.max.y - lens_h)),
        Vec2::new(rect.width(), lens_h),
    );
    painter.rect_filled(lens_rect, 0.0, theme.minimap_viewport);

    let ptr = ui.input(|i| i.pointer.interact_pos());
    let primary_down = ui.input(|i| i.pointer.primary_down());
    if let Some(pos) = ptr {
        if canvas_hovered && rect.contains(pos) && ui.input(|i| i.pointer.primary_pressed()) {
            interaction.dragging_minimap = true;
        }
    }
    if !primary_down {
        interaction.dragging_minimap = false;
    }
}

fn handle_text_mouse_input(
    ui: &mut egui::Ui,
    doc: &mut Document,
    text_rect: Rect,
    vis_map: &VisibleLineMap,
    rendered_rows: &[RenderedSegmentRow],
    line_height: f32,
    char_width: f32,
    pad_left: f32,
    interaction: &mut EditorInteractionState,
    canvas_hovered: bool,
) {
    if interaction.dragging_minimap {
        if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
            let total_vis = vis_map.visible_count().max(1);
            let rows_on_screen = (text_rect.height() / line_height) as f32;
            let frac = ((pos.y - text_rect.min.y) / text_rect.height().max(1.0)).clamp(0.0, 1.0);
            doc.scroll_line = (frac * total_vis as f32 - rows_on_screen * 0.4)
                .clamp(0.0, total_vis.saturating_sub(1) as f32);
        }
        return;
    }

    let Some(pos) = ui.input(|i| i.pointer.interact_pos()) else {
        if !ui.input(|i| i.pointer.primary_down()) {
            interaction.drag_anchor_char = None;
            interaction.column_anchor = None;
        }
        return;
    };

    if !canvas_hovered && interaction.drag_anchor_char.is_none() && interaction.column_anchor.is_none() {
        return;
    }

    if !text_rect.contains(pos) && interaction.drag_anchor_char.is_none() && interaction.column_anchor.is_none() {
        return;
    }

    let hit = screen_to_doc_pos(
        doc,
        pos,
        text_rect,
        vis_map,
        rendered_rows,
        line_height,
        char_width,
        pad_left,
    );

    let modifiers = ui.input(|i| i.modifiers);
    let primary_pressed = canvas_hovered && ui.input(|i| i.pointer.button_pressed(PointerButton::Primary));
    let primary_down = ui.input(|i| i.pointer.primary_down());
    let middle_pressed = canvas_hovered && ui.input(|i| i.pointer.button_pressed(PointerButton::Middle));
    let middle_down = ui.input(|i| i.pointer.button_down(PointerButton::Middle));
    let double_clicked = canvas_hovered && ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary));
    let triple_clicked = canvas_hovered && ui.input(|i| i.pointer.button_triple_clicked(PointerButton::Primary));

    if middle_pressed || (primary_pressed && modifiers.alt) {
        interaction.column_anchor = Some((hit.line, hit.col));
        doc.selection
            .set_column_selection(&doc.rope, hit.line, hit.col, hit.line, hit.col);
        return;
    }

    if let Some((al, ac)) = interaction.column_anchor {
        if middle_down || (primary_down && modifiers.alt) {
            doc.selection
                .set_column_selection(&doc.rope, al, ac, hit.line, hit.col);
            return;
        } else {
            interaction.column_anchor = None;
        }
    }

    if triple_clicked && text_rect.contains(pos) {
        let ls = doc.rope.line_to_char(hit.line);
        let le = if hit.line + 1 < doc.rope.len_lines() {
            doc.rope.line_to_char(hit.line + 1)
        } else {
            doc.rope.len_chars()
        };
        doc.selection = SelectionSet::single(ls, le);
        interaction.drag_anchor_char = None;
        return;
    }

    if double_clicked && text_rect.contains(pos) {
        if let Some((ws, we)) = word_range_at(&doc.rope, hit.char_idx) {
            if modifiers.ctrl {
                doc.selection.add_region(Region::new(ws, we));
            } else {
                doc.selection = SelectionSet::single(ws, we);
            }
        }
        interaction.drag_anchor_char = None;
        return;
    }

    if primary_pressed && text_rect.contains(pos) {
        interaction.autocomplete_open = false;
        if modifiers.ctrl {
            doc.selection.add_region(Region::caret(hit.char_idx));
            interaction.drag_anchor_char = Some(hit.char_idx);
        } else if modifiers.shift {
            let anchor = doc.selection.primary_region().anchor;
            doc.selection = SelectionSet::single(anchor, hit.char_idx);
            interaction.drag_anchor_char = Some(anchor);
        } else {
            doc.selection = SelectionSet::caret(hit.char_idx);
            interaction.drag_anchor_char = Some(hit.char_idx);
        }
    } else if primary_down {
        if let Some(anchor) = interaction.drag_anchor_char {
            if modifiers.ctrl {
                if let Some(last) = doc.selection.regions.last_mut() {
                    last.anchor = anchor;
                    last.head = hit.char_idx;
                }
            } else {
                doc.selection = SelectionSet::single(anchor, hit.char_idx);
            }
        }
    } else {
        interaction.drag_anchor_char = None;
    }
}

struct ScreenHit {
    line: usize,
    col: usize,
    char_idx: usize,
}

fn screen_to_doc_pos(
    doc: &Document,
    pos: Pos2,
    text_rect: Rect,
    vis_map: &VisibleLineMap,
    rendered_rows: &[RenderedSegmentRow],
    line_height: f32,
    char_width: f32,
    pad_left: f32,
) -> ScreenHit {
    let matched_row = rendered_rows
        .iter()
        .find(|r| pos.y >= r.y_min && pos.y < r.y_max)
        .or_else(|| {
            if pos.y < text_rect.min.y {
                rendered_rows.first()
            } else {
                rendered_rows.last()
            }
        });

    let (doc_line, seg_start, seg_end, seg_origin_x) = if let Some(r) = matched_row {
        (r.doc_line, r.seg_start_col, r.seg_end_col, r.seg_origin_x)
    } else {
        let vis_row = ((doc.scroll_line + (pos.y - text_rect.min.y) / line_height).floor() as isize)
            .clamp(0, vis_map.visible_count().saturating_sub(1) as isize) as usize;
        let dl = vis_map.vis_to_doc(vis_row);
        let ls = doc.rope.line_to_char(dl);
        let le = line_content_end(&doc.rope, dl);
        (dl, 0, (le - ls).min(4096), 0.0)
    };

    let ls = doc.rope.line_to_char(doc_line);
    let seg_str = doc.rope.slice_string(ls + seg_start, ls + seg_end);
    let offsets = compute_char_x_offsets(&seg_str, doc.tab_size, char_width);

    let rel_x = (pos.x - (text_rect.min.x + pad_left - doc.scroll_x + seg_origin_x)).max(0.0);
    let mut best_local_col = 0usize;
    let mut best_dist = f32::MAX;
    for (i, &ox) in offsets.iter().enumerate() {
        let d = (ox - rel_x).abs();
        if d < best_dist {
            best_dist = d;
            best_local_col = i;
        }
    }
    let col = seg_start + best_local_col;
    ScreenHit {
        line: doc_line,
        col,
        char_idx: ls + col,
    }
}

fn draw_autocomplete_popup(
    ui: &mut egui::Ui,
    doc: &mut Document,
    text_rect: Rect,
    vis_map: &VisibleLineMap,
    first_vis_row: usize,
    line_height: f32,
    char_width: f32,
    pad_left: f32,
    interaction: &mut EditorInteractionState,
    theme: &UiTheme,
) {
    let (line, col) = doc.caret_line_col();
    let vis_idx = vis_map.doc_to_vis(line);
    let y = text_rect.min.y + ((vis_idx as isize - first_vis_row as isize + 1) as f32) * line_height;
    let x = text_rect.min.x + pad_left + (col as f32) * char_width - doc.scroll_x;
    let popup_pos = Pos2::new(
        x.clamp(text_rect.min.x, text_rect.max.x - 220.0),
        y.min(text_rect.max.y - 140.0),
    );

    egui::Area::new(egui::Id::unique("autocomplete_popup"))
        .fixed_pos(popup_pos)
        .order(egui::Order::Foreground)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style())
                .fill(theme.sidebar_bg)
                .stroke(Stroke::new(1.0, theme.accent))
                .show(ui, |ui| {
                    ui.set_min_width(180.0);
                    for (idx, item) in interaction.autocomplete_items.iter().take(8).enumerate() {
                        let selected = idx == interaction.autocomplete_selected;
                        if ui
                            .selectable_label(selected, egui::RichText::new(item).monospace())
                            .clicked()
                        {
                            apply_autocomplete_choice(doc, item);
                            interaction.autocomplete_open = false;
                        }
                    }
                });
        });
}

pub fn apply_autocomplete_choice(doc: &mut Document, choice: &str) {
    let p = doc.selection.primary_region();
    let (ws, we) = word_range_at(&doc.rope, p.head).unwrap_or((p.head, p.head));
    doc.apply_edits(
        vec![(ws, we, choice.to_string())],
        Some(SelectionSet::caret(ws + choice.chars().count())),
        None,
    );
}

pub fn collect_buffer_completions(doc: &Document, prefix: &str) -> Vec<String> {
    if prefix.is_empty() {
        return Vec::new();
    }
    let low = prefix.to_lowercase();
    let mut words = HashSet::new();
    let scan_limit = doc.rope.len_chars().min(250_000);
    let sample = doc.rope.slice_string(0, scan_limit);
    let mut cur = String::new();
    for ch in sample.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            cur.push(ch);
        } else if !cur.is_empty() {
            if cur.len() > prefix.len() && cur.to_lowercase().starts_with(&low) && cur != prefix {
                words.insert(cur.clone());
            }
            cur.clear();
        }
    }
    if !cur.is_empty()
        && cur.len() > prefix.len()
        && cur.to_lowercase().starts_with(&low)
        && cur != prefix
    {
        words.insert(cur);
    }
    let mut out: Vec<String> = words.into_iter().collect();
    out.sort();
    out.truncate(12);
    out
}

pub fn ensure_caret_visible(doc: &mut Document, viewport_height: f32, font_size: f32) {
    let line_height = (font_size * 1.45).round().max(14.0);
    let visible_rows = (viewport_height / line_height).floor().max(3.0);
    let vis_map = VisibleLineMap::from_doc(doc);
    let (caret_line, _) = doc.caret_line_col();
    let vis_row = vis_map.doc_to_vis(caret_line) as f32;
    if vis_row < doc.scroll_line {
        doc.scroll_line = (vis_row - 2.0).max(0.0);
    } else if vis_row >= doc.scroll_line + visible_rows - 1.0 {
        doc.scroll_line = (vis_row - visible_rows + 3.0).max(0.0);
    }
}

fn compute_fold_starts_in_range(doc: &Document, start: usize, end: usize) -> HashSet<usize> {
    let mut set = HashSet::new();
    if doc.is_large_file {
        return set;
    }
    for l in start..end {
        if doc.fold_end_line(l).is_some() {
            set.insert(l);
        }
    }
    set
}

pub fn wrap_line_segments(line: &str, max_cols: usize, tab_size: usize) -> Vec<(usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let total_chars = chars.len();
    if total_chars == 0 || max_cols == 0 {
        return vec![(0, total_chars)];
    }
    let mut segs = Vec::new();
    let mut seg_start = 0usize;
    let mut vis_col = 0usize;
    let mut last_break_char: Option<usize> = None;

    for (ci, &ch) in chars.iter().enumerate() {
        let w = if ch == '\t' {
            tab_size - (vis_col % tab_size.max(1))
        } else {
            1
        };
        if vis_col + w > max_cols && ci > seg_start {
            let cut = match last_break_char {
                Some(b) if b > seg_start => b,
                _ => ci,
            };
            segs.push((seg_start, cut));
            seg_start = cut;
            vis_col = 0;
            last_break_char = None;
            for &c2 in &chars[seg_start..=ci] {
                vis_col += if c2 == '\t' {
                    tab_size - (vis_col % tab_size.max(1))
                } else {
                    1
                };
            }
            if ch.is_whitespace() {
                last_break_char = Some(ci + 1);
            }
            continue;
        }
        vis_col += w;
        if ch.is_whitespace() {
            last_break_char = Some(ci + 1);
        }
    }
    segs.push((seg_start, total_chars));
    segs
}

fn slice_chars(s: &str, start_col: usize, end_col: usize) -> String {
    if start_col == 0 && end_col >= s.chars().count() {
        return s.to_string();
    }
    s.chars().skip(start_col).take(end_col.saturating_sub(start_col)).collect()
}

fn slice_spans_range(
    spans_opt: Option<&Vec<StyledSpan>>,
    seg_start: usize,
    seg_end: usize,
) -> Option<Vec<StyledSpan>> {
    let spans = spans_opt?;
    if spans.is_empty() {
        return None;
    }
    if seg_start == 0 {
        let total: usize = spans.iter().map(|sp| sp.text.chars().count()).sum();
        if total == 0 {
            return None;
        }
        if seg_end >= total {
            return Some(spans.clone());
        }
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    for sp in spans {
        let len = sp.text.chars().count();
        let sp_end = pos + len;
        if sp_end > seg_start && pos < seg_end {
            let s = seg_start.saturating_sub(pos);
            let e = (seg_end - pos).min(len);
            out.push(StyledSpan {
                text: slice_chars(&sp.text, s, e),
                fg: sp.fg,
                bold: sp.bold,
                italic: sp.italic,
            });
        }
        pos = sp_end;
        if pos >= seg_end {
            break;
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn compute_char_x_offsets(line: &str, tab_size: usize, char_width: f32) -> Vec<f32> {
    let mut offsets = Vec::with_capacity(line.chars().count() + 1);
    let mut col = 0usize;
    offsets.push(0.0);
    for ch in line.chars() {
        if ch == '\t' {
            let adv = tab_size - (col % tab_size.max(1));
            col += adv;
        } else {
            col += 1;
        }
        offsets.push(col as f32 * char_width);
    }
    offsets
}

fn leading_visual_columns(line: &str, tab_size: usize) -> usize {
    let mut col = 0;
    for ch in line.chars() {
        match ch {
            ' ' => col += 1,
            '\t' => col += tab_size - (col % tab_size.max(1)),
            _ => break,
        }
    }
    col
}

fn build_line_layout_job(
    line_str: &str,
    spans: Option<&Vec<StyledSpan>>,
    tab_size: usize,
    font_id: &FontId,
    default_fg: Color32,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let expand_tabs = |text: &str, col_acc: &mut usize| -> String {
        if !text.contains('\t') {
            *col_acc += text.chars().count();
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            if ch == '\t' {
                let adv = tab_size - (*col_acc % tab_size.max(1));
                for _ in 0..adv {
                    out.push(' ');
                }
                *col_acc += adv;
            } else {
                out.push(ch);
                *col_acc += 1;
            }
        }
        out
    };

    let mut col = 0usize;
    if let Some(spans) = spans.filter(|v| !v.is_empty()) {
        for sp in spans {
            if sp.text.is_empty() {
                continue;
            }
            let expanded = expand_tabs(&sp.text, &mut col);
            let mut fmt = TextFormat::simple(font_id.clone(), sp.fg);
            fmt.italics = sp.italic;
            job.append(&expanded, 0.0, fmt);
        }
    } else {
        let expanded = expand_tabs(line_str, &mut col);
        job.append(&expanded, 0.0, TextFormat::simple(font_id.clone(), default_fg));
    }
    if job.text.is_empty() {
        job.append(" ", 0.0, TextFormat::simple(font_id.clone(), Color32::TRANSPARENT));
    }
    job
}

pub fn handle_editor_key_events(
    ctx: &egui::Context,
    doc: &mut Document,
    interaction: &mut EditorInteractionState,
    _comment_prefix: &str,
    on_text_edited: &mut bool,
    macro_actions: &mut Vec<MacroAction>,
    recording_macro: bool,
) {
    let (events, frame_mods) = ctx.input(|i| (i.events.clone(), i.modifiers));
    // On Windows/winit, Alt+Key (e.g. Alt+Z) and Ctrl+Key frequently emit an accompanying Event::Text.
    // Suppress Event::Text whenever non-AltGr Alt/Ctrl/Cmd shortcut modifiers are active in the frame.
    let has_shortcut_key = events.iter().any(|e| match e {
        egui::Event::Key {
            pressed: true,
            modifiers,
            ..
        } => {
            (modifiers.alt && !modifiers.ctrl)
                || (modifiers.ctrl && !modifiers.alt)
                || modifiers.mac_cmd
                || modifiers.command
        }
        _ => false,
    });
    let suppress_text = has_shortcut_key
        || (frame_mods.alt && !frame_mods.ctrl)
        || (frame_mods.ctrl && !frame_mods.alt)
        || frame_mods.mac_cmd
        || frame_mods.command;

    for ev in events {
        match ev {
            egui::Event::Text(text) => {
                if suppress_text || doc.read_only || doc.hex_mode {
                    continue;
                }
                if text.chars().all(|c| c.is_control()) {
                    continue;
                }
                if interaction.autocomplete_open && (text == "\n" || text == "\r") {
                    continue;
                }
                doc.insert_text_smart(&text);
                if recording_macro {
                    macro_actions.push(MacroAction::InsertText(text));
                }
                *on_text_edited = true;
            }
            egui::Event::Copy => {
                let copied = collect_selection_for_clipboard(doc);
                if !copied.is_empty() {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(copied);
                    }
                }
            }
            egui::Event::Cut => {
                if doc.read_only || doc.hex_mode {
                    continue;
                }
                let copied = collect_selection_for_clipboard(doc);
                if !copied.is_empty() {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(copied);
                    }
                }
                if doc.selection.regions.iter().all(|r| r.is_empty()) {
                    doc.delete_lines();
                } else {
                    let edits: Vec<(usize, usize, String)> = doc
                        .selection
                        .regions
                        .iter()
                        .map(|r| (r.start(), r.end(), String::new()))
                        .collect();
                    doc.apply_edits(edits, None, None);
                }
                *on_text_edited = true;
            }
            egui::Event::Paste(pasted) => {
                if doc.read_only || doc.hex_mode {
                    continue;
                }
                let lines: Vec<&str> = pasted.lines().collect();
                if doc.selection.len() > 1 && lines.len() == doc.selection.len() {
                    let edits: Vec<(usize, usize, String)> = doc
                        .selection
                        .regions
                        .iter()
                        .zip(lines.iter())
                        .map(|(r, l)| (r.start(), r.end(), (*l).to_string()))
                        .collect();
                    doc.apply_edits(edits, None, None);
                } else {
                    let edits: Vec<(usize, usize, String)> = doc
                        .selection
                        .regions
                        .iter()
                        .map(|r| (r.start(), r.end(), pasted.clone()))
                        .collect();
                    doc.apply_edits(edits, None, None);
                }
                *on_text_edited = true;
            }
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                if interaction.autocomplete_open {
                    match key {
                        Key::ArrowDown => {
                            if !interaction.autocomplete_items.is_empty() {
                                interaction.autocomplete_selected =
                                    (interaction.autocomplete_selected + 1) % interaction.autocomplete_items.len();
                            }
                            continue;
                        }
                        Key::ArrowUp => {
                            if !interaction.autocomplete_items.is_empty() {
                                interaction.autocomplete_selected = if interaction.autocomplete_selected == 0 {
                                    interaction.autocomplete_items.len() - 1
                                } else {
                                    interaction.autocomplete_selected - 1
                                };
                            }
                            continue;
                        }
                        Key::Enter | Key::Tab => {
                            if let Some(choice) = interaction.autocomplete_items.get(interaction.autocomplete_selected).cloned() {
                                apply_autocomplete_choice(doc, &choice);
                                interaction.autocomplete_open = false;
                                *on_text_edited = true;
                                continue;
                            }
                        }
                        Key::Escape => {
                            interaction.autocomplete_open = false;
                            continue;
                        }
                        _ => {}
                    }
                }

                if modifiers.ctrl && modifiers.alt && key == Key::ArrowUp {
                    doc.selection.add_cursor_vertical(&doc.rope, -1);
                    continue;
                }
                if modifiers.ctrl && modifiers.alt && key == Key::ArrowDown {
                    doc.selection.add_cursor_vertical(&doc.rope, 1);
                    continue;
                }

                if modifiers.ctrl && !modifiers.alt {
                    match key {
                        Key::A => {
                            doc.selection = SelectionSet::single(0, doc.rope.len_chars());
                            continue;
                        }
                        Key::Backspace if !doc.read_only => {
                            doc.delete_word_left();
                            *on_text_edited = true;
                            continue;
                        }
                        Key::Delete if !doc.read_only => {
                            doc.delete_word_right();
                            *on_text_edited = true;
                            continue;
                        }
                        _ => {}
                    }
                }

                match key {
                    Key::ArrowLeft => {
                        let kind = if modifiers.ctrl { MoveKind::WordLeft } else { MoveKind::Left };
                        doc.selection.move_all(&doc.rope, kind, modifiers.shift);
                        if recording_macro && !modifiers.ctrl {
                            macro_actions.push(MacroAction::Move("left".into(), modifiers.shift));
                        }
                    }
                    Key::ArrowRight => {
                        let kind = if modifiers.ctrl { MoveKind::WordRight } else { MoveKind::Right };
                        doc.selection.move_all(&doc.rope, kind, modifiers.shift);
                        if recording_macro && !modifiers.ctrl {
                            macro_actions.push(MacroAction::Move("right".into(), modifiers.shift));
                        }
                    }
                    Key::ArrowUp if !modifiers.ctrl && !modifiers.alt => {
                        doc.selection.move_all(&doc.rope, MoveKind::Up, modifiers.shift);
                        if recording_macro {
                            macro_actions.push(MacroAction::Move("up".into(), modifiers.shift));
                        }
                    }
                    Key::ArrowDown if !modifiers.ctrl && !modifiers.alt => {
                        doc.selection.move_all(&doc.rope, MoveKind::Down, modifiers.shift);
                        if recording_macro {
                            macro_actions.push(MacroAction::Move("down".into(), modifiers.shift));
                        }
                    }
                    Key::Home => {
                        let kind = if modifiers.ctrl { MoveKind::DocStart } else { MoveKind::LineStartSmart };
                        doc.selection.move_all(&doc.rope, kind, modifiers.shift);
                        if recording_macro && !modifiers.ctrl {
                            macro_actions.push(MacroAction::Move("home".into(), modifiers.shift));
                        }
                    }
                    Key::End => {
                        let kind = if modifiers.ctrl { MoveKind::DocEnd } else { MoveKind::LineEnd };
                        doc.selection.move_all(&doc.rope, kind, modifiers.shift);
                        if recording_macro && !modifiers.ctrl {
                            macro_actions.push(MacroAction::Move("end".into(), modifiers.shift));
                        }
                    }
                    Key::PageUp => {
                        doc.selection.move_all(&doc.rope, MoveKind::PageUp(28), modifiers.shift);
                    }
                    Key::PageDown => {
                        doc.selection.move_all(&doc.rope, MoveKind::PageDown(28), modifiers.shift);
                    }
                    Key::Escape => {
                        doc.selection.clear_to_primary();
                    }
                    Key::Enter if !modifiers.ctrl && !doc.read_only && !doc.hex_mode => {
                        doc.insert_newline();
                        if recording_macro {
                            macro_actions.push(MacroAction::Newline);
                        }
                        *on_text_edited = true;
                    }
                    Key::Backspace if !modifiers.ctrl && !doc.read_only && !doc.hex_mode => {
                        doc.backspace();
                        if recording_macro {
                            macro_actions.push(MacroAction::Backspace);
                        }
                        *on_text_edited = true;
                    }
                    Key::Delete if !modifiers.ctrl && !doc.read_only && !doc.hex_mode => {
                        doc.delete_forward();
                        if recording_macro {
                            macro_actions.push(MacroAction::Delete);
                        }
                        *on_text_edited = true;
                    }
                    Key::Tab if !modifiers.ctrl && !doc.read_only && !doc.hex_mode => {
                        if modifiers.shift {
                            doc.unindent_lines();
                            if recording_macro {
                                macro_actions.push(MacroAction::Unindent);
                            }
                        } else {
                            doc.indent_lines();
                            if recording_macro {
                                macro_actions.push(MacroAction::Indent);
                            }
                        }
                        *on_text_edited = true;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn collect_selection_for_clipboard(doc: &Document) -> String {
    if doc.selection.regions.iter().all(|r| r.is_empty()) {
        let (line, _) = doc.caret_line_col();
        let ls = doc.rope.line_to_char(line);
        let le = if line + 1 < doc.rope.len_lines() {
            doc.rope.line_to_char(line + 1)
        } else {
            doc.rope.len_chars()
        };
        return doc.rope.slice_string(ls, le);
    }
    let parts: Vec<String> = doc
        .selection
        .regions
        .iter()
        .filter(|r| !r.is_empty())
        .map(|r| doc.rope.slice_string(r.start(), r.end()))
        .collect();
    parts.join("\n")
}
