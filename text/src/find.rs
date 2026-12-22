//! In-editor find (`CmdOrCtrl+F`): matching within the active document, match navigation,
//! visible-window highlight overlaying, and shared state between the find bar and editor pane.

use aimer::time::Duration;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use aimer::input::TextEditingController;
use aimer::input::input::{SpanStyle, StyledRange, TextSnapshot};
use aimer::{Color, FocusNode, Venus};

use crate::document::Document;
use refractor_base::redraw::Redraw;

/// Corner radius for find-match highlight pills, in logical pixels.
const MATCH_RADIUS: f32 = 3.0;
/// Outline stroke width for non-active find matches, in logical pixels.
const MATCH_BORDER_WIDTH: f32 = 1.0;

/// Maximum number of matches collected for a single document search so a single-character
/// query in a huge file stays responsive in debug builds.
pub const MAX_MATCHES: usize = 50_000;

/// Options controlling how in-editor find matches text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
}

/// Finds all non-overlapping byte ranges in `text` matching `query` under `options`,
/// in ascending byte order (capped at [`MAX_MATCHES`]).
pub fn find_matches(text: &TextSnapshot, query: &str, options: FindOptions) -> Vec<Range<usize>> {
    if query.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    let full = text.slice(0..text.len());
    let hay = full.as_ref();

    if options.case_sensitive {
        find_exact(hay, query, options.whole_word, &mut matches);
    } else if query.is_ascii() {
        find_ascii_case_insensitive(hay, query.as_bytes(), options.whole_word, &mut matches);
    } else {
        find_unicode_case_insensitive(hay, query, options.whole_word, &mut matches);
    }
    matches
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn has_word_boundaries(hay: &str, start: usize, end: usize) -> bool {
    let before_ok = hay[..start]
        .chars()
        .next_back()
        .is_none_or(|ch| !is_word_char(ch));
    let after_ok = hay[end..]
        .chars()
        .next()
        .is_none_or(|ch| !is_word_char(ch));
    before_ok && after_ok
}

fn find_exact(hay: &str, query: &str, whole_word: bool, out: &mut Vec<Range<usize>>) {
    let mut offset = 0;
    while offset <= hay.len() && out.len() < MAX_MATCHES {
        let Some(rel) = hay[offset..].find(query) else {
            break;
        };
        let start = offset + rel;
        let end = start + query.len();
        if !whole_word || has_word_boundaries(hay, start, end) {
            out.push(start..end);
            offset = end;
        } else {
            // Advance by one char so a rejected boundary doesn't skip an overlapping valid match.
            offset = start
                + hay[start..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
        }
    }
}

/// Fast byte-level ASCII case-insensitive search without allocating a lowercased copy of `hay`.
fn find_ascii_case_insensitive(
    hay: &str,
    needle: &[u8],
    whole_word: bool,
    out: &mut Vec<Range<usize>>,
) {
    let bytes = hay.as_bytes();
    let nlen = needle.len();
    if bytes.len() < nlen {
        return;
    }
    let first_lower = needle[0].to_ascii_lowercase();
    let first_upper = needle[0].to_ascii_uppercase();
    let mut i = 0;
    let limit = bytes.len() - nlen;
    while i <= limit && out.len() < MAX_MATCHES {
        let b = bytes[i];
        if (b == first_lower || b == first_upper) && bytes[i..i + nlen].eq_ignore_ascii_case(needle)
        {
            let end = i + nlen;
            if !whole_word || has_word_boundaries(hay, i, end) {
                out.push(i..end);
                i = end;
                continue;
            }
        }
        i += 1;
    }
}

/// Unicode case-insensitive search that maps each lowercased character back to its original byte
/// span in `hay`.
fn find_unicode_case_insensitive(
    hay: &str,
    query: &str,
    whole_word: bool,
    out: &mut Vec<Range<usize>>,
) {
    let needle: Vec<char> = query
        .chars()
        .flat_map(char::to_lowercase)
        .collect();
    if needle.is_empty() {
        return;
    }
    // Collect `(lower_char, orig_start, orig_end)` for each lowered character.
    let mut folded: Vec<(char, usize, usize)> = Vec::with_capacity(hay.len());
    for (byte_idx, ch) in hay.char_indices() {
        let byte_end = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            folded.push((lc, byte_idx, byte_end));
        }
    }
    if folded.len() < needle.len() {
        return;
    }
    let mut i = 0;
    let limit = folded.len() - needle.len();
    while i <= limit && out.len() < MAX_MATCHES {
        if (0..needle.len()).all(|j| folded[i + j].0 == needle[j]) {
            let start = folded[i].1;
            let end = folded[i + needle.len() - 1].2;
            if !whole_word || has_word_boundaries(hay, start, end) {
                out.push(start..end);
                i += needle.len();
                continue;
            }
        }
        i += 1;
    }
}

/// Returns the index of the first match starting at or after `caret`, wrapping to `0` if none.
pub fn nearest_match(matches: &[Range<usize>], caret: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    let idx = matches.partition_point(|range| range.start < caret);
    Some(if idx < matches.len() { idx } else { 0 })
}

/// Steps `current` forward (`delta > 0`) or backward (`delta < 0`) with wrap-around.
pub fn step_match(current: Option<usize>, count: usize, delta: isize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let idx = match current {
        Some(i) if i < count => i,
        _ => return Some(if delta >= 0 { 0 } else { count - 1 }),
    };
    let next = (idx as isize + delta).rem_euclid(count as isize) as usize;
    Some(next)
}

/// Overlays find-match highlights onto `base` for the visible byte `window`, preserving existing
/// foreground/syntax styles. The active match (`current`) gets a filled `current_bg` pill with a
/// `current_border` outline, while all other matches get an outline-only border in `match_outline`.
/// Cost is O(log M + visible matches).
pub fn highlight_matches(
    base: Vec<StyledRange>,
    matches: &[Range<usize>],
    current: Option<usize>,
    window: Range<usize>,
    match_outline: Color,
    current_bg: Color,
    current_border: Color,
) -> Vec<StyledRange> {
    if matches.is_empty() || window.is_empty() {
        return base;
    }
    let first = matches.partition_point(|range| range.end <= window.start);
    let mut visible: Vec<(Range<usize>, bool)> = Vec::new();
    for (offset, range) in matches[first..].iter().enumerate() {
        if range.start >= window.end {
            break;
        }
        let start = range.start.max(window.start);
        let end = range.end.min(window.end);
        if start < end {
            visible.push((start..end, current == Some(first + offset)));
        }
    }
    if visible.is_empty() {
        return base;
    }

    let apply = |mut style: SpanStyle, is_current: bool| -> SpanStyle {
        style.background_radius = Some(MATCH_RADIUS);
        style.border_width = Some(MATCH_BORDER_WIDTH);
        if is_current {
            style.background_color = Some(current_bg);
            style.border_color = Some(current_border);
        } else {
            style.background_color = None;
            style.border_color = Some(match_outline);
        }
        style
    };

    // Walk `base` runs and split them at visible match boundaries, stamping filled or outline decor
    // onto portions inside a match while filling any unstyled gaps inside matches.
    let mut out: Vec<StyledRange> = Vec::with_capacity(base.len() + visible.len() * 2);
    let mut covered: Vec<Range<usize>> = Vec::with_capacity(base.len());
    for run in base {
        let mut from = run.range.start;
        let m0 = visible.partition_point(|(r, _)| r.end <= run.range.start);
        for &(ref mrange, is_current) in &visible[m0..] {
            if mrange.start >= run.range.end {
                break;
            }
            if from < mrange.start {
                out.push(StyledRange::new(from..mrange.start, run.style));
            }
            let hit_start = from.max(mrange.start);
            let hit_end = run.range.end.min(mrange.end);
            if hit_start < hit_end {
                out.push(StyledRange::new(
                    hit_start..hit_end,
                    apply(run.style, is_current),
                ));
                covered.push(hit_start..hit_end);
                from = hit_end;
            }
        }
        if from < run.range.end {
            out.push(StyledRange::new(from..run.range.end, run.style));
        }
    }

    // Fill portions of visible matches that had no underlying syntax run.
    covered.sort_by_key(|r| (r.start, r.end));
    for (mrange, is_current) in visible {
        let style = apply(SpanStyle::new(), is_current);
        let mut cursor = mrange.start;
        let c0 = covered.partition_point(|r| r.end <= mrange.start);
        for cov in &covered[c0..] {
            if cov.start >= mrange.end {
                break;
            }
            if cursor < cov.start {
                out.push(StyledRange::new(cursor..cov.start, style));
            }
            cursor = cursor.max(cov.end);
        }
        if cursor < mrange.end {
            out.push(StyledRange::new(cursor..mrange.end, style));
        }
    }

    out.sort_by_key(|run| run.range.start);
    out
}

/// Maximum length in bytes of a selection that triggers occurrence highlighting.
const MAX_OCCURRENCE_QUERY: usize = 200;

/// Target text extracted from the caret's word or current selection for occurrence highlighting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OccurrenceQuery {
    pub text: String,
    pub whole_word: bool,
}

/// Extracts the word under the caret (whole-word) or the single-line non-whitespace selection
/// (exact substring) for occurrence highlighting.
pub fn occurrence_query(text: &TextSnapshot, selection: Range<usize>) -> Option<OccurrenceQuery> {
    let len = text.len();
    if len == 0 {
        return None;
    }
    let start = selection.start.min(len);
    let end = selection.end.clamp(start, len);
    if start < end {
        if end - start > MAX_OCCURRENCE_QUERY {
            return None;
        }
        let selected = text.slice(start..end);
        if selected.contains('\n') || selected.contains('\r') || selected.trim().is_empty() {
            return None;
        }
        return Some(OccurrenceQuery {
            text: selected.into_owned(),
            whole_word: false,
        });
    }

    // Empty selection: extract the identifier/word touching the caret on its line.
    let line = text.line_range(text.byte_to_line(start));
    let line_str = text.slice(line.clone());
    let local = start
        .saturating_sub(line.start)
        .min(line_str.len());
    if !line_str.is_char_boundary(local) {
        return None;
    }
    let word_start = line_str[..local]
        .char_indices()
        .rev()
        .take_while(|&(_, ch)| is_word_char(ch))
        .last()
        .map_or(local, |(idx, _)| idx);
    let word_end = line_str[local..]
        .char_indices()
        .take_while(|&(_, ch)| is_word_char(ch))
        .last()
        .map_or(local, |(idx, ch)| local + idx + ch.len_utf8());
    if word_start == word_end {
        return None;
    }
    let word = &line_str[word_start..word_end];
    if !word
        .chars()
        .any(|ch| ch.is_alphabetic() || ch == '_')
    {
        return None;
    }
    Some(OccurrenceQuery {
        text: word.to_owned(),
        whole_word: true,
    })
}

/// Highlights all visible occurrences of `query` in `window` with a subtle `fill` and `border`,
/// preserving existing syntax styles. Only highlights when at least 2 occurrences appear in
/// `window`, and only scans `window` (never the whole file).
pub fn highlight_occurrences(
    base: Vec<StyledRange>,
    text: &TextSnapshot,
    query: &OccurrenceQuery,
    window: Range<usize>,
    fill: Color,
    border: Color,
) -> Vec<StyledRange> {
    if query.text.is_empty() || window.is_empty() || text.is_empty() {
        return base;
    }
    let len = text.len();
    let w_start = window.start.min(len);
    let w_end = window.end.clamp(w_start, len);
    if w_start >= w_end {
        return base;
    }
    // Extend slice by up to 1 UTF-8 char on each side for accurate whole-word boundary checks.
    let mut scan_start = w_start.saturating_sub(4);
    while scan_start < w_start && !text.is_char_boundary(scan_start) {
        scan_start += 1;
    }
    let mut scan_end = (w_end + 4).min(len);
    while scan_end > w_end && !text.is_char_boundary(scan_end) {
        scan_end -= 1;
    }
    let slice = text.slice(scan_start..scan_end);
    let hay = slice.as_ref();
    let mut raw = Vec::new();
    find_exact(hay, &query.text, query.whole_word, &mut raw);
    let matches: Vec<Range<usize>> = raw
        .into_iter()
        .filter_map(|r| {
            let abs_start = scan_start + r.start;
            let abs_end = scan_start + r.end;
            (abs_end > w_start && abs_start < w_end)
                .then_some(abs_start.max(w_start)..abs_end.min(w_end))
        })
        .collect();
    if matches.len() < 2 {
        return base;
    }
    // Reuse `highlight_matches` with every occurrence styled uniformly as fill + border.
    // Pass `current = None`? No, we want both fill and border on every occurrence:
    let mut out: Vec<StyledRange> = Vec::with_capacity(base.len() + matches.len() * 2);
    let mut covered: Vec<Range<usize>> = Vec::with_capacity(base.len());
    let apply = |mut style: SpanStyle| -> SpanStyle {
        style.background_color = Some(fill);
        style.background_radius = Some(2.0);
        style.border_color = Some(border);
        style.border_width = Some(MATCH_BORDER_WIDTH);
        style
    };
    for run in base {
        let mut from = run.range.start;
        let m0 = matches.partition_point(|r| r.end <= run.range.start);
        for mrange in &matches[m0..] {
            if mrange.start >= run.range.end {
                break;
            }
            if from < mrange.start {
                out.push(StyledRange::new(from..mrange.start, run.style));
            }
            let hit_start = from.max(mrange.start);
            let hit_end = run.range.end.min(mrange.end);
            if hit_start < hit_end {
                out.push(StyledRange::new(hit_start..hit_end, apply(run.style)));
                covered.push(hit_start..hit_end);
                from = hit_end;
            }
        }
        if from < run.range.end {
            out.push(StyledRange::new(from..run.range.end, run.style));
        }
    }
    covered.sort_by_key(|r| (r.start, r.end));
    let gap_style = apply(SpanStyle::new());
    for mrange in matches {
        let mut cursor = mrange.start;
        let c0 = covered.partition_point(|r| r.end <= mrange.start);
        for cov in &covered[c0..] {
            if cov.start >= mrange.end {
                break;
            }
            if cursor < cov.start {
                out.push(StyledRange::new(cursor..cov.start, gap_style));
            }
            cursor = cursor.max(cov.end);
        }
        if cursor < mrange.end {
            out.push(StyledRange::new(cursor..mrange.end, gap_style));
        }
    }
    out.sort_by_key(|run| run.range.start);
    out
}

/// Shared in-editor Find bar state owned by `Workspace`.
pub struct FindState {
    open: Cell<bool>,
    controller: TextEditingController,
    focus: FocusNode,
    case_sensitive: Cell<bool>,
    whole_word: Cell<bool>,
    matches: RefCell<Vec<Range<usize>>>,
    current: Cell<Option<usize>>,
    /// Identity and text revision of the document that `matches` was computed for.
    cached_doc: Cell<Option<(u64, u64)>>,
    redraw: Redraw,
}

impl Default for FindState {
    fn default() -> Self {
        Self {
            open: Cell::new(false),
            controller: TextEditingController::new(),
            focus: FocusNode::new(),
            case_sensitive: Cell::new(false),
            whole_word: Cell::new(false),
            matches: RefCell::new(Vec::new()),
            current: Cell::new(None),
            cached_doc: Cell::new(None),
            redraw: Redraw::default(),
        }
    }
}

impl FindState {
    /// Delay before focusing the find field on initial open so the bar mounts first.
    const FOCUS_DELAY: Duration = Duration::from_millis(24);

    /// Whether the find bar is currently visible.
    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    /// The text controller of the find query input.
    pub fn controller(&self) -> TextEditingController {
        self.controller.clone()
    }

    /// The focus node of the find query input.
    pub fn focus(&self) -> FocusNode {
        self.focus.clone()
    }

    /// Current find options.
    pub fn options(&self) -> FindOptions {
        FindOptions {
            case_sensitive: self.case_sensitive.get(),
            whole_word: self.whole_word.get(),
        }
    }

    /// Current query string.
    pub fn query(&self) -> String {
        self.controller.value().text().into_owned()
    }

    /// Number of matches in the active document.
    pub fn match_count(&self) -> usize {
        self.matches.borrow().len()
    }

    /// 0-based index of the currently selected match, if any.
    pub fn current_index(&self) -> Option<usize> {
        self.current.get()
    }

    /// Registers a watcher notified whenever open state, query, options, or matches change.
    pub fn on_change(&self, hook: Rc<dyn Fn() -> bool>) {
        self.redraw.add(hook);
    }

    /// Opens the find bar for `document`. If `document` has a non-empty single-line selection,
    /// pre-fills the query with it. Selects the query text and focuses the find input.
    pub fn open_for(&self, document: &Document) {
        let was_open = self.open.replace(true);
        let value = document.controller.value();
        let sel = value.selection().range();
        if !sel.is_empty() {
            let selected = value.snapshot().slice(sel).into_owned();
            if !selected.contains('\n') && !selected.contains('\r') {
                self.controller.set_text(&selected);
            }
        }
        let len = self.controller.value().len();
        self.controller.select_bytes(0, len);
        self.recompute(document, true);
        self.redraw.fire();

        if was_open {
            self.focus.request_focus();
        } else if let Some(venus) = Venus::current() {
            let focus = self.focus.clone();
            let waited = venus.sleep(Self::FOCUS_DELAY);
            venus.spawn(async move {
                let _ = waited.await;
                focus.request_focus();
            });
        } else {
            self.focus.request_focus();
        }
    }

    /// Closes the find bar and returns focus to `document`, if any.
    pub fn close(&self, document: Option<&Document>) {
        let was_open = self.open.replace(false);
        self.matches.borrow_mut().clear();
        self.current.set(None);
        self.cached_doc.set(None);
        if was_open {
            if let Some(doc) = document {
                doc.focus.request_focus();
            }
            self.redraw.fire();
        }
    }

    /// Called when the user edits the find query: recomputes matches and jumps to the nearest one.
    pub fn query_changed(&self, document: Option<&Document>) {
        if let Some(doc) = document {
            self.recompute(doc, true);
        } else {
            self.matches.borrow_mut().clear();
            self.current.set(None);
            self.cached_doc.set(None);
        }
        self.redraw.fire();
    }

    /// Toggles case-sensitivity and recomputes matches.
    pub fn toggle_case_sensitive(&self, document: Option<&Document>) {
        self.case_sensitive
            .set(!self.case_sensitive.get());
        self.query_changed(document);
    }

    /// Toggles whole-word matching and recomputes matches.
    pub fn toggle_whole_word(&self, document: Option<&Document>) {
        self.whole_word.set(!self.whole_word.get());
        self.query_changed(document);
    }

    /// Ensures `matches` is up to date for `document` (called when switching tabs or editing the document).
    /// Returns `true` if matches were recomputed.
    pub fn sync_document(&self, document: &Document) -> bool {
        if !self.open.get() {
            return false;
        }
        let key = (document.id, document.controller.revision());
        if self.cached_doc.get() == Some(key) {
            return false;
        }
        self.recompute(document, false);
        self.redraw.fire();
        true
    }

    /// Moves to the next (`+1`) or previous (`-1`) match in `document` and scrolls it into view.
    pub fn step(&self, document: &Document, delta: isize) {
        if !self.open.get() {
            return;
        }
        let key = (document.id, document.controller.revision());
        if self.cached_doc.get() != Some(key) {
            self.recompute(document, false);
        }
        let next = {
            let matches = self.matches.borrow();
            step_match(self.current.get(), matches.len(), delta)
        };
        self.current.set(next);
        if let Some(idx) = next {
            let range = self.matches.borrow()[idx].clone();
            document.controller.locate(range);
            aimer::events::window::request_animation_frame();
        }
        self.redraw.fire();
    }

    /// Overlays match highlights onto `base` for `window` when find is open for `doc_id`.
    pub fn highlight(
        &self,
        doc_id: u64,
        base: Vec<StyledRange>,
        window: Range<usize>,
        match_outline: Color,
        current_bg: Color,
        current_border: Color,
    ) -> Vec<StyledRange> {
        if !self.open.get() || self.cached_doc.get().map(|(id, _)| id) != Some(doc_id) {
            return base;
        }
        let matches = self.matches.borrow();
        highlight_matches(
            base,
            &matches,
            self.current.get(),
            window,
            match_outline,
            current_bg,
            current_border,
        )
    }

    fn recompute(&self, document: &Document, locate: bool) {
        let query = self.query();
        let snapshot = document.controller.snapshot();
        let found = find_matches(&snapshot, &query, self.options());
        let caret = document
            .controller
            .value()
            .selection()
            .range()
            .start;
        let next = nearest_match(&found, caret);
        let locate_range = if locate {
            next.map(|idx| found[idx].clone())
        } else {
            None
        };
        *self.matches.borrow_mut() = found;
        self.current.set(next);
        self.cached_doc
            .set(Some((document.id, document.controller.revision())));
        if let Some(range) = locate_range {
            document.controller.locate(range);
            aimer::events::window::request_animation_frame();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(text: &str) -> TextSnapshot {
        TextSnapshot::from_text(text)
    }

    #[test]
    fn empty_query_and_empty_text_produce_no_matches() {
        assert!(find_matches(&snap("hello"), "", FindOptions::default()).is_empty());
        assert!(find_matches(&snap(""), "hello", FindOptions::default()).is_empty());
    }

    #[test]
    fn finds_case_insensitive_and_case_sensitive_non_overlapping_matches() {
        let text = snap("Foo foo FOO aaaa");
        assert_eq!(
            find_matches(&text, "foo", FindOptions::default()),
            vec![0..3, 4..7, 8..11]
        );
        assert_eq!(
            find_matches(
                &text,
                "foo",
                FindOptions {
                    case_sensitive: true,
                    whole_word: false
                }
            ),
            vec![4..7]
        );
        assert_eq!(
            find_matches(&text, "aa", FindOptions::default()),
            vec![12..14, 14..16],
            "matches are non-overlapping"
        );
    }

    #[test]
    fn handles_crlf_no_trailing_newline_multibyte_combining_marks_and_long_lines() {
        // Single line with no trailing newline and multi-byte UTF-8 + combining mark.
        let text = snap("caf\u{e9} CAF\u{c9} e\u{301} end");
        let hits = find_matches(&text, "caf\u{e9}", FindOptions::default());
        assert_eq!(hits.len(), 2);
        assert_eq!(text.slice(hits[0].clone()).as_ref(), "caf\u{e9}");
        assert_eq!(text.slice(hits[1].clone()).as_ref(), "CAF\u{c9}");

        // CRLF line endings.
        let crlf = snap("one\r\ntwo\r\none");
        assert_eq!(
            find_matches(&crlf, "one", FindOptions::default()),
            vec![0..3, 10..13]
        );

        // Very long line.
        let long = format!("{}needle{}", "x".repeat(20_000), "y".repeat(20_000));
        let long_snap = snap(&long);
        assert_eq!(
            find_matches(&long_snap, "needle", FindOptions::default()),
            vec![20_000..20_006]
        );
    }

    #[test]
    fn whole_word_checks_identifier_boundaries() {
        let text = snap("foo foobar _foo foo_1 (foo)");
        let opts = FindOptions {
            case_sensitive: false,
            whole_word: true,
        };
        assert_eq!(find_matches(&text, "foo", opts), vec![0..3, 23..26]);
    }

    #[test]
    fn nearest_and_step_wrap_around() {
        let matches = vec![2..5, 10..13, 20..23];
        assert_eq!(nearest_match(&matches, 0), Some(0));
        assert_eq!(nearest_match(&matches, 10), Some(1));
        assert_eq!(nearest_match(&matches, 11), Some(2));
        assert_eq!(nearest_match(&matches, 25), Some(0));
        assert_eq!(nearest_match(&[], 0), None);

        assert_eq!(step_match(Some(0), 3, 1), Some(1));
        assert_eq!(step_match(Some(2), 3, 1), Some(0));
        assert_eq!(step_match(Some(0), 3, -1), Some(2));
        assert_eq!(step_match(None, 3, 1), Some(0));
        assert_eq!(step_match(None, 3, -1), Some(2));
        assert_eq!(step_match(Some(0), 0, 1), None);
    }

    #[test]
    fn highlight_matches_uses_fill_for_current_and_outline_for_other_matches() {
        let fg = Color::Rgb(100, 150, 200);
        let outline = Color::Rgba(255, 100, 180, 115);
        let active_bg = Color::Rgba(255, 100, 180, 82);
        let active_border = Color::Rgba(255, 100, 180, 217);
        let base = vec![StyledRange::new(0..10, SpanStyle::new().color(fg))];
        let matches = vec![2..5, 12..15];
        let out = highlight_matches(
            base,
            &matches,
            Some(0),
            0..10,
            outline,
            active_bg,
            active_border,
        );
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].range, 0..2);
        assert_eq!(out[0].style.background_color, None);
        assert_eq!(out[0].style.border_color, None);
        // Active match uses filled background with border.
        assert_eq!(out[1].range, 2..5);
        assert_eq!(out[1].style.color, Some(fg));
        assert_eq!(out[1].style.background_color, Some(active_bg));
        assert_eq!(out[1].style.border_color, Some(active_border));
        assert_eq!(out[1].style.border_width, Some(MATCH_BORDER_WIDTH));
        assert_eq!(out[2].range, 5..10);
        assert_eq!(out[2].style.background_color, None);

        // Non-current match uses outline only without fill.
        let other_out = highlight_matches(
            Vec::new(),
            &matches,
            Some(0),
            10..20,
            outline,
            active_bg,
            active_border,
        );
        assert_eq!(other_out.len(), 1);
        assert_eq!(other_out[0].range, 12..15);
        assert_eq!(other_out[0].style.background_color, None);
        assert_eq!(other_out[0].style.border_color, Some(outline));
        assert_eq!(other_out[0].style.border_width, Some(MATCH_BORDER_WIDTH));
    }

    #[test]
    fn occurrence_query_extracts_word_at_caret_or_single_line_selection() {
        let text = snap("impl Private for &TcpStream {}\nlet n = 42;\n");
        // Caret inside `Private` (starts at byte 5).
        assert_eq!(
            occurrence_query(&text, 7..7),
            Some(OccurrenceQuery {
                text: "Private".into(),
                whole_word: true,
            })
        );
        // Caret on whitespace or pure number yields None.
        assert_eq!(
            occurrence_query(&text, 4..4),
            Some(OccurrenceQuery {
                text: "impl".into(),
                whole_word: true
            })
        );
        assert_eq!(
            occurrence_query(&text, 40..40),
            None,
            "pure digits are ignored"
        );
        // Single-line selection uses exact substring (not whole_word).
        assert_eq!(
            occurrence_query(&text, 5..9),
            Some(OccurrenceQuery {
                text: "Priv".into(),
                whole_word: false,
            })
        );
        // Multi-line or whitespace-only selections yield None.
        assert_eq!(occurrence_query(&text, 25..35), None);
        assert_eq!(occurrence_query(&text, 4..5), None);
    }

    #[test]
    fn highlight_occurrences_boxes_matching_occurrences_only_when_two_or_more_exist() {
        let text = snap("impl Private for &TcpStream {}\nimpl Private for TcpStream {}\n");
        let query = OccurrenceQuery {
            text: "Private".into(),
            whole_word: true,
        };
        let fill = Color::Rgba(255, 255, 255, 20);
        let border = Color::Rgba(255, 255, 255, 90);
        let out = highlight_occurrences(Vec::new(), &text, &query, 0..text.len(), fill, border);
        assert_eq!(out.len(), 2);
        assert_eq!(text.slice(out[0].range.clone()).as_ref(), "Private");
        assert_eq!(text.slice(out[1].range.clone()).as_ref(), "Private");
        assert_eq!(out[0].style.background_color, Some(fill));
        assert_eq!(out[0].style.border_color, Some(border));

        // Only one occurrence in the window -> returns base unchanged.
        let single = highlight_occurrences(Vec::new(), &text, &query, 0..30, fill, border);
        assert!(single.is_empty());
    }
}
