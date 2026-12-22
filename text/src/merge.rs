//! 3-way merge and conflict resolution model for the 3-pane merge editor (`Ours | Result | Theirs`).
//!
//! Computes non-conflicting changes and true conflicts from `(base, ours, theirs)` (or 2-way
//! fallback when `base` is absent), applies per-conflict and bulk resolutions, tracks manual edits
//! to the center result buffer, and provides piecewise-linear scroll anchors across all three panes.

use std::ops::Range;

use crate::diff::word::inline_diff;
use crate::diff::{DiffHunk, line_hunks};

/// Classification of one contiguous region across `base`, `ours`, and `theirs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeRegionKind {
    /// Identical across all sides.
    Unchanged,
    /// Only `ours` (left) changed relative to `base`.
    LeftOnly,
    /// Only `theirs` (right) changed relative to `base`.
    RightOnly,
    /// Both `ours` and `theirs` made the exact same change relative to `base`.
    BothSame,
    /// Both `ours` and `theirs` diverged on the same region.
    Conflict,
}

/// How a merge region's lines in the Result pane were produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolutionChoice {
    Left,
    Right,
    BothLeftFirst,
    BothRightFirst,
    Base,
    Manual,
}

/// Resolution status of a [`MergeRegion`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolutionState {
    Unresolved,
    Resolved(ResolutionChoice),
}

/// One aligned region across `ours`, `base`, `theirs`, and the editable `result`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeRegion {
    pub id: usize,
    pub kind: MergeRegionKind,
    /// 0-based line range in [`MergeModel::ours_lines`].
    pub ours_range: Range<usize>,
    /// 0-based line range in [`MergeModel::base_lines`].
    pub base_range: Range<usize>,
    /// 0-based line range in [`MergeModel::theirs_lines`].
    pub theirs_range: Range<usize>,
    /// 0-based line range in [`MergeModel::result_lines`].
    pub result_range: Range<usize>,
    /// Inline changed byte ranges per `ours` line (indexed by `line - ours_range.start`).
    pub ours_inline: Vec<Vec<Range<usize>>>,
    /// Inline changed byte ranges per `theirs` line (indexed by `line - theirs_range.start`).
    pub theirs_inline: Vec<Vec<Range<usize>>>,
    pub state: ResolutionState,
}

impl MergeRegion {
    /// Whether this region is a true conflict that has not yet been resolved.
    pub fn is_unresolved_conflict(&self) -> bool {
        self.kind == MergeRegionKind::Conflict && self.state == ResolutionState::Unresolved
    }

    /// Whether this region represents any change (non-conflicting or conflicting).
    pub fn is_change(&self) -> bool {
        self.kind != MergeRegionKind::Unchanged
    }

    /// Inline changed byte ranges for 0-based `ours_line` within this region.
    pub fn ours_inline_for(&self, ours_line: usize) -> &[Range<usize>] {
        if !self.ours_range.contains(&ours_line) {
            return &[];
        }
        self.ours_inline
            .get(ours_line - self.ours_range.start)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Inline changed byte ranges for 0-based `theirs_line` within this region.
    pub fn theirs_inline_for(&self, theirs_line: usize) -> &[Range<usize>] {
        if !self.theirs_range.contains(&theirs_line) {
            return &[];
        }
        self.theirs_inline
            .get(theirs_line - self.theirs_range.start)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

/// Piecewise-linear scroll anchor aligning line coordinates across `ours`, `result`, and `theirs`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MergeScrollAnchor {
    pub result: f32,
    pub ours: f32,
    pub theirs: f32,
}

/// What [`MergeModel::sync_result_text`] found changed in the result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultEdit {
    /// The lines of the new text that differ from the old.
    pub lines: Range<usize>,
    /// Whether what the bands, the bridges and the line numbers are drawn from changed: the number
    /// of lines, the range of a region or the state of one. A key typed in a line that no conflict
    /// was waiting on changes none of them.
    pub layout_changed: bool,
}

/// Complete 3-way merge state for a conflicted file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeModel {
    pub base_lines: Vec<String>,
    pub ours_lines: Vec<String>,
    pub theirs_lines: Vec<String>,
    pub result_lines: Vec<String>,
    pub regions: Vec<MergeRegion>,
    pub has_base: bool,
    line_ending: &'static str,
    trailing_newline: bool,
}

impl MergeModel {
    /// Computes a 3-way merge model from optional `base`, `ours`, and `theirs`.
    ///
    /// Non-conflicting changes (`LeftOnly`, `RightOnly`, `BothSame`) are pre-applied into
    /// `result_lines` so the user can focus on resolving true `Conflict` regions while still
    /// seeing and being able to revert any non-conflicting change.
    pub fn compute(base: Option<&str>, ours: &str, theirs: &str) -> Self {
        let sample = if !ours.is_empty() {
            ours
        } else if !theirs.is_empty() {
            theirs
        } else {
            base.unwrap_or("")
        };
        let line_ending = if sample.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        // The final line break is merged like a line: `theirs` decides it when `ours` left it as in `base`.
        let trailing_newline = match base {
            Some(base) if base.ends_with('\n') == ours.ends_with('\n') => theirs.ends_with('\n'),
            _ => sample.ends_with('\n'),
        };

        let ours_lines = split_lines(ours);
        let theirs_lines = split_lines(theirs);

        match base {
            Some(base_str) => Self::compute_three_way(
                base_str,
                ours_lines,
                theirs_lines,
                line_ending,
                trailing_newline,
            ),
            None => Self::compute_two_way(ours_lines, theirs_lines, line_ending, trailing_newline),
        }
    }

    fn compute_three_way(
        base_str: &str,
        ours_lines: Vec<String>,
        theirs_lines: Vec<String>,
        line_ending: &'static str,
        trailing_newline: bool,
    ) -> Self {
        let base_lines = split_lines(base_str);
        // Over the same lines the regions slice: a diff that split the texts itself counts a final line
        // break as one more line, and its ranges then end past `ours_lines` or `theirs_lines`.
        let diff_ours = line_hunks(&base_lines, &ours_lines);
        let diff_theirs = line_hunks(&base_lines, &theirs_lines);

        let mut regions = Vec::new();
        let mut result_lines = Vec::with_capacity(ours_lines.len().max(theirs_lines.len()));

        let mut b_pos = 0usize;
        let mut o_pos = 0usize;
        let mut t_pos = 0usize;
        let mut oi = 0usize;
        let mut ti = 0usize;

        while oi < diff_ours.len() || ti < diff_theirs.len() {
            let next_o = diff_ours.get(oi).map(|h| h.left_range.start);
            let next_t = diff_theirs.get(ti).map(|h| h.left_range.start);
            let next_start = match (next_o, next_t) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => break,
            };

            // Emit unchanged lines before the next hunk.
            if next_start > b_pos {
                let len = next_start - b_pos;
                let res_start = result_lines.len();
                result_lines.extend_from_slice(&base_lines[b_pos..b_pos + len]);
                let id = regions.len();
                regions.push(MergeRegion {
                    id,
                    kind: MergeRegionKind::Unchanged,
                    ours_range: o_pos..o_pos + len,
                    base_range: b_pos..b_pos + len,
                    theirs_range: t_pos..t_pos + len,
                    result_range: res_start..result_lines.len(),
                    ours_inline: Vec::new(),
                    theirs_inline: Vec::new(),
                    state: ResolutionState::Resolved(ResolutionChoice::Base),
                });
                b_pos += len;
                o_pos += len;
                t_pos += len;
            }

            // Collect all overlapping hunks from both sides starting at `b_pos`.
            let b_start = b_pos;
            let mut b_end = b_pos;
            let o_start = o_pos;
            let t_start = t_pos;
            let oi_start = oi;
            let ti_start = ti;

            // Seed the window with whichever hunk(s) begin at `b_start`.
            let mut progressed = true;
            while progressed {
                progressed = false;
                while let Some(h) = diff_ours.get(oi) {
                    if hunk_overlaps(h, b_start, b_end) {
                        b_end = b_end.max(h.left_range.end);
                        oi += 1;
                        progressed = true;
                    } else {
                        break;
                    }
                }
                while let Some(h) = diff_theirs.get(ti) {
                    if hunk_overlaps(h, b_start, b_end) {
                        b_end = b_end.max(h.left_range.end);
                        ti += 1;
                        progressed = true;
                    } else {
                        break;
                    }
                }
            }

            let ours_changed = oi > oi_start;
            let theirs_changed = ti > ti_start;

            let o_end = if ours_changed {
                let last_o = &diff_ours[oi - 1];
                last_o.right_range.end + (b_end - last_o.left_range.end)
            } else {
                o_start + (b_end - b_start)
            };

            let t_end = if theirs_changed {
                let last_t = &diff_theirs[ti - 1];
                last_t.right_range.end + (b_end - last_t.left_range.end)
            } else {
                t_start + (b_end - b_start)
            };

            let ours_slice = &ours_lines[o_start..o_end];
            let theirs_slice = &theirs_lines[t_start..t_end];

            let (kind, state, initial_lines): (MergeRegionKind, ResolutionState, &[String]) =
                match (ours_changed, theirs_changed) {
                    (true, false) => (
                        MergeRegionKind::LeftOnly,
                        ResolutionState::Resolved(ResolutionChoice::Left),
                        ours_slice,
                    ),
                    (false, true) => (
                        MergeRegionKind::RightOnly,
                        ResolutionState::Resolved(ResolutionChoice::Right),
                        theirs_slice,
                    ),
                    (true, true) if ours_slice == theirs_slice => (
                        MergeRegionKind::BothSame,
                        ResolutionState::Resolved(ResolutionChoice::Left),
                        ours_slice,
                    ),
                    _ => (
                        MergeRegionKind::Conflict,
                        ResolutionState::Unresolved,
                        &base_lines[b_start..b_end],
                    ),
                };

            let res_start = result_lines.len();
            result_lines.extend_from_slice(initial_lines);
            let id = regions.len();
            let base_slice = &base_lines[b_start..b_end];
            let (ours_inline, theirs_inline) = match kind {
                MergeRegionKind::LeftOnly => (
                    compute_side_inline(base_slice, ours_slice),
                    vec![Vec::new(); theirs_slice.len()],
                ),
                MergeRegionKind::RightOnly => (
                    vec![Vec::new(); ours_slice.len()],
                    compute_side_inline(base_slice, theirs_slice),
                ),
                MergeRegionKind::Conflict | MergeRegionKind::BothSame => {
                    if !base_slice.is_empty() {
                        (
                            compute_side_inline(base_slice, ours_slice),
                            compute_side_inline(base_slice, theirs_slice),
                        )
                    } else {
                        compute_pair_inline(ours_slice, theirs_slice)
                    }
                }
                MergeRegionKind::Unchanged => (Vec::new(), Vec::new()),
            };
            regions.push(MergeRegion {
                id,
                kind,
                ours_range: o_start..o_end,
                base_range: b_start..b_end,
                theirs_range: t_start..t_end,
                result_range: res_start..result_lines.len(),
                ours_inline,
                theirs_inline,
                state,
            });

            b_pos = b_end;
            o_pos = o_end;
            t_pos = t_end;
        }

        // Trailing unchanged lines.
        if b_pos < base_lines.len() {
            let len = base_lines.len() - b_pos;
            let res_start = result_lines.len();
            result_lines.extend_from_slice(&base_lines[b_pos..]);
            let id = regions.len();
            regions.push(MergeRegion {
                id,
                kind: MergeRegionKind::Unchanged,
                ours_range: o_pos..o_pos + len,
                base_range: b_pos..base_lines.len(),
                theirs_range: t_pos..t_pos + len,
                result_range: res_start..result_lines.len(),
                ours_inline: Vec::new(),
                theirs_inline: Vec::new(),
                state: ResolutionState::Resolved(ResolutionChoice::Base),
            });
        }

        Self {
            base_lines,
            ours_lines,
            theirs_lines,
            result_lines,
            regions,
            has_base: true,
            line_ending,
            trailing_newline,
        }
    }

    fn compute_two_way(
        ours_lines: Vec<String>,
        theirs_lines: Vec<String>,
        line_ending: &'static str,
        trailing_newline: bool,
    ) -> Self {
        let hunks = line_hunks(&ours_lines, &theirs_lines);
        let mut regions = Vec::new();
        let mut result_lines = Vec::with_capacity(ours_lines.len().max(theirs_lines.len()));
        let mut o_pos = 0usize;
        let mut t_pos = 0usize;

        for hunk in &hunks {
            if hunk.left_range.start > o_pos {
                let len = hunk.left_range.start - o_pos;
                let res_start = result_lines.len();
                result_lines.extend_from_slice(&ours_lines[o_pos..o_pos + len]);
                let id = regions.len();
                regions.push(MergeRegion {
                    id,
                    kind: MergeRegionKind::Unchanged,
                    ours_range: o_pos..o_pos + len,
                    base_range: 0..0,
                    theirs_range: t_pos..t_pos + len,
                    result_range: res_start..result_lines.len(),
                    ours_inline: Vec::new(),
                    theirs_inline: Vec::new(),
                    state: ResolutionState::Resolved(ResolutionChoice::Base),
                });
            }

            let res_start = result_lines.len();
            let id = regions.len();
            let (ours_inline, theirs_inline) = compute_pair_inline(
                &ours_lines[hunk.left_range.clone()],
                &theirs_lines[hunk.right_range.clone()],
            );
            regions.push(MergeRegion {
                id,
                kind: MergeRegionKind::Conflict,
                ours_range: hunk.left_range.clone(),
                base_range: 0..0,
                theirs_range: hunk.right_range.clone(),
                result_range: res_start..res_start,
                ours_inline,
                theirs_inline,
                state: ResolutionState::Unresolved,
            });
            o_pos = hunk.left_range.end;
            t_pos = hunk.right_range.end;
        }

        if o_pos < ours_lines.len() {
            let len = ours_lines.len() - o_pos;
            let res_start = result_lines.len();
            result_lines.extend_from_slice(&ours_lines[o_pos..]);
            let id = regions.len();
            regions.push(MergeRegion {
                id,
                kind: MergeRegionKind::Unchanged,
                ours_range: o_pos..ours_lines.len(),
                base_range: 0..0,
                theirs_range: t_pos..t_pos + len,
                result_range: res_start..result_lines.len(),
                ours_inline: Vec::new(),
                theirs_inline: Vec::new(),
                state: ResolutionState::Resolved(ResolutionChoice::Base),
            });
        }

        Self {
            base_lines: Vec::new(),
            ours_lines,
            theirs_lines,
            result_lines,
            regions,
            has_base: false,
            line_ending,
            trailing_newline,
        }
    }

    /// Number of remaining unresolved conflicts.
    pub fn unresolved_conflict_count(&self) -> usize {
        self.regions
            .iter()
            .filter(|r| r.is_unresolved_conflict())
            .count()
    }

    /// Total number of conflict regions (resolved + unresolved).
    pub fn total_conflict_count(&self) -> usize {
        self.regions
            .iter()
            .filter(|r| r.kind == MergeRegionKind::Conflict)
            .count()
    }

    /// IDs of all conflict regions in top-to-bottom order.
    pub fn conflict_region_ids(&self) -> Vec<usize> {
        self.regions
            .iter()
            .filter(|r| r.kind == MergeRegionKind::Conflict)
            .map(|r| r.id)
            .collect()
    }

    /// Serializes `result_lines` back to a string using the file's detected line endings.
    pub fn result_text(&self) -> String {
        if self.result_lines.is_empty() {
            return String::new();
        }
        let mut out = self.result_lines.join(self.line_ending);
        if self.trailing_newline {
            out.push_str(self.line_ending);
        }
        out
    }

    /// Accepts `ours` (left) lines for `region_id`.
    pub fn accept_left(&mut self, region_id: usize) -> bool {
        let Some(region) = self.regions.get(region_id) else {
            return false;
        };
        let replacement = self.ours_lines[region.ours_range.clone()].to_vec();
        self.replace_region(
            region_id,
            replacement,
            ResolutionState::Resolved(ResolutionChoice::Left),
        )
    }

    /// Accepts `theirs` (right) lines for `region_id`.
    pub fn accept_right(&mut self, region_id: usize) -> bool {
        let Some(region) = self.regions.get(region_id) else {
            return false;
        };
        let replacement = self.theirs_lines[region.theirs_range.clone()].to_vec();
        self.replace_region(
            region_id,
            replacement,
            ResolutionState::Resolved(ResolutionChoice::Right),
        )
    }

    /// Accepts both `ours` and `theirs` lines for `region_id`, ordered by `left_first`.
    pub fn accept_both(&mut self, region_id: usize, left_first: bool) -> bool {
        let Some(region) = self.regions.get(region_id) else {
            return false;
        };
        let mut replacement =
            Vec::with_capacity(region.ours_range.len() + region.theirs_range.len());
        if left_first {
            replacement.extend_from_slice(&self.ours_lines[region.ours_range.clone()]);
            replacement.extend_from_slice(&self.theirs_lines[region.theirs_range.clone()]);
        } else {
            replacement.extend_from_slice(&self.theirs_lines[region.theirs_range.clone()]);
            replacement.extend_from_slice(&self.ours_lines[region.ours_range.clone()]);
        }
        let choice = if left_first {
            ResolutionChoice::BothLeftFirst
        } else {
            ResolutionChoice::BothRightFirst
        };
        self.replace_region(region_id, replacement, ResolutionState::Resolved(choice))
    }

    /// Reverts `region_id` back to its `base` lines (empty when there is no base).
    ///
    /// For `Conflict` regions this marks the region `Unresolved` again; for non-conflicting
    /// regions this marks it `Resolved(Base)` (effectively rejecting the one-sided change).
    pub fn revert_region(&mut self, region_id: usize) -> bool {
        let Some(region) = self.regions.get(region_id) else {
            return false;
        };
        let replacement = if self.has_base {
            self.base_lines[region.base_range.clone()].to_vec()
        } else {
            Vec::new()
        };
        let next_state = if region.kind == MergeRegionKind::Conflict {
            ResolutionState::Unresolved
        } else {
            ResolutionState::Resolved(ResolutionChoice::Base)
        };
        self.replace_region(region_id, replacement, next_state)
    }

    /// Re-applies all non-conflicting changes (`LeftOnly`, `RightOnly`, `BothSame`).
    pub fn accept_all_non_conflicting(&mut self) {
        let ids: Vec<(usize, MergeRegionKind)> = self
            .regions
            .iter()
            .filter(|r| {
                matches!(
                    r.kind,
                    MergeRegionKind::LeftOnly
                        | MergeRegionKind::RightOnly
                        | MergeRegionKind::BothSame
                )
            })
            .map(|r| (r.id, r.kind))
            .collect();
        for (id, kind) in ids {
            match kind {
                MergeRegionKind::LeftOnly | MergeRegionKind::BothSame => {
                    self.accept_left(id);
                }
                MergeRegionKind::RightOnly => {
                    self.accept_right(id);
                }
                _ => {}
            }
        }
    }

    /// Resolves all remaining unresolved conflicts using `ours` (left).
    pub fn accept_all_left(&mut self) {
        let ids: Vec<usize> = self
            .regions
            .iter()
            .filter(|r| r.is_unresolved_conflict())
            .map(|r| r.id)
            .collect();
        for id in ids {
            self.accept_left(id);
        }
    }

    /// Resolves all remaining unresolved conflicts using `theirs` (right).
    pub fn accept_all_right(&mut self) {
        let ids: Vec<usize> = self
            .regions
            .iter()
            .filter(|r| r.is_unresolved_conflict())
            .map(|r| r.id)
            .collect();
        for id in ids {
            self.accept_right(id);
        }
    }

    /// Synchronizes manual edits made directly in the center `Result` editor, adjusting
    /// `result_range`s so connector bands and future hunk clicks remain aligned.
    ///
    /// Returns what changed, or `None` when the text did not: whoever measures the text (the widest
    /// line, say) then reads the lines that did and not all, and whoever draws from the regions
    /// draws again only if they moved.
    pub fn sync_result_text(&mut self, new_text: &str) -> Option<ResultEdit> {
        let new_lines = split_lines(new_text);
        if new_lines == self.result_lines {
            return None;
        }
        let old_len = self.result_lines.len();
        let new_len = new_lines.len();

        let mut prefix = 0;
        while prefix < old_len && prefix < new_len && self.result_lines[prefix] == new_lines[prefix]
        {
            prefix += 1;
        }

        let mut suffix = 0;
        while suffix < old_len - prefix
            && suffix < new_len - prefix
            && self.result_lines[old_len - 1 - suffix] == new_lines[new_len - 1 - suffix]
        {
            suffix += 1;
        }

        let old_start = prefix;
        let old_end = old_len - suffix;
        let new_end = new_len - suffix;
        let delta = new_len as isize - old_len as isize;
        let mut layout_changed = delta != 0;

        for region in &mut self.regions {
            let r_start = region.result_range.start;
            let r_end = region.result_range.end;
            if r_end < old_start || (r_end == old_start && r_start < old_start) {
                // Strictly before the edit.
                continue;
            }
            if r_start > old_end || (r_start == old_end && r_end > old_end) {
                // Strictly after the edit.
                let shifted = shift_usize(r_start, delta)..shift_usize(r_end, delta);
                layout_changed |= shifted != region.result_range;
                region.result_range = shifted;
                continue;
            }
            // Region touches or overlaps the edited line window.
            let next_start = if r_start <= old_start {
                r_start
            } else {
                new_end.min(new_len)
            };
            let next_end = if r_end >= old_end {
                shift_usize(r_end, delta)
            } else {
                new_end.min(new_len)
            };
            let next = next_start..next_end.max(next_start);
            layout_changed |= next != region.result_range;
            region.result_range = next;
            if region.is_unresolved_conflict() {
                region.state = ResolutionState::Resolved(ResolutionChoice::Manual);
                layout_changed = true;
            }
        }

        self.result_lines = new_lines;
        Some(ResultEdit {
            lines: old_start..new_end,
            layout_changed,
        })
    }

    /// Builds piecewise-linear scroll anchors mapping `result` row coordinates to `ours` and
    /// `theirs` row coordinates.
    pub fn scroll_anchors(&self) -> Vec<MergeScrollAnchor> {
        let mut anchors = Vec::with_capacity(self.regions.len() + 1);
        anchors.push(MergeScrollAnchor {
            result: 0.0,
            ours: 0.0,
            theirs: 0.0,
        });
        for region in &self.regions {
            let next = MergeScrollAnchor {
                result: region.result_range.end as f32,
                ours: region.ours_range.end as f32,
                theirs: region.theirs_range.end as f32,
            };
            if let Some(last) = anchors.last()
                && (last.result - next.result).abs() < 1e-4
                && (last.ours - next.ours).abs() < 1e-4
                && (last.theirs - next.theirs).abs() < 1e-4
            {
                continue;
            }
            anchors.push(next);
        }
        anchors
    }

    /// Maps a top line coordinate in `result` to aligned `(ours_top, theirs_top)` coordinates.
    ///
    /// Walks the same anchors as [`scroll_anchors`](Self::scroll_anchors) without building them:
    /// the painters ask this on every scroll frame, and the pointer on every move.
    pub fn map_scroll_from_result(&self, result_top: f32) -> (f32, f32) {
        if result_top <= 0.0 {
            return (0.0, 0.0);
        }
        let mut a = MergeScrollAnchor {
            result: 0.0,
            ours: 0.0,
            theirs: 0.0,
        };
        let mut windows = 0;
        for region in &self.regions {
            let b = MergeScrollAnchor {
                result: region.result_range.end as f32,
                ours: region.ours_range.end as f32,
                theirs: region.theirs_range.end as f32,
            };
            if (a.result - b.result).abs() < 1e-4
                && (a.ours - b.ours).abs() < 1e-4
                && (a.theirs - b.theirs).abs() < 1e-4
            {
                continue;
            }
            if result_top <= b.result {
                let span = b.result - a.result;
                if span <= 1e-4 {
                    return (b.ours, b.theirs);
                }
                let t = ((result_top - a.result) / span).clamp(0.0, 1.0);
                return (
                    a.ours + (b.ours - a.ours) * t,
                    a.theirs + (b.theirs - a.theirs) * t,
                );
            }
            a = b;
            windows += 1;
        }
        if windows == 0 {
            return (0.0, 0.0);
        }
        let extra = (result_top - a.result).max(0.0);
        (a.ours + extra, a.theirs + extra)
    }

    fn replace_region(
        &mut self,
        region_id: usize,
        replacement: Vec<String>,
        next_state: ResolutionState,
    ) -> bool {
        let Some(region) = self.regions.get(region_id) else {
            return false;
        };
        let old_range = region.result_range.clone();
        let old_len = old_range.len();
        let new_len = replacement.len();
        let delta = new_len as isize - old_len as isize;

        self.result_lines
            .splice(old_range.clone(), replacement);
        self.regions[region_id].result_range = old_range.start..old_range.start + new_len;
        self.regions[region_id].state = next_state;

        if delta != 0 {
            for later in &mut self.regions[region_id + 1..] {
                later.result_range = shift_usize(later.result_range.start, delta)
                    ..shift_usize(later.result_range.end, delta);
            }
        }
        true
    }
}

fn compute_side_inline(base: &[String], side: &[String]) -> Vec<Vec<Range<usize>>> {
    let mut out = vec![Vec::new(); side.len()];
    let paired = base.len().min(side.len());
    for i in 0..paired {
        let (_, side_ranges) = inline_diff(&base[i], &side[i]);
        out[i] = side_ranges;
    }
    out
}

fn compute_pair_inline(
    ours: &[String],
    theirs: &[String],
) -> (Vec<Vec<Range<usize>>>, Vec<Vec<Range<usize>>>) {
    let mut o_out = vec![Vec::new(); ours.len()];
    let mut t_out = vec![Vec::new(); theirs.len()];
    let paired = ours.len().min(theirs.len());
    for i in 0..paired {
        let (o_ranges, t_ranges) = inline_diff(&ours[i], &theirs[i]);
        o_out[i] = o_ranges;
        t_out[i] = t_ranges;
    }
    (o_out, t_out)
}

fn hunk_overlaps(hunk: &DiffHunk, b_start: usize, b_end: usize) -> bool {
    if b_start == b_end {
        hunk.left_range.start == b_start
    } else {
        hunk.left_range.start < b_end
    }
}

fn shift_usize(value: usize, delta: isize) -> usize {
    (value as isize + delta).max(0) as usize
}

fn split_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let trimmed = text.strip_suffix('\n').unwrap_or(text);
    trimmed
        .split('\n')
        .map(|line| {
            line.strip_suffix('\r')
                .unwrap_or(line)
                .to_string()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_way_auto_applies_non_conflicting_changes_and_marks_conflicts() {
        let base = "a\nb\nc\nd\nx\ne\n";
        let ours = "a\nb_ours\nc\nd_ours\nx\ne\n";
        let theirs = "a\nb\nc\nd_theirs\nx\ne_theirs\n";

        let model = MergeModel::compute(Some(base), ours, theirs);
        assert_eq!(model.unresolved_conflict_count(), 1);
        assert_eq!(model.total_conflict_count(), 1);
        // `b_ours` (LeftOnly) was auto-applied, `d` (Conflict) starts as base (`d`),
        // `e_theirs` (RightOnly) was auto-applied.
        assert_eq!(model.result_text(), "a\nb_ours\nc\nd\nx\ne_theirs\n");

        let conflict_id = model.conflict_region_ids()[0];
        let mut m_left = model.clone();
        assert!(m_left.accept_left(conflict_id));
        assert_eq!(m_left.unresolved_conflict_count(), 0);
        assert_eq!(m_left.result_text(), "a\nb_ours\nc\nd_ours\nx\ne_theirs\n");

        let mut m_right = model.clone();
        assert!(m_right.accept_right(conflict_id));
        assert_eq!(m_right.unresolved_conflict_count(), 0);
        assert_eq!(
            m_right.result_text(),
            "a\nb_ours\nc\nd_theirs\nx\ne_theirs\n"
        );

        let mut m_both = model.clone();
        assert!(m_both.accept_both(conflict_id, true));
        assert_eq!(m_both.unresolved_conflict_count(), 0);
        assert_eq!(
            m_both.result_text(),
            "a\nb_ours\nc\nd_ours\nd_theirs\nx\ne_theirs\n"
        );

        // Reverting puts base back and restores unresolved state.
        assert!(m_both.revert_region(conflict_id));
        assert_eq!(m_both.unresolved_conflict_count(), 1);
        assert_eq!(m_both.result_text(), "a\nb_ours\nc\nd\nx\ne_theirs\n");
    }

    #[test]
    fn identical_changes_on_both_sides_are_not_conflicts() {
        let base = "let x = 1;\n";
        let ours = "let x = 2;\n";
        let theirs = "let x = 2;\n";
        let model = MergeModel::compute(Some(base), ours, theirs);
        assert_eq!(model.unresolved_conflict_count(), 0);
        assert_eq!(model.result_text(), "let x = 2;\n");
    }

    #[test]
    fn two_way_fallback_without_base_works() {
        let ours = "top\nleft_1\nleft_2\nbottom\n";
        let theirs = "top\nright_1\nbottom\n";
        let mut model = MergeModel::compute(None, ours, theirs);
        assert!(!model.has_base);
        assert_eq!(model.unresolved_conflict_count(), 1);
        let id = model.conflict_region_ids()[0];
        model.accept_both(id, false);
        assert_eq!(model.unresolved_conflict_count(), 0);
        assert_eq!(
            model.result_text(),
            "top\nright_1\nleft_1\nleft_2\nbottom\n"
        );
    }

    #[test]
    fn manual_edits_shift_subsequent_region_ranges_accurately() {
        let base = "h1\nc1\nmid\nc2\nend\n";
        let ours = "h1\nc1_L\nmid\nc2_L\nend\n";
        let theirs = "h1\nc1_R\nmid\nc2_R\nend\n";
        let mut model = MergeModel::compute(Some(base), ours, theirs);
        assert_eq!(model.unresolved_conflict_count(), 2);
        let ids = model.conflict_region_ids();

        // User manually replaces `c1` with two custom lines.
        model.sync_result_text("h1\ncustom_a\ncustom_b\nmid\nc2\nend\n");
        assert_eq!(model.unresolved_conflict_count(), 1);

        // Clicking Accept Right on the second conflict still replaces `c2`, not `mid`!
        assert!(model.accept_right(ids[1]));
        assert_eq!(model.unresolved_conflict_count(), 0);
        assert_eq!(
            model.result_text(),
            "h1\ncustom_a\ncustom_b\nmid\nc2_R\nend\n"
        );
    }

    #[test]
    fn handles_empty_single_line_crlf_and_multibyte_text() {
        let empty = MergeModel::compute(Some(""), "", "");
        assert_eq!(empty.result_text(), "");
        assert_eq!(empty.unresolved_conflict_count(), 0);

        let crlf = MergeModel::compute(
            Some("a\r\nold\r\nb\r\n"),
            "a\r\n日本語\r\nb\r\n",
            "a\r\n🚀\r\nb\r\n",
        );
        assert_eq!(crlf.unresolved_conflict_count(), 1);
        let mut resolved = crlf;
        resolved.accept_all_left();
        assert_eq!(resolved.result_text(), "a\r\n日本語\r\nb\r\n");

        let no_nl = MergeModel::compute(Some("x"), "y", "z");
        let mut r = no_nl;
        r.accept_all_right();
        assert_eq!(r.result_text(), "z");
    }

    /// The mapping as it was written over a `Vec` of anchors, to hold the allocation-free walk to it.
    fn mapped_through_anchors(model: &MergeModel, result_top: f32) -> (f32, f32) {
        let anchors = model.scroll_anchors();
        if anchors.len() < 2 || result_top <= 0.0 {
            return (0.0, 0.0);
        }
        for window in anchors.windows(2) {
            let (a, b) = (window[0], window[1]);
            if result_top <= b.result {
                let span = b.result - a.result;
                if span <= 1e-4 {
                    return (b.ours, b.theirs);
                }
                let t = ((result_top - a.result) / span).clamp(0.0, 1.0);
                return (
                    a.ours + (b.ours - a.ours) * t,
                    a.theirs + (b.theirs - a.theirs) * t,
                );
            }
        }
        let last = anchors[anchors.len() - 1];
        let extra = (result_top - last.result).max(0.0);
        (last.ours + extra, last.theirs + extra)
    }

    #[test]
    fn scroll_mapping_matches_the_anchor_walk_for_every_row() {
        let cases = [
            (Some(""), "", ""),
            (Some("a\nb\n"), "a\nb\n", "a\nb\n"),
            (
                Some("h\nc1\nmid\nc2\nend\n"),
                "h\nc1_L\nx\ny\nmid\nc2_L\nend\n",
                "h\nc1_R\nmid\nend\n",
            ),
            (
                None,
                "top\nleft_1\nleft_2\nbottom\n",
                "top\nright_1\nbottom\n",
            ),
        ];
        for (base, ours, theirs) in cases {
            let mut model = MergeModel::compute(base, ours, theirs);
            for resolved in [false, true] {
                if resolved {
                    model.accept_all_left();
                }
                for step in -2..=60 {
                    let top = step as f32 * 0.25;
                    assert_eq!(
                        model.map_scroll_from_result(top),
                        mapped_through_anchors(&model, top),
                        "result_top {top} of {ours:?} / {theirs:?}"
                    );
                }
            }
        }
    }

    /// `theirs` adds a line at the end and drops the final line break: the case where a diff that
    /// counts lines differently from the model sliced past the end of `theirs_lines`.
    #[test]
    fn a_side_without_the_final_line_break_does_not_slice_past_its_lines() {
        let model = MergeModel::compute(Some("a\nb\n"), "a\nb\n", "a\nb\nc");
        assert_eq!(model.theirs_lines, ["a", "b", "c"]);
        assert_eq!(model.unresolved_conflict_count(), 0);
        assert_eq!(model.result_lines, ["a", "b", "c"]);
    }

    /// Every region range must index the lines of its own side, and together they must cover them,
    /// whatever the line breaks of the three texts.
    #[test]
    fn regions_cover_each_side_exactly_for_every_line_break_shape() {
        let texts = [
            "",
            "\n",
            "a",
            "a\n",
            "a\n\n",
            "a\r\n",
            "a\nb",
            "a\nb\n",
            "b\n",
            "a\nc\nb\n",
            "é\n🚀",
        ];
        for base in texts.map(Some).into_iter().chain([None]) {
            for ours in texts {
                for theirs in texts {
                    let model = MergeModel::compute(base, ours, theirs);
                    let case = format!("base {base:?}, ours {ours:?}, theirs {theirs:?}");
                    let (mut o, mut b, mut t, mut r) = (0, 0, 0, 0);
                    for region in &model.regions {
                        assert_eq!(region.ours_range.start, o, "{case}");
                        assert_eq!(region.theirs_range.start, t, "{case}");
                        assert_eq!(region.result_range.start, r, "{case}");
                        if model.has_base {
                            assert_eq!(region.base_range.start, b, "{case}");
                        }
                        o = region.ours_range.end;
                        b = region.base_range.end;
                        t = region.theirs_range.end;
                        r = region.result_range.end;
                    }
                    assert_eq!(o, model.ours_lines.len(), "{case}");
                    assert_eq!(b, model.base_lines.len(), "{case}");
                    assert_eq!(t, model.theirs_lines.len(), "{case}");
                    assert_eq!(r, model.result_lines.len(), "{case}");
                }
            }
        }
    }

    #[test]
    fn the_side_that_changed_the_final_line_break_wins() {
        let merged = |base: &str, ours: &str, theirs: &str| {
            let mut model = MergeModel::compute(Some(base), ours, theirs);
            model.accept_all_left();
            model.result_text()
        };
        assert_eq!(
            merged("a\nb", "x\nb", "a\nb\n"),
            "x\nb\n",
            "theirs added it"
        );
        assert_eq!(
            merged("a\nb\n", "x\nb\n", "a\nb"),
            "x\nb",
            "theirs removed it"
        );
        assert_eq!(merged("a\nb", "a\nb\n", "x\nb"), "x\nb\n", "ours added it");
        assert_eq!(
            merged("a\nb\n", "a\nb", "x\nb\n"),
            "x\nb",
            "ours removed it"
        );
    }

    #[test]
    fn computes_inline_word_diff_ranges_for_conflict_lines() {
        let model = MergeModel::compute(
            Some("tokio = \"0.9\"\n"),
            "tokio = \"1.0\"\n",
            "tokio = \"1.40\"\n",
        );
        let region = &model.regions[model.conflict_region_ids()[0]];
        let ours_inline = region.ours_inline_for(0);
        let theirs_inline = region.theirs_inline_for(0);
        assert_eq!(ours_inline.len(), 2);
        assert_eq!(&model.ours_lines[0][ours_inline[0].clone()], "1");
        assert_eq!(&model.ours_lines[0][ours_inline[1].clone()], "0");
        assert_eq!(theirs_inline.len(), 2);
        assert_eq!(&model.theirs_lines[0][theirs_inline[0].clone()], "1");
        assert_eq!(&model.theirs_lines[0][theirs_inline[1].clone()], "40");
    }

    #[test]
    fn sync_reports_the_lines_that_changed() {
        let mut model = MergeModel::compute(Some("a\nb\nc\n"), "a\nb\nc\n", "a\nb\nc\n");
        assert_eq!(model.sync_result_text("a\nb\nc\n"), None);
        let lines = |model: &mut MergeModel, text: &str| {
            model
                .sync_result_text(text)
                .map(|edit| edit.lines)
        };
        assert_eq!(lines(&mut model, "a\nbX\nc\n"), Some(1..2));
        // A line break splits one line into two: both are new.
        assert_eq!(lines(&mut model, "a\nb\nX\nc\n"), Some(1..3));
        // Lines removed leave nothing new, and an empty range is still a change.
        assert_eq!(lines(&mut model, "a\nc\n"), Some(1..1));
        assert_eq!(lines(&mut model, ""), Some(0..0));
    }

    /// Five lines with a conflict at the second one.
    fn conflict_at_line_one() -> MergeModel {
        MergeModel::compute(
            Some("a\nb\nc\nd\ne\n"),
            "a\nours\nc\nd\ne\n",
            "a\ntheirs\nc\nd\ne\n",
        )
    }

    #[test]
    fn a_key_in_a_line_no_conflict_waits_on_leaves_the_layout_alone() {
        let mut model = conflict_at_line_one();
        let before = model.regions.clone();
        let edit = model
            .sync_result_text("a\nb\nc\ndX\ne\n")
            .expect("a change");
        assert_eq!(edit.lines, 3..4);
        assert!(!edit.layout_changed);
        assert_eq!(model.regions, before);
    }

    #[test]
    fn a_key_in_a_conflict_resolves_it_and_then_leaves_the_layout_alone() {
        let mut model = conflict_at_line_one();
        assert_eq!(model.unresolved_conflict_count(), 1);
        let edit = model
            .sync_result_text("a\nbX\nc\nd\ne\n")
            .expect("a change");
        assert!(
            edit.layout_changed,
            "the band of the region is another color now"
        );
        assert_eq!(model.unresolved_conflict_count(), 0);
        let edit = model
            .sync_result_text("a\nbXY\nc\nd\ne\n")
            .expect("a change");
        assert!(!edit.layout_changed, "it was resolved by the first key");
    }

    #[test]
    fn a_line_break_or_a_line_removed_changes_the_layout_wherever_it_is() {
        let mut model = conflict_at_line_one();
        // After the last region: no region moves, but the line numbers do.
        assert!(
            model
                .sync_result_text("a\nb\nc\nd\ne\nf\n")
                .expect("a change")
                .layout_changed
        );
        assert!(
            model
                .sync_result_text("a\nb\nc\nd\ne\n")
                .expect("a change")
                .layout_changed
        );
        // Before the conflict: it moves a line down.
        let edit = model
            .sync_result_text("a\n\nb\nc\nd\ne\n")
            .expect("a change");
        assert!(edit.layout_changed);
    }
}
