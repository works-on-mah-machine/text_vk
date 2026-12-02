use similar::{ChangeTag, TextDiff};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRowKind {
    Equal,
    Removed,
    Added,
    Modified,
}

#[derive(Debug, Clone)]
pub struct DiffRow {
    pub left_line: Option<usize>,
    pub right_line: Option<usize>,
    pub left_text: String,
    pub right_text: String,
    pub kind: DiffRowKind,
}

#[derive(Debug, Clone)]
pub struct LocalDiffView {
    pub left_title: String,
    pub right_title: String,
    pub rows: Vec<DiffRow>,
    pub hunk_rows: Vec<usize>,
    pub current_hunk: usize,
    pub scroll_row: f32,
}

impl LocalDiffView {
    pub fn compute(left_title: String, left_text: &str, right_title: String, right_text: &str) -> Self {
        let diff = TextDiff::from_lines(left_text, right_text);
        let mut rows = Vec::new();
        let mut hunk_rows = Vec::new();

        let mut left_num = 1usize;
        let mut right_num = 1usize;
        let mut pending_deletes: Vec<(usize, String)> = Vec::new();
        let mut pending_inserts: Vec<(usize, String)> = Vec::new();

        let flush_pending = |rows: &mut Vec<DiffRow>,
                             hunk_rows: &mut Vec<usize>,
                             dels: &mut Vec<(usize, String)>,
                             ins: &mut Vec<(usize, String)>| {
            if dels.is_empty() && ins.is_empty() {
                return;
            }
            hunk_rows.push(rows.len());
            let max_len = dels.len().max(ins.len());
            for i in 0..max_len {
                let d = dels.get(i);
                let a = ins.get(i);
                let kind = match (d, a) {
                    (Some(_), Some(_)) => DiffRowKind::Modified,
                    (Some(_), None) => DiffRowKind::Removed,
                    (None, Some(_)) => DiffRowKind::Added,
                    (None, None) => DiffRowKind::Equal,
                };
                rows.push(DiffRow {
                    left_line: d.map(|x| x.0),
                    right_line: a.map(|x| x.0),
                    left_text: d.map(|x| x.1.clone()).unwrap_or_default(),
                    right_text: a.map(|x| x.1.clone()).unwrap_or_default(),
                    kind,
                });
            }
            dels.clear();
            ins.clear();
        };

        for change in diff.iter_all_changes() {
            let line_str = change
                .value()
                .trim_end_matches(&['\r', '\n'][..])
                .to_string();
            match change.tag() {
                ChangeTag::Equal => {
                    flush_pending(&mut rows, &mut hunk_rows, &mut pending_deletes, &mut pending_inserts);
                    rows.push(DiffRow {
                        left_line: Some(left_num),
                        right_line: Some(right_num),
                        left_text: line_str.clone(),
                        right_text: line_str,
                        kind: DiffRowKind::Equal,
                    });
                    left_num += 1;
                    right_num += 1;
                }
                ChangeTag::Delete => {
                    pending_deletes.push((left_num, line_str));
                    left_num += 1;
                }
                ChangeTag::Insert => {
                    pending_inserts.push((right_num, line_str));
                    right_num += 1;
                }
            }
        }
        flush_pending(&mut rows, &mut hunk_rows, &mut pending_deletes, &mut pending_inserts);

        Self {
            left_title,
            right_title,
            rows,
            hunk_rows,
            current_hunk: 0,
            scroll_row: 0.0,
        }
    }

    pub fn next_hunk(&mut self) -> Option<usize> {
        if self.hunk_rows.is_empty() {
            return None;
        }
        self.current_hunk = (self.current_hunk + 1) % self.hunk_rows.len();
        Some(self.hunk_rows[self.current_hunk])
    }

    pub fn prev_hunk(&mut self) -> Option<usize> {
        if self.hunk_rows.is_empty() {
            return None;
        }
        if self.current_hunk == 0 {
            self.current_hunk = self.hunk_rows.len() - 1;
        } else {
            self.current_hunk -= 1;
        }
        Some(self.hunk_rows[self.current_hunk])
    }
}
