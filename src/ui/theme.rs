use eframe::egui::{self, Color32, Stroke, Visuals};

#[derive(Debug, Clone)]
pub struct UiTheme {
    pub name: &'static str,
    pub syntect_theme: &'static str,
    pub is_dark: bool,
    pub chrome_bg: Color32,
    pub sidebar_bg: Color32,
    pub editor_bg: Color32,
    pub gutter_bg: Color32,
    pub tab_inactive_bg: Color32,
    pub tab_active_bg: Color32,
    pub statusbar_bg: Color32,
    pub border: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub selection_bg: Color32,
    pub active_line_bg: Color32,
    pub caret: Color32,
    pub search_match_bg: Color32,
    pub indent_guide: Color32,
    pub whitespace_fg: Color32,
    pub bracket_match_bg: Color32,
    pub bookmark_color: Color32,
    pub minimap_bg: Color32,
    pub minimap_viewport: Color32,
}

/// 5 Notepad++ Style Token marker colors.
pub const STYLE_TOKEN_COLORS: [Color32; 5] = [
    Color32::from_rgba_premultiplied(70, 140, 210, 95),   // Style 1: Cyan-Blue
    Color32::from_rgba_premultiplied(210, 145, 50, 95),   // Style 2: Amber
    Color32::from_rgba_premultiplied(120, 190, 80, 95),   // Style 3: Green
    Color32::from_rgba_premultiplied(190, 90, 175, 95),   // Style 4: Magenta
    Color32::from_rgba_premultiplied(215, 75, 75, 95),    // Style 5: Crimson
];

impl UiTheme {
    pub fn all() -> Vec<UiTheme> {
        vec![
            Self::mariana(),
            Self::monokai(),
            Self::oceanic_dark(),
            Self::breakers_light(),
        ]
    }

    pub fn by_name(name: &str) -> UiTheme {
        Self::all()
            .into_iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
            .unwrap_or_else(Self::mariana)
    }

    pub fn mariana() -> Self {
        Self {
            name: "Mariana (Sublime Dark)",
            syntect_theme: "base16-ocean.dark",
            is_dark: true,
            chrome_bg: Color32::from_rgb(33, 39, 46),
            sidebar_bg: Color32::from_rgb(36, 42, 50),
            editor_bg: Color32::from_rgb(48, 56, 65),
            gutter_bg: Color32::from_rgb(44, 51, 59),
            tab_inactive_bg: Color32::from_rgb(36, 42, 50),
            tab_active_bg: Color32::from_rgb(48, 56, 65),
            statusbar_bg: Color32::from_rgb(30, 35, 41),
            border: Color32::from_rgb(26, 30, 36),
            text_primary: Color32::from_rgb(216, 222, 233),
            text_muted: Color32::from_rgb(132, 145, 160),
            accent: Color32::from_rgb(102, 153, 204),
            selection_bg: Color32::from_rgba_unmultiplied(79, 91, 102, 180),
            active_line_bg: Color32::from_rgba_unmultiplied(64, 74, 86, 110),
            caret: Color32::from_rgb(249, 174, 88),
            search_match_bg: Color32::from_rgba_unmultiplied(249, 174, 88, 70),
            indent_guide: Color32::from_rgba_unmultiplied(132, 145, 160, 45),
            whitespace_fg: Color32::from_rgba_unmultiplied(132, 145, 160, 110),
            bracket_match_bg: Color32::from_rgba_unmultiplied(102, 153, 204, 80),
            bookmark_color: Color32::from_rgb(102, 153, 204),
            minimap_bg: Color32::from_rgb(43, 50, 58),
            minimap_viewport: Color32::from_rgba_unmultiplied(255, 255, 255, 24),
        }
    }

    pub fn monokai() -> Self {
        Self {
            name: "Monokai (Sublime Classic)",
            syntect_theme: "base16-mocha.dark",
            is_dark: true,
            chrome_bg: Color32::from_rgb(30, 31, 28),
            sidebar_bg: Color32::from_rgb(34, 35, 31),
            editor_bg: Color32::from_rgb(39, 40, 34),
            gutter_bg: Color32::from_rgb(39, 40, 34),
            tab_inactive_bg: Color32::from_rgb(32, 33, 29),
            tab_active_bg: Color32::from_rgb(39, 40, 34),
            statusbar_bg: Color32::from_rgb(26, 27, 24),
            border: Color32::from_rgb(22, 23, 20),
            text_primary: Color32::from_rgb(248, 248, 242),
            text_muted: Color32::from_rgb(143, 144, 138),
            accent: Color32::from_rgb(166, 226, 46),
            selection_bg: Color32::from_rgba_unmultiplied(73, 72, 62, 200),
            active_line_bg: Color32::from_rgba_unmultiplied(62, 61, 50, 120),
            caret: Color32::from_rgb(248, 248, 240),
            search_match_bg: Color32::from_rgba_unmultiplied(230, 219, 116, 75),
            indent_guide: Color32::from_rgba_unmultiplied(143, 144, 138, 45),
            whitespace_fg: Color32::from_rgba_unmultiplied(143, 144, 138, 105),
            bracket_match_bg: Color32::from_rgba_unmultiplied(166, 226, 46, 70),
            bookmark_color: Color32::from_rgb(102, 217, 239),
            minimap_bg: Color32::from_rgb(35, 36, 31),
            minimap_viewport: Color32::from_rgba_unmultiplied(255, 255, 255, 24),
        }
    }

    pub fn oceanic_dark() -> Self {
        Self {
            name: "Eighties Dark",
            syntect_theme: "base16-eighties.dark",
            is_dark: true,
            chrome_bg: Color32::from_rgb(32, 32, 34),
            sidebar_bg: Color32::from_rgb(37, 37, 40),
            editor_bg: Color32::from_rgb(45, 45, 48),
            gutter_bg: Color32::from_rgb(42, 42, 45),
            tab_inactive_bg: Color32::from_rgb(34, 34, 37),
            tab_active_bg: Color32::from_rgb(45, 45, 48),
            statusbar_bg: Color32::from_rgb(28, 28, 30),
            border: Color32::from_rgb(20, 20, 22),
            text_primary: Color32::from_rgb(230, 230, 230),
            text_muted: Color32::from_rgb(140, 140, 145),
            accent: Color32::from_rgb(102, 204, 204),
            selection_bg: Color32::from_rgba_unmultiplied(81, 81, 88, 185),
            active_line_bg: Color32::from_rgba_unmultiplied(60, 60, 65, 115),
            caret: Color32::from_rgb(242, 119, 122),
            search_match_bg: Color32::from_rgba_unmultiplied(255, 204, 102, 70),
            indent_guide: Color32::from_rgba_unmultiplied(150, 150, 155, 45),
            whitespace_fg: Color32::from_rgba_unmultiplied(150, 150, 155, 100),
            bracket_match_bg: Color32::from_rgba_unmultiplied(102, 204, 204, 75),
            bookmark_color: Color32::from_rgb(102, 204, 204),
            minimap_bg: Color32::from_rgb(40, 40, 43),
            minimap_viewport: Color32::from_rgba_unmultiplied(255, 255, 255, 24),
        }
    }

    pub fn breakers_light() -> Self {
        Self {
            name: "Breakers (Light)",
            syntect_theme: "InspiredGitHub",
            is_dark: false,
            chrome_bg: Color32::from_rgb(236, 239, 244),
            sidebar_bg: Color32::from_rgb(242, 244, 248),
            editor_bg: Color32::from_rgb(255, 255, 255),
            gutter_bg: Color32::from_rgb(248, 249, 251),
            tab_inactive_bg: Color32::from_rgb(232, 235, 240),
            tab_active_bg: Color32::from_rgb(255, 255, 255),
            statusbar_bg: Color32::from_rgb(229, 233, 240),
            border: Color32::from_rgb(208, 214, 222),
            text_primary: Color32::from_rgb(36, 41, 47),
            text_muted: Color32::from_rgb(110, 119, 129),
            accent: Color32::from_rgb(9, 105, 218),
            selection_bg: Color32::from_rgba_unmultiplied(173, 214, 255, 160),
            active_line_bg: Color32::from_rgba_unmultiplied(234, 238, 242, 160),
            caret: Color32::from_rgb(9, 105, 218),
            search_match_bg: Color32::from_rgba_unmultiplied(255, 212, 59, 110),
            indent_guide: Color32::from_rgba_unmultiplied(140, 150, 165, 65),
            whitespace_fg: Color32::from_rgba_unmultiplied(140, 150, 165, 120),
            bracket_match_bg: Color32::from_rgba_unmultiplied(9, 105, 218, 55),
            bookmark_color: Color32::from_rgb(9, 105, 218),
            minimap_bg: Color32::from_rgb(246, 248, 250),
            minimap_viewport: Color32::from_rgba_unmultiplied(0, 0, 0, 22),
        }
    }

    pub fn apply_to_egui(&self, ctx: &egui::Context) {
        let mut visuals = if self.is_dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        visuals.panel_fill = self.chrome_bg;
        visuals.window_fill = self.sidebar_bg;
        visuals.extreme_bg_color = self.editor_bg;
        visuals.faint_bg_color = self.tab_inactive_bg;
        visuals.widgets.noninteractive.bg_fill = self.chrome_bg;
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(4);
        visuals.widgets.inactive.bg_fill = self.tab_inactive_bg;
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, self.text_primary);
        visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(4);
        visuals.widgets.hovered.bg_fill = self.tab_active_bg;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, self.accent.gamma_multiply(0.55));
        visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
        visuals.widgets.active.bg_fill = self.accent;
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
        visuals.widgets.active.corner_radius = egui::CornerRadius::same(4);
        visuals.widgets.open.bg_fill = self.tab_active_bg;
        visuals.widgets.open.corner_radius = egui::CornerRadius::same(4);
        visuals.selection.bg_fill = self.selection_bg;
        visuals.selection.stroke = Stroke::new(1.0, self.accent);
        visuals.window_stroke = Stroke::new(1.0, self.border);
        visuals.window_corner_radius = egui::CornerRadius::same(6);
        visuals.menu_corner_radius = egui::CornerRadius::same(5);
        ctx.set_visuals(visuals);
    }
}
