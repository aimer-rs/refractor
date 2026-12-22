//! Line-level and inline word-level diff model, plus display projections for side-by-side and
//! unified diff views.

pub mod word;

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use self::word::{EditOp, inline_diff, intern_str, myers_diff};

/// Number of unchanged context lines kept above and below each hunk when unchanged regions are
/// collapsed.
pub const COLLAPSE_CONTEXT_LINES: usize = 3;

/// Maximum Myers edit distance for line-level diffs; beyond this threshold the changed window
/// degrades to a single Modified hunk so huge generated diffs never stall the UI.
const MAX_LINE_D: usize = 4096;

/// What kind of change a [`DiffHunk`] represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkKind {
    /// Lines present only on the right (inserted). `left_range` is empty (`pos..pos`).
    Added,
    /// Lines present only on the left (deleted). `right_range` is empty (`pos..pos`).
    Deleted,
    /// Lines on both sides that differ. Both ranges are non-empty.
    Modified,
}

/// One contiguous region of differences between the left and right texts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    pub kind: HunkKind,
    /// 0-based line range in [`FileDiff::left_lines`].
    pub left_range: Range<usize>,
    /// 0-based line range in [`FileDiff::right_lines`].
    pub right_range: Range<usize>,
    /// Inline changed byte ranges per left line (indexed by `line - left_range.start`).
    pub left_inline: Vec<Vec<Range<usize>>>,
    /// Inline changed byte ranges per right line (indexed by `line - right_range.start`).
    pub right_inline: Vec<Vec<Range<usize>>>,
}

/// The complete diff between two versions of a text file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiff {
    pub left_lines: Vec<String>,
    pub right_lines: Vec<String>,
    pub hunks: Vec<DiffHunk>,
    /// O(1) lookup from 0-based left line index to its owning hunk index, if any.
    pub left_line_hunk: Vec<Option<usize>>,
    /// O(1) lookup from 0-based right line index to its owning hunk index, if any.
    pub right_line_hunk: Vec<Option<usize>>,
}

impl FileDiff {
    /// Computes the line-level and inline word-level diff between `left` and `right`.
    pub fn compute(left: &str, right: &str) -> Self {
        let left_lines = split_lines(left);
        let right_lines = split_lines(right);

        let hunks = line_hunks(&left_lines, &right_lines);

        let mut left_line_hunk = vec![None; left_lines.len()];
        let mut right_line_hunk = vec![None; right_lines.len()];
        for (hunk_idx, hunk) in hunks.iter().enumerate() {
            left_line_hunk[hunk.left_range.clone()].fill(Some(hunk_idx));
            right_line_hunk[hunk.right_range.clone()].fill(Some(hunk_idx));
        }

        Self {
            left_lines,
            right_lines,
            hunks,
            left_line_hunk,
            right_line_hunk,
        }
    }

    /// Number of difference hunks.
    pub fn difference_count(&self) -> usize {
        self.hunks.len()
    }

    /// Inline changed byte ranges for 0-based `left_line`, if it belongs to a modified hunk.
    pub fn left_inline_for(&self, left_line: usize) -> &[Range<usize>] {
        let Some(hunk_idx) = self
            .left_line_hunk
            .get(left_line)
            .copied()
            .flatten()
        else {
            return &[];
        };
        let hunk = &self.hunks[hunk_idx];
        hunk.left_inline
            .get(left_line - hunk.left_range.start)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Inline changed byte ranges for 0-based `right_line`, if it belongs to a modified hunk.
    pub fn right_inline_for(&self, right_line: usize) -> &[Range<usize>] {
        let Some(hunk_idx) = self
            .right_line_hunk
            .get(right_line)
            .copied()
            .flatten()
        else {
            return &[];
        };
        let hunk = &self.hunks[hunk_idx];
        hunk.right_inline
            .get(right_line - hunk.right_range.start)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Builds the side-by-side display projection with optional collapsed unchanged regions.
    pub fn side_by_side_layout(
        &self,
        collapse_unchanged: bool,
        expanded_blocks: &HashSet<usize>,
    ) -> SideBySideLayout {
        let mut left_rows = Vec::with_capacity(self.left_lines.len());
        let mut right_rows = Vec::with_capacity(self.right_lines.len());
        let mut hunk_display = Vec::with_capacity(self.hunks.len());
        let mut anchors = vec![ScrollAnchor {
            master: 0.0,
            left: 0.0,
            right: 0.0,
        }];

        let mut l_pos = 0;
        let mut r_pos = 0;
        let mut block_idx = 0;

        for (hunk_idx, hunk) in self.hunks.iter().enumerate() {
            let eq_len = hunk.left_range.start - l_pos;
            debug_assert_eq!(eq_len, hunk.right_range.start - r_pos);
            let is_first = hunk_idx == 0;
            push_equal_side_by_side(
                &mut left_rows,
                &mut right_rows,
                l_pos,
                r_pos,
                eq_len,
                is_first,
                false,
                collapse_unchanged,
                expanded_blocks,
                &mut block_idx,
            );
            let l_disp_start = left_rows.len();
            let r_disp_start = right_rows.len();
            let master_start = push_anchor(&mut anchors, l_disp_start as f32, r_disp_start as f32);

            for l in hunk.left_range.clone() {
                left_rows.push(PaneRow::Line(l));
            }
            for r in hunk.right_range.clone() {
                right_rows.push(PaneRow::Line(r));
            }
            l_pos = hunk.left_range.end;
            r_pos = hunk.right_range.end;

            let l_disp_end = left_rows.len();
            let r_disp_end = right_rows.len();
            push_anchor(&mut anchors, l_disp_end as f32, r_disp_end as f32);

            hunk_display.push(HunkDisplayRange {
                hunk_idx,
                left: l_disp_start..l_disp_end,
                right: r_disp_start..r_disp_end,
                master_start,
            });
        }

        let tail_len = self.left_lines.len() - l_pos;
        debug_assert_eq!(tail_len, self.right_lines.len() - r_pos);
        push_equal_side_by_side(
            &mut left_rows,
            &mut right_rows,
            l_pos,
            r_pos,
            tail_len,
            self.hunks.is_empty(),
            true,
            collapse_unchanged,
            expanded_blocks,
            &mut block_idx,
        );

        push_anchor(
            &mut anchors,
            left_rows.len() as f32,
            right_rows.len() as f32,
        );
        let master_rows = anchors.last().map(|a| a.master).unwrap_or(0.0);

        SideBySideLayout {
            left_rows,
            right_rows,
            hunks: hunk_display,
            anchors,
            master_rows,
        }
    }

    /// Builds the unified (single-column) display projection with optional collapsed unchanged
    /// regions.
    pub fn unified_layout(
        &self,
        collapse_unchanged: bool,
        expanded_blocks: &HashSet<usize>,
    ) -> UnifiedLayout {
        let mut rows = Vec::with_capacity(
            self.left_lines
                .len()
                .max(self.right_lines.len()),
        );
        let mut hunk_starts = Vec::with_capacity(self.hunks.len());

        let mut l_pos = 0;
        let mut r_pos = 0;
        let mut block_idx = 0;

        for (hunk_idx, hunk) in self.hunks.iter().enumerate() {
            let eq_len = hunk.left_range.start - l_pos;
            push_equal_unified(
                &mut rows,
                l_pos,
                r_pos,
                eq_len,
                hunk_idx == 0,
                false,
                collapse_unchanged,
                expanded_blocks,
                &mut block_idx,
            );
            hunk_starts.push(rows.len());
            for l in hunk.left_range.clone() {
                rows.push(UnifiedRow::Deleted {
                    left_line: l,
                    hunk_idx,
                });
            }
            for r in hunk.right_range.clone() {
                rows.push(UnifiedRow::Added {
                    right_line: r,
                    hunk_idx,
                });
            }
            l_pos = hunk.left_range.end;
            r_pos = hunk.right_range.end;
        }

        let tail_len = self.left_lines.len() - l_pos;
        push_equal_unified(
            &mut rows,
            l_pos,
            r_pos,
            tail_len,
            self.hunks.is_empty(),
            true,
            collapse_unchanged,
            expanded_blocks,
            &mut block_idx,
        );

        UnifiedLayout { rows, hunk_starts }
    }
}

/// One row displayed in either the left or right pane of a side-by-side diff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneRow {
    /// A 0-based line index into `left_lines` or `right_lines`.
    Line(usize),
    /// A collapsed unchanged region that can be clicked to expand.
    Collapsed {
        block_idx: usize,
        hidden_count: usize,
    },
}

/// Display row ranges of one [`DiffHunk`] in a [`SideBySideLayout`].
#[derive(Clone, Debug, PartialEq)]
pub struct HunkDisplayRange {
    pub hunk_idx: usize,
    pub left: Range<usize>,
    pub right: Range<usize>,
    pub master_start: f32,
}

/// A piecewise-linear scroll synchronization anchor between left and right display rows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollAnchor {
    pub master: f32,
    pub left: f32,
    pub right: f32,
}

/// Side-by-side display projection and synchronized scroll mapping.
#[derive(Clone, Debug)]
pub struct SideBySideLayout {
    pub left_rows: Vec<PaneRow>,
    pub right_rows: Vec<PaneRow>,
    pub hunks: Vec<HunkDisplayRange>,
    pub anchors: Vec<ScrollAnchor>,
    /// Total height in virtual master rows, advancing by `max(delta_left, delta_right)` per
    /// segment so neither pane scrolls faster than 1:1 and both always reach their final line.
    pub master_rows: f32,
}

impl SideBySideLayout {
    /// Maps a virtual `master_row` scroll position to `(left_top_row, right_top_row)`.
    pub fn map_scroll(&self, master_row: f32) -> (f32, f32) {
        if self.anchors.is_empty() {
            return (0.0, 0.0);
        }
        if master_row <= 0.0 {
            return (0.0, 0.0);
        }
        let last = self.anchors.last().expect("anchors non-empty");
        if master_row >= last.master {
            let extra = master_row - last.master;
            return (last.left + extra, last.right + extra);
        }

        // Binary search for the anchor segment containing `master_row`.
        let idx = self
            .anchors
            .partition_point(|a| a.master <= master_row)
            .saturating_sub(1);
        let a0 = self.anchors[idx];
        let a1 = self.anchors[(idx + 1).min(self.anchors.len() - 1)];
        let span = a1.master - a0.master;
        if span <= f32::EPSILON {
            return (a0.left, a0.right);
        }
        let t = ((master_row - a0.master) / span).clamp(0.0, 1.0);
        (
            a0.left + t * (a1.left - a0.left),
            a0.right + t * (a1.right - a0.right),
        )
    }

    /// Returns the master row position of hunk `hunk_idx`'s start.
    pub fn hunk_master_row(&self, hunk_idx: usize) -> Option<f32> {
        self.hunks.get(hunk_idx).map(|h| h.master_start)
    }
}

/// One row in a unified (single-column) diff view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnifiedRow {
    Context {
        left_line: usize,
        right_line: usize,
    },
    Deleted {
        left_line: usize,
        hunk_idx: usize,
    },
    Added {
        right_line: usize,
        hunk_idx: usize,
    },
    Collapsed {
        block_idx: usize,
        hidden_count: usize,
    },
}

/// Unified display projection.
#[derive(Clone, Debug)]
pub struct UnifiedLayout {
    pub rows: Vec<UnifiedRow>,
    /// Start row index in `rows` for each hunk.
    pub hunk_starts: Vec<usize>,
}

fn push_anchor(anchors: &mut Vec<ScrollAnchor>, left: f32, right: f32) -> f32 {
    let master = match anchors.last() {
        Some(last) => {
            let dl = (left - last.left).max(0.0);
            let dr = (right - last.right).max(0.0);
            last.master + dl.max(dr)
        }
        None => left.max(right),
    };
    if let Some(last) = anchors.last()
        && (last.master - master).abs() <= f32::EPSILON
    {
        return last.master;
    }
    anchors.push(ScrollAnchor {
        master,
        left,
        right,
    });
    master
}

#[allow(clippy::too_many_arguments)]
fn push_equal_side_by_side(
    left_rows: &mut Vec<PaneRow>,
    right_rows: &mut Vec<PaneRow>,
    l_start: usize,
    r_start: usize,
    len: usize,
    is_leading: bool,
    is_trailing: bool,
    collapse: bool,
    expanded: &HashSet<usize>,
    block_idx: &mut usize,
) {
    if len == 0 {
        return;
    }
    let keep_top = if is_leading {
        0
    } else {
        COLLAPSE_CONTEXT_LINES
    };
    let keep_bot = if is_trailing {
        0
    } else {
        COLLAPSE_CONTEXT_LINES
    };
    let min_collapsible = keep_top + keep_bot + 2;

    if !collapse || len < min_collapsible {
        for i in 0..len {
            left_rows.push(PaneRow::Line(l_start + i));
            right_rows.push(PaneRow::Line(r_start + i));
        }
        return;
    }

    let id = *block_idx;
    *block_idx += 1;
    if expanded.contains(&id) {
        for i in 0..len {
            left_rows.push(PaneRow::Line(l_start + i));
            right_rows.push(PaneRow::Line(r_start + i));
        }
        return;
    }

    for i in 0..keep_top {
        left_rows.push(PaneRow::Line(l_start + i));
        right_rows.push(PaneRow::Line(r_start + i));
    }
    let hidden_count = len - keep_top - keep_bot;
    let collapsed = PaneRow::Collapsed {
        block_idx: id,
        hidden_count,
    };
    left_rows.push(collapsed);
    right_rows.push(collapsed);
    for i in (len - keep_bot)..len {
        left_rows.push(PaneRow::Line(l_start + i));
        right_rows.push(PaneRow::Line(r_start + i));
    }
}

#[allow(clippy::too_many_arguments)]
fn push_equal_unified(
    rows: &mut Vec<UnifiedRow>,
    l_start: usize,
    r_start: usize,
    len: usize,
    is_leading: bool,
    is_trailing: bool,
    collapse: bool,
    expanded: &HashSet<usize>,
    block_idx: &mut usize,
) {
    if len == 0 {
        return;
    }
    let keep_top = if is_leading {
        0
    } else {
        COLLAPSE_CONTEXT_LINES
    };
    let keep_bot = if is_trailing {
        0
    } else {
        COLLAPSE_CONTEXT_LINES
    };
    let min_collapsible = keep_top + keep_bot + 2;

    if !collapse || len < min_collapsible {
        for i in 0..len {
            rows.push(UnifiedRow::Context {
                left_line: l_start + i,
                right_line: r_start + i,
            });
        }
        return;
    }

    let id = *block_idx;
    *block_idx += 1;
    if expanded.contains(&id) {
        for i in 0..len {
            rows.push(UnifiedRow::Context {
                left_line: l_start + i,
                right_line: r_start + i,
            });
        }
        return;
    }

    for i in 0..keep_top {
        rows.push(UnifiedRow::Context {
            left_line: l_start + i,
            right_line: r_start + i,
        });
    }
    rows.push(UnifiedRow::Collapsed {
        block_idx: id,
        hidden_count: len - keep_top - keep_bot,
    });
    for i in (len - keep_bot)..len {
        rows.push(UnifiedRow::Context {
            left_line: l_start + i,
            right_line: r_start + i,
        });
    }
}

/// The hunks that turn `left_lines` into `right_lines`. Their ranges index the two slices as given, so
/// a caller that splits lines its own way (the merge model) gets ranges that fit its lines.
pub(crate) fn line_hunks(left_lines: &[String], right_lines: &[String]) -> Vec<DiffHunk> {
    // Strip common prefix and suffix lines in O(N).
    let mut prefix = 0;
    while prefix < left_lines.len()
        && prefix < right_lines.len()
        && left_lines[prefix] == right_lines[prefix]
    {
        prefix += 1;
    }

    let mut suffix = 0;
    while suffix < left_lines.len() - prefix
        && suffix < right_lines.len() - prefix
        && left_lines[left_lines.len() - 1 - suffix] == right_lines[right_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let l_mid = &left_lines[prefix..left_lines.len() - suffix];
    let r_mid = &right_lines[prefix..right_lines.len() - suffix];

    let mut hunks = Vec::new();

    if !l_mid.is_empty() || !r_mid.is_empty() {
        let ops = if l_mid.is_empty() {
            (0..r_mid.len()).map(EditOp::Insert).collect()
        } else if r_mid.is_empty() {
            (0..l_mid.len()).map(EditOp::Delete).collect()
        } else {
            let mut interner: HashMap<&str, u32> =
                HashMap::with_capacity(l_mid.len() + r_mid.len());
            let mut next_id: u32 = 0;
            let l_ids: Vec<u32> = l_mid
                .iter()
                .map(|s| intern_str(&mut interner, &mut next_id, s.as_str()))
                .collect();
            let r_ids: Vec<u32> = r_mid
                .iter()
                .map(|s| intern_str(&mut interner, &mut next_id, s.as_str()))
                .collect();
            myers_diff(&l_ids, &r_ids, MAX_LINE_D)
        };

        let mut cur_l = prefix;
        let mut cur_r = prefix;
        let mut idx = 0;

        while idx < ops.len() {
            match ops[idx] {
                EditOp::Equal(_, _) => {
                    cur_l += 1;
                    cur_r += 1;
                    idx += 1;
                }
                EditOp::Delete(_) | EditOp::Insert(_) => {
                    let l_start = cur_l;
                    let r_start = cur_r;
                    while idx < ops.len() {
                        match ops[idx] {
                            EditOp::Delete(_) => {
                                cur_l += 1;
                                idx += 1;
                            }
                            EditOp::Insert(_) => {
                                cur_r += 1;
                                idx += 1;
                            }
                            EditOp::Equal(_, _) => break,
                        }
                    }
                    let left_range = l_start..cur_l;
                    let right_range = r_start..cur_r;
                    let kind = match (left_range.is_empty(), right_range.is_empty()) {
                        (true, false) => HunkKind::Added,
                        (false, true) => HunkKind::Deleted,
                        (false, false) => HunkKind::Modified,
                        (true, true) => continue,
                    };
                    let (left_inline, right_inline) = if kind == HunkKind::Modified {
                        compute_hunk_inline(
                            &left_lines[left_range.clone()],
                            &right_lines[right_range.clone()],
                        )
                    } else {
                        (
                            vec![Vec::new(); left_range.len()],
                            vec![Vec::new(); right_range.len()],
                        )
                    };
                    hunks.push(DiffHunk {
                        kind,
                        left_range,
                        right_range,
                        left_inline,
                        right_inline,
                    });
                }
            }
        }
    }

    hunks
}

/// Pairs lines within a modified hunk for inline word-level highlighting.
fn compute_hunk_inline(
    left: &[String],
    right: &[String],
) -> (Vec<Vec<Range<usize>>>, Vec<Vec<Range<usize>>>) {
    let mut left_inline = vec![Vec::new(); left.len()];
    let mut right_inline = vec![Vec::new(); right.len()];
    let paired = left.len().min(right.len());
    for i in 0..paired {
        let (l_ranges, r_ranges) = inline_diff(&left[i], &right[i]);
        left_inline[i] = l_ranges;
        right_inline[i] = r_ranges;
    }
    (left_inline, right_inline)
}

/// Splits `text` into display lines, stripping `\r` from CRLF endings and keeping empty text as
/// zero lines.
pub fn split_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n')
        .map(|line| {
            line.strip_suffix('\r')
                .unwrap_or(line)
                .to_owned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_texts_produce_no_hunks() {
        let diff = FileDiff::compute("", "");
        assert!(diff.left_lines.is_empty());
        assert!(diff.right_lines.is_empty());
        assert_eq!(diff.difference_count(), 0);
    }

    #[test]
    fn single_line_without_trailing_newline_modified() {
        let diff = FileDiff::compute("hello world", "hello rust");
        assert_eq!(diff.difference_count(), 1);
        assert_eq!(diff.hunks[0].kind, HunkKind::Modified);
        assert_eq!(diff.hunks[0].left_range, 0..1);
        assert_eq!(diff.hunks[0].right_range, 0..1);
        assert_eq!(diff.left_inline_for(0), &[6..11]);
        assert_eq!(diff.right_inline_for(0), &[6..10]);
    }

    #[test]
    fn crlf_and_lf_same_content_produces_no_hunks() {
        let diff = FileDiff::compute("a\r\nb\r\nc", "a\nb\nc");
        assert_eq!(diff.difference_count(), 0);
        assert_eq!(diff.left_lines, vec!["a", "b", "c"]);
    }

    #[test]
    fn detects_added_deleted_and_modified_hunks() {
        let left = "a\nb\nc\nd\ne";
        let right = "a\nB\nc\nd\nx\ny\ne";
        let diff = FileDiff::compute(left, right);
        assert_eq!(diff.hunks.len(), 2);
        assert_eq!(diff.hunks[0].kind, HunkKind::Modified);
        assert_eq!(diff.hunks[0].left_range, 1..2);
        assert_eq!(diff.hunks[0].right_range, 1..2);
        assert_eq!(diff.hunks[1].kind, HunkKind::Added);
        assert_eq!(diff.hunks[1].left_range, 4..4);
        assert_eq!(diff.hunks[1].right_range, 4..6);
    }

    #[test]
    fn pure_deletion_has_empty_right_range() {
        let diff = FileDiff::compute("one\ntwo\nthree", "one\nthree");
        assert_eq!(diff.hunks.len(), 1);
        assert_eq!(diff.hunks[0].kind, HunkKind::Deleted);
        assert_eq!(diff.hunks[0].left_range, 1..2);
        assert_eq!(diff.hunks[0].right_range, 1..1);
    }

    #[test]
    fn side_by_side_collapse_hides_long_unchanged_spans_and_expands_on_request() {
        let mut left = Vec::new();
        let mut right = Vec::new();
        for i in 0..20 {
            left.push(format!("line {i}"));
            right.push(format!("line {i}"));
        }
        right[10] = "LINE TEN".to_owned();
        let diff = FileDiff::compute(&left.join("\n"), &right.join("\n"));

        let collapsed = diff.side_by_side_layout(true, &HashSet::new());
        assert!(
            collapsed
                .left_rows
                .iter()
                .any(|r| matches!(r, PaneRow::Collapsed { .. }))
        );
        assert!(collapsed.left_rows.len() < 20);

        let mut expanded = HashSet::new();
        expanded.insert(0);
        expanded.insert(1);
        let uncollapsed = diff.side_by_side_layout(true, &expanded);
        assert_eq!(uncollapsed.left_rows.len(), 20);
        assert_eq!(uncollapsed.right_rows.len(), 20);
    }

    #[test]
    fn scroll_anchor_mapping_is_monotonic_and_matches_endpoints() {
        let left = "a\nb\nc";
        let right = "a\n1\n2\n3\n4\nb\nc";
        let diff = FileDiff::compute(left, right);
        let layout = diff.side_by_side_layout(false, &HashSet::new());

        assert_eq!(layout.map_scroll(0.0), (0.0, 0.0));
        let (end_l, end_r) = layout.map_scroll(layout.master_rows);
        assert!((end_l - 3.0).abs() < 1e-4);
        assert!((end_r - 7.0).abs() < 1e-4);

        let mut prev_l = -1.0f32;
        let mut prev_r = -1.0f32;
        for step in 0..=20 {
            let m = layout.master_rows * (step as f32 / 20.0);
            let (l, r) = layout.map_scroll(m);
            assert!(l >= prev_l - 1e-4);
            assert!(r >= prev_r - 1e-4);
            prev_l = l;
            prev_r = r;
        }
    }

    #[test]
    fn side_by_side_scroll_reaches_end_for_uneven_files() {
        let viewport_rows = 30.0_f32;
        let bottom_pad = 6.0_f32;

        // 1. Newly added 200-line file (left empty, right 200 lines).
        let right_200 = (0..200)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let added_diff = FileDiff::compute("", &right_200);
        let added_layout = added_diff.side_by_side_layout(false, &HashSet::new());
        let max_master = (added_layout.master_rows + bottom_pad - viewport_rows).max(0.0);
        let (_, right_top) = added_layout.map_scroll(max_master);
        assert!(
            right_top + viewport_rows >= added_layout.right_rows.len() as f32 + bottom_pad - 1e-3,
            "added file cannot scroll to end: right_top={right_top}, viewport={viewport_rows}, right_len={}, master_rows={}",
            added_layout.right_rows.len(),
            added_layout.master_rows,
        );

        // 2. Deleted 45-line file (left 45 lines, right empty) with 30-row viewport.
        let left_45 = (0..45)
            .map(|i| format!("old {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let deleted_diff = FileDiff::compute(&left_45, "");
        let deleted_layout = deleted_diff.side_by_side_layout(false, &HashSet::new());
        let max_master = (deleted_layout.master_rows + bottom_pad - viewport_rows).max(0.0);
        let (left_top, _) = deleted_layout.map_scroll(max_master);
        assert!(
            left_top + viewport_rows >= deleted_layout.left_rows.len() as f32 + bottom_pad - 1e-3,
            "deleted file cannot scroll to end: left_top={left_top}, viewport={viewport_rows}, left_len={}, master_rows={}",
            deleted_layout.left_rows.len(),
            deleted_layout.master_rows,
        );

        // 3. Large addition at the tail (100 unchanged + 60 added at end).
        let base_100 = (0..100)
            .map(|i| format!("base {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let tail_60 = (0..60)
            .map(|i| format!("added {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let tail_diff = FileDiff::compute(&base_100, &format!("{base_100}\n{tail_60}"));
        let tail_layout = tail_diff.side_by_side_layout(false, &HashSet::new());
        let max_master = (tail_layout.master_rows + bottom_pad - viewport_rows).max(0.0);
        let (l_top, r_top) = tail_layout.map_scroll(max_master);
        assert!(
            r_top + viewport_rows >= tail_layout.right_rows.len() as f32 + bottom_pad - 1e-3,
            "tail addition cannot scroll to end: r_top={r_top}, right_len={}, master_rows={}",
            tail_layout.right_rows.len(),
            tail_layout.master_rows,
        );
        assert!(l_top + viewport_rows >= tail_layout.left_rows.len() as f32);

        // 4. Hunk master row maps directly back to the hunk's left and right start rows.
        let hunk_master = tail_layout.hunk_master_row(0).expect("hunk 0");
        let (hl, hr) = tail_layout.map_scroll(hunk_master);
        assert!((hl - 100.0).abs() < 1e-3);
        assert!((hr - 100.0).abs() < 1e-3);
    }

    #[test]
    fn unified_layout_contains_deleted_before_added_in_modified_hunk() {
        let diff = FileDiff::compute("a\nold\nc", "a\nnew\nc");
        let unified = diff.unified_layout(false, &HashSet::new());
        assert_eq!(
            unified.rows,
            vec![
                UnifiedRow::Context {
                    left_line: 0,
                    right_line: 0
                },
                UnifiedRow::Deleted {
                    left_line: 1,
                    hunk_idx: 0
                },
                UnifiedRow::Added {
                    right_line: 1,
                    hunk_idx: 0
                },
                UnifiedRow::Context {
                    left_line: 2,
                    right_line: 2
                },
            ]
        );
    }
}
