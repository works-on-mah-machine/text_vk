use std::collections::HashMap;
use std::fs;
use std::time::{Duration, Instant};
use eframe::egui::{self, Key};
use text_vk::keybindings::{all_binding_defs, KeyBindings, KeyCombo};
use text_vk::buffer::edit_ops::{CaseMode, SortMode};
use text_vk::buffer::selection::{find_matching_bracket, Region, SelectionSet};
use text_vk::buffer::storage::TextStorage;
use text_vk::buffer::{decode_bytes, encode_text, Document, EolKind, TextEncoding};
use text_vk::diff::{DiffRowKind, LocalDiffView};
use text_vk::search::{
    find_all_matches, find_matches_in_char_range, find_next_in_doc, replace_in_folder,
    SearchOptions,
};
use text_vk::syntax::{DocumentSyntaxCache, SyntaxEngine};
use text_vk::tools::{
    base64_decode, base64_encode, compute_hashes, format_hex_line, json_minify, json_pretty,
    url_decode, url_encode,
};
use text_vk::ui::overlays::{format_column_number, ColumnEditorConfig, NumberBase};

#[test]
fn test_multicursor_quick_add_and_edit_undo() {
    let mut doc = Document::from_text(1, "test.rs".into(), "let foo = 1;\nlet foo = 2;\nlet foo = 3;");
    doc.selection = SelectionSet::caret(5);
    assert!(doc.selection.quick_add_next(&doc.rope));
    assert!(doc.selection.quick_add_next(&doc.rope));
    assert!(doc.selection.quick_add_next(&doc.rope));
    assert_eq!(doc.selection.len(), 3);

    doc.insert_text_smart("bar");
    assert_eq!(
        doc.rope.to_string_lossy(),
        "let bar = 1;\nlet bar = 2;\nlet bar = 3;"
    );

    assert!(doc.undo());
    assert_eq!(
        doc.rope.to_string_lossy(),
        "let foo = 1;\nlet foo = 2;\nlet foo = 3;"
    );
    assert!(doc.redo());
    assert_eq!(
        doc.rope.to_string_lossy(),
        "let bar = 1;\nlet bar = 2;\nlet bar = 3;"
    );
}

#[test]
fn test_sublime_wrap_selection_and_split_lines() {
    let mut doc = Document::from_text(1, "a.txt".into(), "alpha\nbeta\ngamma");
    doc.selection = SelectionSet::single(0, doc.rope.len_chars());
    doc.selection.split_into_lines(&doc.rope);
    assert_eq!(doc.selection.len(), 3);

    doc.insert_text_smart("\"");
    assert_eq!(doc.rope.to_string_lossy(), "\"alpha\"\n\"beta\"\n\"gamma\"");
}

#[test]
fn test_column_selection_and_insert() {
    let mut doc = Document::from_text(1, "col.txt".into(), "aaaa\nbbbb\ncccc");
    doc.selection.set_column_selection(&doc.rope, 0, 2, 2, 2);
    assert_eq!(doc.selection.len(), 3);
    doc.insert_text_smart("X");
    assert_eq!(doc.rope.to_string_lossy(), "aaXaa\nbbXbb\nccXcc");
}

#[test]
fn test_notepadpp_line_blank_case_sort_ops() {
    let mut doc = Document::from_text(1, "ops.txt".into(), "b\n\na\n  \nb\n10\n2");
    doc.remove_empty_lines(true);
    assert_eq!(doc.rope.to_string_lossy(), "b\na\nb\n10\n2");

    doc.remove_duplicate_lines(false);
    assert_eq!(doc.rope.to_string_lossy(), "b\na\n10\n2");

    doc.sort_lines(SortMode::AscInsensitive);
    assert_eq!(doc.rope.to_string_lossy(), "10\n2\na\nb");

    doc.sort_lines(SortMode::NumericAsc);
    assert_eq!(doc.rope.to_string_lossy(), "2\n10\na\nb");

    doc.selection = SelectionSet::single(0, doc.rope.len_chars());
    doc.transform_case(CaseMode::Upper);
    assert_eq!(doc.rope.to_string_lossy(), "2\n10\nA\nB");
}

#[test]
fn test_encodings_and_eol_conversion() {
    let text = "Hello\nWorld\nCafé";
    for enc in [
        TextEncoding::Utf8,
        TextEncoding::Utf8Bom,
        TextEncoding::Utf16Le,
        TextEncoding::Utf16Be,
    ] {
        let bytes = encode_text(text, enc);
        let (decoded, detected) = decode_bytes(&bytes);
        assert_eq!(decoded, text);
        assert_eq!(detected, enc);
    }

    let mut doc = Document::from_text(1, "eol.txt".into(), "one\ntwo\nthree");
    doc.convert_eol(EolKind::Crlf);
    assert_eq!(doc.rope.to_string_lossy(), "one\r\ntwo\r\nthree");
}

#[test]
fn test_search_replace_and_diff() {
    let mut doc = Document::from_text(1, "s.txt".into(), "foo1 foo2 bar foo3");
    let opts = SearchOptions {
        query: r"foo(\d)".into(),
        replace: "baz$1".into(),
        use_regex: true,
        ..Default::default()
    };
    let matches = find_all_matches(&doc, &opts, 100).unwrap();
    assert_eq!(matches.len(), 3);
    assert!(find_next_in_doc(&mut doc, &opts, true).unwrap().is_some());

    let count = doc
        .replace_all_text(&opts.query, &opts.replace, false, false, true, false)
        .unwrap();
    assert_eq!(count, 3);
    assert_eq!(doc.rope.to_string_lossy(), "baz1 baz2 bar baz3");

    let diff = LocalDiffView::compute("L".into(), "a\nb\nc\n", "R".into(), "a\nx\nc\nd\n");
    assert_eq!(diff.hunk_rows.len(), 2);
    assert!(diff.rows.iter().any(|r| r.kind == DiffRowKind::Modified));
    assert!(diff.rows.iter().any(|r| r.kind == DiffRowKind::Added));
}

#[test]
fn test_tools_hash_base64_url_json_hex() {
    let h = compute_hashes(b"abc");
    assert_eq!(h.md5, "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(h.sha1, "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(
        h.sha256,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let b64 = base64_encode("Text VK!");
    assert_eq!(base64_decode(&b64).unwrap(), "Text VK!");

    let u = url_encode("hello world&a=1");
    assert_eq!(url_decode(&u).unwrap(), "hello world&a=1");

    let pretty = json_pretty(r#"{"a":1,"b":[2,3]}"#).unwrap();
    assert!(pretty.contains('\n'));
    assert_eq!(json_minify(&pretty).unwrap(), r#"{"a":1,"b":[2,3]}"#);

    let hex = format_hex_line(0, b"Hello");
    assert!(hex.starts_with("00000000  48 65 6C 6C 6F"));
    assert!(hex.contains("|Hello           |"));
}

#[test]
fn test_base64_selection_with_surrounding_text_and_multicursor() {
    let encoded = base64_encode("hello world");
    let full = format!("prefix {encoded} suffix {encoded} end");
    let mut doc = Document::from_text(1, "b64.txt".into(), &full);

    let start = "prefix ".chars().count();
    let end = start + encoded.chars().count();
    doc.selection = SelectionSet::single(start, end);
    let sel = doc.selected_text();
    let decoded = base64_decode(&sel).unwrap();
    assert_eq!(decoded, "hello world");
    doc.apply_edits(vec![(start, end, decoded)], None, None);
    assert_eq!(
        doc.rope.to_string_lossy(),
        format!("prefix hello world suffix {encoded} end")
    );
}

#[test]
fn test_comments_bookmarks_folding_symbols_blanks_and_brackets() {
    let src = "fn alpha() {\n    let x = (1 + 2);\n}\n\nfn beta() {\n    let y = 2;\n}\n";
    let mut doc = Document::from_text(2, "main.rs".into(), src);

    let syms = text_vk::syntax::symbols::extract_symbols(&doc);
    assert_eq!(syms.len(), 2);
    assert_eq!(syms[0].name, "alpha");
    assert_eq!(syms[1].name, "beta");

    // Bracket match
    assert_eq!(find_matching_bracket(&doc.rope, 11), Some(34));

    doc.toggle_bookmark(0);
    doc.toggle_bookmark(4);
    assert_eq!(doc.next_bookmark(0), Some(4));
    assert_eq!(doc.prev_bookmark(4), Some(0));

    assert_eq!(doc.fold_end_line(0), Some(2));
    doc.toggle_fold_at(0);
    assert!(doc.folded_lines.contains(&0));

    // Line comment
    doc.selection = SelectionSet::single(0, doc.rope.line_to_char(1));
    doc.toggle_line_comment("//");
    assert!(doc.rope.to_string_lossy().starts_with("// fn alpha()"));
    doc.toggle_line_comment("//");
    assert!(doc.rope.to_string_lossy().starts_with("fn alpha()"));

    // Block comment
    doc.selection = SelectionSet::single(0, 10);
    doc.toggle_block_comment("/*", "*/");
    assert!(doc.rope.to_string_lossy().starts_with("/* fn alpha() */"));
    doc.toggle_block_comment("/*", "*/");
    assert!(doc.rope.to_string_lossy().starts_with("fn alpha()"));

    let mut bdoc = Document::from_text(3, "blanks.txt".into(), "    indented   \n\ttabbed  ");
    bdoc.trim_whitespace(false, true);
    assert_eq!(bdoc.rope.to_string_lossy(), "    indented\n\ttabbed");
    bdoc.spaces_to_tabs(true);
    assert_eq!(bdoc.rope.to_string_lossy(), "\tindented\n\ttabbed");
    bdoc.tabs_to_spaces();
    assert_eq!(bdoc.rope.to_string_lossy(), "    indented\n    tabbed");
}

#[test]
fn test_column_number_formatting_and_replace_in_files() {
    let mut cfg = ColumnEditorConfig::default();
    cfg.base = NumberBase::Hex;
    cfg.leading_zeros = true;
    cfg.pad_width = 4;
    assert_eq!(format_column_number(26, &cfg), "001A");

    let tmp_dir = std::env::temp_dir().join("text_vk_replace_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    let f1 = tmp_dir.join("a.txt");
    let f2 = tmp_dir.join("b.txt");
    fs::write(&f1, "hello old_token\n").unwrap();
    fs::write(&f2, "old_token and old_token\n").unwrap();

    let opts = SearchOptions {
        query: "old_token".into(),
        replace: "new_token".into(),
        ..Default::default()
    };
    let sum = replace_in_folder(&tmp_dir, &opts).unwrap();
    assert_eq!(sum.files_modified, 2);
    assert_eq!(sum.total_replacements, 3);
    assert_eq!(fs::read_to_string(&f1).unwrap(), "hello new_token\n");
    assert_eq!(fs::read_to_string(&f2).unwrap(), "new_token and new_token\n");
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_mmap_piece_table_edit_search_save_and_hex() {
    let tmp_dir = std::env::temp_dir().join("text_vk_mmap_test");
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir).unwrap();
    let file_path = tmp_dir.join("big_mmap.log");

    // Build ~5 MB test file (large enough to exceed SYNC_PREFIX_BYTES=4MB and exercise background indexer!)
    let mut content = String::with_capacity(5_200_000);
    for i in 0..100_000usize {
        content.push_str(&format!("line_{i:06} payload_value_{i}\n"));
    }
    content.push_str("NEEDLE_AT_THE_END\n");
    fs::write(&file_path, &content).unwrap();

    let mut doc = Document::open_mmap_forced(42, &file_path).unwrap();
    assert!(doc.rope.is_mmap());
    while doc.rope.is_indexing() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(doc.rope.len_lines(), 100_002);

    // Chunked search on mmap storage
    let opts = SearchOptions {
        query: "NEEDLE_AT_THE_END".into(),
        ..Default::default()
    };
    let found = find_next_in_doc(&mut doc, &opts, true).unwrap();
    assert!(found.is_some());

    // Piece-table mid-file insert & undo/redo
    let mid_char = doc.rope.line_to_char(50_000);
    doc.selection = SelectionSet::caret(mid_char);
    doc.insert_text_smart("INSERTED_IN_MMAP\n");
    assert_eq!(doc.rope.len_lines(), 100_003);
    assert!(doc.rope.line_string(50_000).starts_with("INSERTED_IN_MMAP"));

    assert!(doc.undo());
    assert_eq!(doc.rope.len_lines(), 100_002);
    assert!(doc.redo());
    assert_eq!(doc.rope.len_lines(), 100_003);

    // O(1) byte slice for Hex View
    let head_bytes = doc.rope.byte_slice_bytes(0, 11);
    assert_eq!(&head_bytes, b"line_000000");

    // Save replacing mapped file safely on Windows
    doc.save_to_disk(None).unwrap();
    let reloaded = Document::open_mmap_forced(43, &file_path).unwrap();
    if let TextStorage::Mmap(mut m) = reloaded.rope {
        m.ensure_indexed();
        assert!(m.line_string(50_000).starts_with("INSERTED_IN_MMAP"));
    } else {
        panic!("expected mmap storage");
    }

    drop(doc);
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_large_file_load_and_viewport_syntax_speed() {
    let line = "fn compute_value(idx: usize) -> usize { idx * 2 + 1 }\n";
    let mut big = String::with_capacity(line.len() * 420_000);
    for _ in 0..420_000 {
        big.push_str(line);
    }

    let t0 = Instant::now();
    let mut doc = Document::from_text(99, "huge.rs".into(), &big);
    let load_ms = t0.elapsed().as_millis();
    assert!(doc.is_large_file);

    let t1 = Instant::now();
    let pos = doc.rope.line_to_char(200_000);
    doc.selection = SelectionSet::regions_single_caret(pos);
    doc.insert_text_smart("// fast\n");
    let edit_us = t1.elapsed().as_micros();

    let engine = SyntaxEngine::new();
    let mut cache = DocumentSyntaxCache::new(doc.id);
    let t2 = Instant::now();
    let spans = cache.highlight_range(
        &doc,
        &engine,
        350_000,
        350_060,
        eframe::egui::Color32::WHITE,
    );
    let hl_ms = t2.elapsed().as_millis();
    assert_eq!(spans.len(), 60);
    println!("Benchmark: load={load_ms}ms, mid_edit={edit_us}us, viewport_hl={hl_ms}ms");
    assert!(hl_ms < 500, "Viewport highlight too slow: {hl_ms}ms");
}

#[test]
fn test_keybindings_defaults_matching_and_windows_aliases() {
    let kb = KeyBindings {
        defs: all_binding_defs(),
        overrides: HashMap::new(),
    };
    let ctrl = egui::Modifiers { ctrl: true, ..Default::default() };
    let ctrl_shift = egui::Modifiers { ctrl: true, shift: true, ..Default::default() };

    assert_eq!(kb.shortcut_label("file_save"), "Ctrl+S");
    assert_eq!(kb.shortcut_label("pref_keybindings"), "F1");
    assert_eq!(kb.find_match(Key::S, ctrl, false), Some("file_save"));
    assert_eq!(kb.find_match(Key::Z, ctrl, false), None); // editor_only
    assert_eq!(kb.find_match(Key::Z, ctrl, true), Some("edit_undo"));

    // Windows Slash/Questionmark and Equals/Plus aliases
    assert_eq!(kb.find_match(Key::Questionmark, ctrl_shift, true), Some("edit_block_comment"));
    assert_eq!(kb.find_match(Key::Plus, ctrl, false), Some("view_zoom_in"));

    // Non-destructive in-memory override & conflict check
    let mut kb2 = kb.clone();
    kb2.overrides.insert("file_save".into(), Some(KeyCombo::new(true, false, false, Key::K)));
    assert_eq!(kb2.shortcut_label("file_save"), "Ctrl+K");
    assert_eq!(kb2.find_match(Key::K, ctrl, true), Some("file_save"));
    assert_eq!(kb2.find_match(Key::S, ctrl, true), None);
}

#[test]
fn test_dirty_flag_transitions_for_close_prompt() {
    let mut untitled = Document::new_untitled(1, "untitled".into());
    assert!(!untitled.is_dirty());
    untitled.insert_text_smart("unsaved text");
    assert!(untitled.is_dirty());

    let tmp_dir = std::env::temp_dir().join("text_vk_dirty_test");
    fs::create_dir_all(&tmp_dir).unwrap();
    let p = tmp_dir.join("note.txt");
    untitled.save_to_disk(Some(&p)).unwrap();
    assert!(!untitled.is_dirty());

    untitled.insert_text_smart(" more");
    assert!(untitled.is_dirty());
    drop(untitled);
    let _ = fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_exponential_replace_all_safety_and_long_line_perf() {
    let mut doc = Document::from_text(
        77,
        "blowup.rs".into(),
        "alpha beta gamma delta\nalpha beta gamma delta\nalpha beta gamma delta",
    );
    assert!(!doc.is_large_file);

    let mut aborted = false;
    let t0 = Instant::now();
    let mut pre_abort_bytes = 0usize;
    let mut pre_abort_prefix = String::new();
    for _ in 0..30 {
        let cur_bytes = doc.rope.len_bytes();
        let cur_prefix = doc.rope.slice_string(0, 20.min(doc.rope.len_chars()));
        match doc.replace_all_text("a", "xxaaaxxxaax", true, false, false, false) {
            Ok(_) => {}
            Err(msg) => {
                assert!(msg.contains("MB limit"));
                pre_abort_bytes = cur_bytes;
                pre_abort_prefix = cur_prefix;
                aborted = true;
                break;
            }
        }
    }
    let elapsed = t0.elapsed();
    assert!(aborted, "Exponential Replace All should hit the 64 MB safety guard");
    assert_eq!(doc.rope.len_bytes(), pre_abort_bytes, "Aborted Replace All must not alter document");
    assert_eq!(doc.rope.slice_string(0, 20), pre_abort_prefix);
    assert!(doc.rope.len_bytes() <= Document::MAX_REPLACE_ALL_BYTES);
    assert!(elapsed < Duration::from_secs(3), "Replace All loop took too long: {elapsed:?}");

    // Also verify dynamic is_large_file threshold crossing (> 20 MB) on repeated growth
    let mut big_grow = Document::from_text(78, "grow.rs".into(), &"alpha ".repeat(1_200_000));
    assert!(!big_grow.is_large_file);
    big_grow
        .replace_all_text("alpha", "alpha_alpha_alpha_alpha", true, false, false, false)
        .unwrap();
    assert!(big_grow.rope.len_bytes() >= 20 * 1024 * 1024);
    assert!(big_grow.is_large_file, "is_large_file must engage dynamically as buffer grows");

    // Viewport syntax highlight & match highlight on giant single-line buffer must remain instant
    // AND must never return Some(empty vec) which would render as blank whitespace.
    let engine = SyntaxEngine::new();
    let mut cache = DocumentSyntaxCache::new(big_grow.id);
    let t1 = Instant::now();
    let spans = cache.highlight_range(&big_grow, &engine, 0, 1, eframe::egui::Color32::WHITE);
    let hl_elapsed = t1.elapsed();
    assert!(spans.get(&0).is_none(), "Skipped ultra-long line must omit entry rather than empty spans");
    assert!(hl_elapsed < Duration::from_millis(250), "Giant single line syntax stalled: {hl_elapsed:?}");

    let opts = SearchOptions {
        query: "alpha".into(),
        ..Default::default()
    };
    let t2 = Instant::now();
    let m = find_matches_in_char_range(&big_grow, &opts, 0, 4096, 200).unwrap();
    let search_elapsed = t2.elapsed();
    assert!(!m.is_empty());
    assert!(search_elapsed < Duration::from_millis(250), "Windowed match highlight stalled: {search_elapsed:?}");
}

trait SelectionTestExt {
    fn regions_single_caret(pos: usize) -> SelectionSet;
}
impl SelectionTestExt for SelectionSet {
    fn regions_single_caret(pos: usize) -> SelectionSet {
        SelectionSet {
            regions: vec![Region::caret(pos)],
            primary: 0,
        }
    }
}
