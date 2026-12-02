use crate::buffer::Document;
use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone)]
pub struct SymbolEntry {
    pub name: String,
    pub kind: &'static str,
    pub line_1based: usize,
}

static RUST_FN: OnceLock<Regex> = OnceLock::new();
static PY_SYM: OnceLock<Regex> = OnceLock::new();
static JS_SYM: OnceLock<Regex> = OnceLock::new();
static MD_SYM: OnceLock<Regex> = OnceLock::new();
static C_SYM: OnceLock<Regex> = OnceLock::new();

pub fn extract_symbols(doc: &Document) -> Vec<SymbolEntry> {
    let mut out = Vec::new();
    let max_lines = doc.rope.len_lines().min(20_000);

    let r_rust = RUST_FN.get_or_init(|| {
        Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(fn|struct|enum|trait|impl|mod)\s+([A-Za-z_][A-Za-z0-9_:]*)").unwrap()
    });
    let r_py = PY_SYM.get_or_init(|| {
        Regex::new(r"^\s*(?:async\s+)?(def|class)\s+([A-Za-z_][A-Za-z0-9_]*)").unwrap()
    });
    let r_js = JS_SYM.get_or_init(|| {
        Regex::new(r"^\s*(?:export\s+)?(?:async\s+)?(function|class|interface|type)\s+([A-Za-z_$][A-Za-z0-9_$]*)").unwrap()
    });
    let r_md = MD_SYM.get_or_init(|| Regex::new(r"^(#{1,6})\s+(.+)$").unwrap());
    let r_c = C_SYM.get_or_init(|| {
        Regex::new(r"^[A-Za-z_][A-Za-z0-9_:*&\s]+\s+([A-Za-z_][A-Za-z0-9_]*)\s*\([^;]*\)\s*\{?\s*$").unwrap()
    });

    let ext = doc
        .path
        .as_deref()
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    for i in 0..max_lines {
        let line = doc.rope.line_string(i);
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.trim().is_empty() {
            continue;
        }
        if ext == "md" || ext == "markdown" {
            if let Some(c) = r_md.captures(trimmed) {
                out.push(SymbolEntry {
                    name: format!("{} {}", &c[1], c[2].trim()),
                    kind: "heading",
                    line_1based: i + 1,
                });
            }
            continue;
        }
        if let Some(c) = r_rust.captures(trimmed) {
            let kind = match &c[1] {
                "fn" => "fn",
                "struct" => "struct",
                "enum" => "enum",
                "trait" => "trait",
                "impl" => "impl",
                _ => "mod",
            };
            out.push(SymbolEntry {
                name: c[2].to_string(),
                kind,
                line_1based: i + 1,
            });
            continue;
        }
        if let Some(c) = r_py.captures(trimmed) {
            out.push(SymbolEntry {
                name: c[2].to_string(),
                kind: if &c[1] == "class" { "class" } else { "def" },
                line_1based: i + 1,
            });
            continue;
        }
        if let Some(c) = r_js.captures(trimmed) {
            out.push(SymbolEntry {
                name: c[2].to_string(),
                kind: match &c[1] {
                    "class" => "class",
                    "interface" => "interface",
                    "type" => "type",
                    _ => "fn",
                },
                line_1based: i + 1,
            });
            continue;
        }
        if matches!(ext.as_str(), "c" | "cpp" | "cc" | "h" | "hpp" | "java" | "cs" | "go") {
            if let Some(c) = r_c.captures(trimmed) {
                let name = c[1].to_string();
                if !matches!(name.as_str(), "if" | "for" | "while" | "switch" | "catch") {
                    out.push(SymbolEntry {
                        name,
                        kind: "fn",
                        line_1based: i + 1,
                    });
                }
            }
        }
    }
    out
}
