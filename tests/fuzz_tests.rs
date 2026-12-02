use eframe::egui::{self, Event, Key, Modifiers, Pos2, RawInput, Rect, Vec2};
use std::time::{Duration, Instant};
use text_vk::buffer::selection::{Region, SelectionSet};
use text_vk::buffer::Document;
use text_vk::keybindings::{all_binding_defs, KeyBindings};
use text_vk::ui::find_panel::{show_find_panel, FindPanelAction, FindPanelMode, FindPanelState};
use text_vk::search::{find_matches_in_char_range, SearchOptions};
use text_vk::syntax::{DocumentSyntaxCache, SyntaxEngine};
use text_vk::ui::editor_view::{
    handle_editor_key_events, show_editor_canvas, wrap_line_segments, EditorDisplaySettings,
    EditorInteractionState, LineGalleyCache,
};
use text_vk::ui::theme::UiTheme;

/// Deterministic Xorshift64 PRNG so fuzz runs are reproducible and CI-safe.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            return 0;
        }
        (self.next_u64() as usize) % upper
    }

    fn gen_bool(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }

    fn pick<'a, T>(&mut self, slice: &'a [T]) -> &'a T {
        &slice[self.gen_range(slice.len())]
    }

    fn gen_text(&mut self, max_len: usize) -> String {
        const ALPHABET: &[&str] = &[
            "a", "b", "c", "z", " ", "\t", "\n", "foo", "bar", "(", ")", "{", "}", "é", "🚀", "文",
        ];
        let n = self.gen_range(max_len + 1);
        let mut s = String::new();
        for _ in 0..n {
            s.push_str(self.pick(ALPHABET));
        }
        s
    }
}

fn check_doc_invariants(doc: &Document) {
    let text = doc.rope.to_string_lossy();
    let total_chars = doc.rope.len_chars();
    assert_eq!(total_chars, text.chars().count());
    assert_eq!(doc.rope.len_bytes(), text.len());
    for r in &doc.selection.regions {
        assert!(r.anchor <= total_chars, "anchor {} > {}", r.anchor, total_chars);
        assert!(r.head <= total_chars, "head {} > {}", r.head, total_chars);
    }
    assert!(doc.rope.len_lines() >= 1);
}

#[test]
fn fuzz_differential_document_edits_and_undo_redo() {
    let mut rng = Rng::new(0x5EED_CAFE_BABE_0001);
    let mut doc = Document::from_text(1, "fuzz.rs".into(), "hello world\nsecond line\n");
    let mut snapshots: Vec<String> = vec![doc.rope.to_string_lossy()];

    for _step in 0..600 {
        let len = doc.rope.len_chars();
        // Occasionally place multiple random cursors/selections
        if rng.gen_range(4) == 0 {
            let cursors = 1 + rng.gen_range(4);
            let mut regions = Vec::new();
            for _ in 0..cursors {
                let a = rng.gen_range(len + 1);
                let b = rng.gen_range(len + 1);
                regions.push(Region::new(a, b));
            }
            doc.selection = SelectionSet { regions, primary: 0 };
            doc.selection.normalize();
        } else {
            let pos = rng.gen_range(len + 1);
            doc.selection = SelectionSet::caret(pos);
        }

        match rng.gen_range(8) {
            0 | 1 => {
                let txt = rng.gen_text(12);
                doc.insert_text_smart(&txt);
                snapshots.push(doc.rope.to_string_lossy());
            }
            2 => {
                doc.backspace();
                snapshots.push(doc.rope.to_string_lossy());
            }
            3 => {
                doc.delete_forward();
                snapshots.push(doc.rope.to_string_lossy());
            }
            4 => {
                doc.duplicate_line_or_selection();
                snapshots.push(doc.rope.to_string_lossy());
            }
            5 => {
                doc.delete_lines();
                snapshots.push(doc.rope.to_string_lossy());
            }
            6 => {
                let before = doc.rope.to_string_lossy();
                if doc.undo() {
                    let after_undo = doc.rope.to_string_lossy();
                    assert!(doc.redo());
                    assert_eq!(doc.rope.to_string_lossy(), before);
                    let _ = doc.undo();
                    assert_eq!(doc.rope.to_string_lossy(), after_undo);
                    snapshots.push(after_undo);
                }
            }
            _ => {
                doc.toggle_line_comment("//");
                snapshots.push(doc.rope.to_string_lossy());
            }
        }
        check_doc_invariants(&doc);
    }
    assert!(!snapshots.is_empty());
}

#[test]
fn fuzz_replace_all_and_windowed_search_invariants() {
    let mut rng = Rng::new(0xBEEF_1234_9999_0002);
    let patterns = ["a", "foo", "z", " ", ".*", "[invalid", "\\w+", "é", ""];
    let replacements = ["xxaaaxxaax", "bar", "$0_$0", "é🚀", "", "z"];

    for trial in 0..250 {
        let initial = rng.gen_text(40) + "\n" + &rng.gen_text(40) + "\n" + &rng.gen_text(40);
        let mut doc = Document::from_text(10 + trial as u64, "fuzz_rep.txt".into(), &initial);

        let rounds = 1 + rng.gen_range(22);
        for _ in 0..rounds {
            let pat = *rng.pick(&patterns);
            let rep = *rng.pick(&replacements);
            let case_s = rng.gen_bool();
            let whole = rng.gen_bool();
            let regex = rng.gen_bool();
            let in_sel = rng.gen_bool();
            if in_sel {
                let l = doc.rope.len_chars();
                let a = rng.gen_range(l + 1);
                let b = rng.gen_range(l + 1);
                doc.selection = SelectionSet::single(a.min(b), a.max(b));
            }

            let prev_bytes = doc.rope.len_bytes();
            let prev_prefix = doc.rope.slice_string(0, 64.min(doc.rope.len_chars()));
            let res = doc.replace_all_text(pat, rep, case_s, whole, regex, in_sel);
            match res {
                Ok(_) => {
                    assert!(doc.rope.len_bytes() <= Document::MAX_REPLACE_ALL_BYTES);
                    check_doc_invariants(&doc);
                }
                Err(_) => {
                    // Any aborted/rejected Replace All MUST leave buffer byte-for-byte untouched
                    assert_eq!(doc.rope.len_bytes(), prev_bytes);
                    assert_eq!(
                        doc.rope.slice_string(0, 64.min(doc.rope.len_chars())),
                        prev_prefix
                    );
                }
            }

            // Test windowed match finder invariants
            let total_c = doc.rope.len_chars();
            let s = rng.gen_range(total_c + 1);
            let e = (s + rng.gen_range(2048)).min(total_c);
            let opts = SearchOptions {
                query: pat.to_string(),
                case_sensitive: case_s,
                whole_word: whole,
                use_regex: regex,
                ..Default::default()
            };
            if let Ok(matches) = find_matches_in_char_range(&doc, &opts, s, e, 200) {
                let mut prev_end = s;
                for (ms, me) in matches {
                    assert!(ms >= prev_end && ms < me && me <= e);
                    prev_end = me;
                }
            }
        }
    }
}

#[test]
fn fuzz_shortcuts_never_leak_literal_text_into_editor() {
    let ctx = egui::Context::default();
    let mut doc = Document::from_text(900, "keys.txt".into(), "initial content");
    let mut interaction = EditorInteractionState::default();
    let mut macro_actions = Vec::new();
    let kb = KeyBindings::load();

    // Verify Alt+Z exists and matches view_word_wrap
    let alt_mod = Modifiers { alt: true, ..Default::default() };
    assert_eq!(kb.find_match(Key::Z, alt_mod, true), Some("view_word_wrap"));

    let test_keys: &[(Key, &str)] = &[
        (Key::Z, "z"),
        (Key::C, "c"),
        (Key::F, "f"),
        (Key::H, "h"),
        (Key::S, "s"),
        (Key::W, "w"),
        (Key::D, "d"),
        (Key::Minus, "-"),
    ];

    for &(key, ch) in test_keys {
        for &use_alt in &[false, true] {
            for &use_ctrl in &[false, true] {
                if !use_alt && !use_ctrl {
                    continue;
                }
                let mods = Modifiers {
                    alt: use_alt,
                    ctrl: use_ctrl,
                    ..Default::default()
                };
                let input = RawInput {
                    events: vec![
                        Event::Key {
                            key,
                            physical_key: Some(key),
                            pressed: true,
                            repeat: false,
                            modifiers: mods,
                        },
                        Event::Text(ch.to_string()),
                    ],
                    ..Default::default()
                };
                let before = doc.rope.to_string_lossy();
                let _ = ctx.run_ui(input, |_ui| {
                    let mut edited = false;
                    handle_editor_key_events(
                        &ctx,
                        &mut doc,
                        &mut interaction,
                        "//",
                        &mut edited,
                        &mut macro_actions,
                        false,
                    );
                });
                let after = doc.rope.to_string_lossy();
                if use_alt && use_ctrl {
                    // AltGr combo is allowed to type characters cleanly
                    assert_ne!(before, after, "AltGr text should be accepted");
                    doc = Document::from_text(900, "keys.txt".into(), "initial content");
                } else {
                    assert_eq!(
                        after, before,
                        "Shortcut {:?} (alt={use_alt}, ctrl={use_ctrl}) leaked text '{}'",
                        key, ch
                    );
                }
            }
        }
    }

    // Normal un-modified typing MUST still insert characters
    let plain_input = RawInput {
        events: vec![Event::Text("X".to_string())],
        ..Default::default()
    };
    let _ = ctx.run_ui(plain_input, |_ui| {
        let mut edited = false;
        handle_editor_key_events(
            &ctx,
            &mut doc,
            &mut interaction,
            "//",
            &mut edited,
            &mut macro_actions,
            false,
        );
        assert!(edited);
    });
    assert!(doc.rope.to_string_lossy().starts_with('X'));
}

#[test]
fn fuzz_word_wrap_partition_and_headless_canvas_with_3m_char_line() {
    // 1. Property test wrap_line_segments across 300 random inputs & widths
    let mut rng = Rng::new(0xABCD_EF01_2345_6789);
    for _ in 0..300 {
        let s = rng.gen_text(600);
        let max_cols = 1 + rng.gen_range(120);
        let tab_size = [2usize, 4, 8][rng.gen_range(3)];
        let segs = wrap_line_segments(&s, max_cols, tab_size);
        let total_chars = s.chars().count();
        assert!(!segs.is_empty());
        assert_eq!(segs[0].0, 0);
        for w in segs.windows(2) {
            assert_eq!(w[0].1, w[1].0, "Segments must be contiguous");
            assert!(w[0].0 < w[0].1, "Non-empty segments required");
        }
        assert_eq!(segs.last().unwrap().1, total_chars);
    }

    // 2. Reproduce 3,322,000-char single line inside headless egui canvas
    //    and verify Word Wrap ON renders fast and actually wraps across multiple rows.
    let huge_line = "abcde fghij ".repeat(276_850); // ~3,322,200 chars on line 0
    let mut doc = Document::from_text(501, "huge_line.txt".into(), &huge_line);
    assert!(doc.rope.len_chars() > 3_320_000);

    let ctx = egui::Context::default();
    let engine = SyntaxEngine::new();
    let mut cache = DocumentSyntaxCache::new(doc.id);
    let mut galleys = LineGalleyCache::default();
    let mut interaction = EditorInteractionState::default();
    let settings = EditorDisplaySettings::default();
    let theme = UiTheme::mariana();
    let search_opts = SearchOptions {
        query: "abcde".into(),
        ..Default::default()
    };

    // Unwrapped frame
    doc.word_wrap = false;
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 600.0))),
        ..Default::default()
    };
    let out_unwrapped = ctx.run_ui(raw.clone(), |ui| {
        let mut fc = false;
        show_editor_canvas(
            ui,
            &mut doc,
            &engine,
            &mut cache,
            &mut galleys,
            &mut interaction,
            Some(&search_opts),
            &settings,
            &theme,
            true,
            &mut fc,
        );
    });

    // Wrapped frame (simulates pressing Alt+Z!)
    doc.word_wrap = true;
    let t0 = Instant::now();
    let out_wrapped = ctx.run_ui(raw, |ui| {
        let mut fc = false;
        show_editor_canvas(
            ui,
            &mut doc,
            &engine,
            &mut cache,
            &mut galleys,
            &mut interaction,
            Some(&search_opts),
            &settings,
            &theme,
            true,
            &mut fc,
        );
    });
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_millis(100),
        "Word-wrapped 3.3M char render too slow: {elapsed:?}"
    );
    // Wrapped frame must generate significantly more paint shapes (multiple wrapped rows) than 1-row unwrapped frame
    assert!(
        out_wrapped.shapes.len() > out_unwrapped.shapes.len() + 5,
        "Word wrap on 3.3M char line did not emit wrapped rows (unwrapped={}, wrapped={})",
        out_unwrapped.shapes.len(),
        out_wrapped.shapes.len()
    );
}

#[test]
fn fuzz_all_keybindings_are_unique_and_conflict_free() {
    use std::collections::{HashMap, HashSet};
    let defs = all_binding_defs();
    let mut ids = HashSet::new();
    let mut combos: HashMap<(bool, bool, bool, String), &'static str> = HashMap::new();

    for def in &defs {
        assert!(ids.insert(def.id), "Duplicate command ID in KeyBindings: {}", def.id);
        if let Some(ref c) = def.default_combo {
            let key = (c.ctrl, c.shift, c.alt, c.key_name.clone());
            if let Some(prev) = combos.insert(key, def.id) {
                panic!(
                    "Default shortcut collision '{}' between '{}' and '{}'",
                    c.display(),
                    prev,
                    def.id
                );
            }
        }
    }
    assert!(defs.len() >= 75, "Expected full keyboard coverage across commands");
}

#[test]
fn fuzz_find_panel_keyboard_toggles_and_replace_all_hotkey() {
    let ctx = egui::Context::default();
    let theme = UiTheme::mariana();
    let mut state = FindPanelState {
        mode: FindPanelMode::Replace,
        ..Default::default()
    };

    let alt_mods = Modifiers { alt: true, ..Default::default() };
    let ctrl_alt_mods = Modifiers { ctrl: true, alt: true, ..Default::default() };

    let toggles = [(Key::R, true), (Key::C, true), (Key::W, true), (Key::L, true)];
    for (k, _) in toggles {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 400.0))),
            events: vec![Event::Key {
                key: k,
                physical_key: Some(k),
                pressed: true,
                repeat: false,
                modifiers: alt_mods,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(raw, |ui| {
            let _ = show_find_panel(ui, &mut state, &theme);
        });
    }
    assert!(state.opts.use_regex, "Alt+R should toggle Regex");
    assert!(state.opts.case_sensitive, "Alt+C should toggle Case Sensitive");
    assert!(state.opts.whole_word, "Alt+W should toggle Whole Word");
    assert!(state.opts.in_selection, "Alt+L should toggle In Selection");

    // Ctrl+Alt+Enter triggers ReplaceAll directly
    let raw_rep_all = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 400.0))),
        events: vec![Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: ctrl_alt_mods,
        }],
        ..Default::default()
    };
    let mut saw_replace_all = false;
    let _ = ctx.run_ui(raw_rep_all, |ui| {
        if matches!(show_find_panel(ui, &mut state, &theme), FindPanelAction::ReplaceAll) {
            saw_replace_all = true;
        }
    });
    assert!(saw_replace_all, "Ctrl+Alt+Enter must trigger ReplaceAll");
}
