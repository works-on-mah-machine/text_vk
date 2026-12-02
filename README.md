<p align="center">
  <img src="assets/icon_256.png" width="96" height="96" alt="Text VK Icon" />
</p>

<h1 align="center">Text VK</h1>

<p align="center">
  <strong>A fast, sleek, 100%-local Rust text &amp; code editor inspired by Sublime Text and Notepad++.</strong><br/>
  <em>Zero telemetry. Zero cloud accounts. Zero Electron. Maximum AI-assisted hubris.</em>
</p>

---

> ### Fair Warning (Read Before Complaining)
> This is a **weekend/hobby side project** brought to life by aggressively prompting an AI coding agent until Rust compiled without crying. Yes, it is proudly **artisanal AI slop**. Somehow, it ended up genuinely fast, surprisingly capable, and comes with an automated fuzz suite—**but if it formats your masterpiece, triggers a cosmic ray, or judges your indentation, you use it entirely at your own risk.**
>
> Released under the **MIT License** — if it breaks, you get to keep both halves.

---

## Why Does This Exist?
Because Notepad++ has unbeatable local utility tools, Sublime Text has unbeatable speed/UX and multi-cursor muscle memory, and neither wanted to be fused together inside a ~12 MB pure-Rust desktop binary.

Where Sublime Text and Notepad++ share a feature, **Sublime's UX wins**. Everything strictly runs **locally**.

---

## What It Can Actually Do

### Speed & Storage Engine
- **Hybrid `Rope` + `Mmap` Piece Table (`ropey` + `memmap2` + `memchr`)**:
  - Files **< 64 MB** load into `ropey::Rope` ($O(\log N)$ edits, ~40–100 µs mid-file edits in large buffers).
  - Files **>= 64 MB** switch automatically to a read-only **Memory-Mapped Piece Table** with SIMD `memchr` background newline checkpointing, opening multi-GB logs without loading gigabytes into RAM.
- **Virtualized Viewport Canvas (`eframe` / `egui` + `glow`)**:
  - Renders only visible rows with an LRU `LineGalleyCache`.
  - Horizontally windows ultra-long lines (millions of chars on a single line) and supports bounded `O(viewport)` **Word Wrap (`Alt+Z`)** even on multi-megabyte single lines.
- **Incremental Syntax Highlighting (`syntect`)**:
  - Checkpointed `.sublime-syntax` grammars, skipping tokenization cleanly on ultra-long (>16k-char) single lines so minified blobs never freeze the UI.
- **Blowup & Hang Guardrails**:
  - Exponential `Replace All` patterns (e.g. replacing `a` with `xaaax` 25 times) abort cleanly at a **64 MB** output guard without corrupting the buffer.
  - Undo history retains a **128 MB** payload budget so bulk edits don't hoard gigabytes of RAM.

### Sublime-Style Editing & Navigation
- **Command Palette (`Ctrl+Shift+P`)** & **Goto Anything (`Ctrl+P` with `@symbol`, `:line`, `#text`)**
- **Goto Symbol (`Ctrl+R`)**, **Goto Line (`Ctrl+G`)**, **Goto Matching Bracket (`Ctrl+M`)**, **Jump Back / Forward (`Alt+-` / `Alt+Shift+-`)**
- **Multi-Cursor & Selections**:
  - `Ctrl+Click` add/remove carets, `Ctrl+Alt+Up/Down` vertical column carets
  - `Ctrl+D` Quick Add Next, `Ctrl+K, Ctrl+D` Skip & Add Next, `Alt+F3` Select All Occurrences
  - `Ctrl+Shift+L` Split Selection into Lines, `Ctrl+L` Expand to Line, `Ctrl+Shift+M` Expand to Brackets
  - `Alt+Drag` / `Middle-Drag` Column Selection
  - Auto-closing pairs `( )`, `[ ]`, `{ }`, `" "`, `' '`, `` ` ` `` with wrap-on-selection
- **Find / Replace / Incremental / Find in Files (`Ctrl+F`, `Ctrl+H`, `Ctrl+I`, `Ctrl+Shift+F`)**:
  - Full Find-bar keyboard loop: `Enter` / `Shift+Enter` (Next/Prev), `Alt+Enter` (Find All), `Ctrl+Alt+Enter` (Replace All), `Alt+R` (Regex), `Alt+C`/`Alt+S` (Case), `Alt+W` (Whole Word), `Alt+L` (In Selection), `Esc` (Close).
- **Multi-Pane Splits (`Alt+Shift+1/2/3/4/5/8`, `F6` focus next pane)**, drag-to-reorder tabs, `Ctrl+Tab` / `Ctrl+1..9`, `Ctrl+Shift+T` reopen closed tab, and **Save / Don't Save / Cancel** prompt on closing dirty tabs.
- **Keyboard-First Everything (`F1` / `Ctrl+K, Ctrl+S`)**:
  - Searchable, live-rebindable Key Bindings UI persisted in `%APPDATA%\TextVK\keybindings.json`.
  - Fuzzy **Syntax Picker (`Ctrl+Alt+Y`)**, **Color Scheme Picker (`Ctrl+K, Ctrl+T`)**, **Minimap**, **Code Folding (`Ctrl+Shift+[` / `]`)**, **Bookmarks (`Ctrl+F2`, `F2`, `Shift+F2`)**, **Distraction Free (`Shift+F11`)**, and **Session Persistence** (`%APPDATA%\TextVK\session.json`).

### Notepad++ Local Power Toolkit
- **Line & Sort Operations**: Asc (case-sensitive & insensitive via `F9` / `Ctrl+F9`), Desc (`Shift+F9`), Numeric (`Alt+F9`), Reverse, Shuffle, Remove Empty/Blank/Duplicate/Consecutive-Duplicate lines (`Alt+Shift+E/L/D/C`).
- **Blank & Case Operations**: Trim Leading/Trailing/Both (`Ctrl+Alt+Space`), TAB↔Space, EOL→Space, LF/CRLF/CR conversion, and `Ctrl+K` Case chords (`Ctrl+K, U/L/P/I` + Sentence / Random case).
- **Column Editor (`Alt+C`)**: Insert repeating text or incrementing Dec/Hex/Oct/Bin numbers across carets.
- **Local Dev Tools**: JSON Pretty/Minify (`Ctrl+Alt+J/M`), Base64 Encode/Decode (`Ctrl+Alt+B` / `Alt+Shift+B`), URL Encode/Decode (`Ctrl+Alt+U` / `Alt+Shift+U`), MD5/SHA-1/SHA-256 Digest (`Ctrl+Alt+G`), Document Summary (`Ctrl+Alt+I`), Character/ASCII Panel (`Ctrl+Alt+A`), Clipboard History Ring (`Ctrl+Shift+V`).
- **Macros (`Ctrl+Shift+R`, `Ctrl+Shift+Q`, `Ctrl+Alt+Q`, `Ctrl+Alt+W`)**: Record, replay once / N times / until EOF, and save named macros.
- **Side-by-Side Local Diff (`Ctrl+Alt+K/X/F`)**: Myers diff vs disk, adjacent tab, or two arbitrary files (`F7` / `Shift+F7` hunk navigation).
- **Style Tokens (`Alt+1..5`, `Alt+0`)**, **Read-Only Hex View (`Ctrl+Alt+H`)**, and **Tail / Monitor Mode (`Ctrl+Alt+T`)**.

---

## Building & Testing

### Requirements
- Rust toolchain (`rustc` + `cargo`, 2021 edition)
- On Windows without Visual Studio Build Tools, works cleanly with **LLVM-MinGW** (`x86_64-pc-windows-gnullvm` + `llvm-windres` for the `.exe` icon).

### Build Release Binary
```bash
cargo build --release
```

### Run Unit, Benchmark & Fuzz/Headless UI Tests
```bash
cargo test --release -- --nocapture
```
Includes:
- **`tests/core_tests.rs`**: Multi-cursor, encodings, EOL, diff, Base64/JSON/Hash/Hex tools, keybindings, dirty close flags, 420k-line benchmark, `MmapStorage` piece-table tests, and exponential Replace-All safety guards.
- **`tests/fuzz_tests.rs`**: Seeded differential edit/undo-redo fuzzing, Replace-All & windowed search invariant fuzzing, shortcut-key leak checks, `wrap_line_segments` partition checks, and headless `egui` rendering tests on 3.3M-char lines.

---

## Disclaimer (Once Again, With Feeling)
No enterprise SLA. No cloud sync. No support hotline. Just Rust, `egui`, `ropey`, `memmap2`, and questionable decisions made in record time. Enjoy!
