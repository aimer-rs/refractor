//! Inline word/token-level diffing for paired modified lines.

use std::collections::HashMap;
use std::ops::Range;

/// Maximum tokens per line for inline word-level diffing; longer lines skip inline highlights
/// so minified or generated lines never stall the UI.
const MAX_INLINE_TOKENS: usize = 512;

/// Maximum Myers edit distance for inline token diffing.
const MAX_INLINE_D: usize = 256;

/// Computes changed byte ranges on `left` and `right` by tokenizing both lines into UTF-8-safe
/// word, whitespace, and punctuation segments and finding their shortest edit script.
pub fn inline_diff(left: &str, right: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if left == right {
        return (Vec::new(), Vec::new());
    }
    if left.is_empty() {
        return (Vec::new(), vec![0..right.len()]);
    }
    if right.is_empty() {
        return (vec![0..left.len()], Vec::new());
    }

    let left_tokens = tokenize(left);
    let right_tokens = tokenize(right);
    if left_tokens.len() > MAX_INLINE_TOKENS || right_tokens.len() > MAX_INLINE_TOKENS {
        return (Vec::new(), Vec::new());
    }

    // Strip common prefix and suffix tokens.
    let mut prefix = 0;
    while prefix < left_tokens.len()
        && prefix < right_tokens.len()
        && left[left_tokens[prefix].clone()] == right[right_tokens[prefix].clone()]
    {
        prefix += 1;
    }

    let mut suffix = 0;
    while suffix < left_tokens.len() - prefix
        && suffix < right_tokens.len() - prefix
        && left[left_tokens[left_tokens.len() - 1 - suffix].clone()]
            == right[right_tokens[right_tokens.len() - 1 - suffix].clone()]
    {
        suffix += 1;
    }

    let l_mid = &left_tokens[prefix..left_tokens.len() - suffix];
    let r_mid = &right_tokens[prefix..right_tokens.len() - suffix];

    if l_mid.is_empty() && r_mid.is_empty() {
        return (Vec::new(), Vec::new());
    }
    if l_mid.is_empty() {
        let range = r_mid.first().expect("non-empty").start..r_mid.last().expect("non-empty").end;
        return (Vec::new(), vec![range]);
    }
    if r_mid.is_empty() {
        let range = l_mid.first().expect("non-empty").start..l_mid.last().expect("non-empty").end;
        return (vec![range], Vec::new());
    }

    // Intern tokens to u32 IDs.
    let mut interner: HashMap<&str, u32> = HashMap::with_capacity(l_mid.len() + r_mid.len());
    let mut next_id: u32 = 0;

    let l_ids: Vec<u32> = l_mid
        .iter()
        .map(|r| intern_str(&mut interner, &mut next_id, &left[r.clone()]))
        .collect();
    let r_ids: Vec<u32> = r_mid
        .iter()
        .map(|r| intern_str(&mut interner, &mut next_id, &right[r.clone()]))
        .collect();

    let ops = myers_diff(&l_ids, &r_ids, MAX_INLINE_D);

    let mut left_ranges: Vec<Range<usize>> = Vec::new();
    let mut right_ranges: Vec<Range<usize>> = Vec::new();

    for op in ops {
        match op {
            EditOp::Equal(_, _) => {}
            EditOp::Delete(l_idx) => push_merged(&mut left_ranges, l_mid[l_idx].clone()),
            EditOp::Insert(r_idx) => push_merged(&mut right_ranges, r_mid[r_idx].clone()),
        }
    }

    (left_ranges, right_ranges)
}

pub(crate) fn intern_str<'a>(
    map: &mut HashMap<&'a str, u32>,
    next_id: &mut u32,
    s: &'a str,
) -> u32 {
    *map.entry(s).or_insert_with(|| {
        let id = *next_id;
        *next_id += 1;
        id
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditOp {
    Equal(usize, usize),
    Delete(usize),
    Insert(usize),
}

/// Myers O(ND) shortest edit script on interned `u32` sequences.
/// Falls back to a single delete-all + insert-all if the edit distance exceeds `max_d`.
pub(crate) fn myers_diff(a: &[u32], b: &[u32], max_d: usize) -> Vec<EditOp> {
    let n = a.len();
    let m = b.len();
    if n == 0 {
        return (0..m).map(EditOp::Insert).collect();
    }
    if m == 0 {
        return (0..n).map(EditOp::Delete).collect();
    }

    let limit = (n + m).min(max_d);
    let offset = limit as isize;
    let width = 2 * limit + 1;
    let mut v = vec![0isize; width];
    let mut trace: Vec<Vec<isize>> = Vec::new();

    let mut found_d: Option<usize> = None;
    'outer: for d in 0..=limit {
        trace.push(v.clone());
        let d_i = d as isize;
        let mut k = -d_i;
        while k <= d_i {
            let idx = (k + offset) as usize;
            let mut x = if k == -d_i || (k != d_i && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            let mut y = x - k;
            while (x as usize) < n && (y as usize) < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if (x as usize) >= n && (y as usize) >= m {
                found_d = Some(d);
                break 'outer;
            }
            k += 2;
        }
    }

    let Some(final_d) = found_d else {
        // Fallback: treat entire window as replaced.
        let mut ops = Vec::with_capacity(n + m);
        for i in 0..n {
            ops.push(EditOp::Delete(i));
        }
        for j in 0..m {
            ops.push(EditOp::Insert(j));
        }
        return ops;
    };

    // Backtrack through `trace`.
    let mut ops = Vec::with_capacity(n + m);
    let mut x = n as isize;
    let mut y = m as isize;

    for d in (1..=final_d).rev() {
        let prev_v = &trace[d];
        let d_i = d as isize;
        let k = x - y;
        let idx = (k + offset) as usize;

        let prev_k = if k == -d_i || (k != d_i && prev_v[idx - 1] < prev_v[idx + 1]) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = prev_v[(prev_k + offset) as usize];
        let prev_y = prev_x - prev_k;

        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            ops.push(EditOp::Equal(x as usize, y as usize));
        }
        if x == prev_x {
            y -= 1;
            ops.push(EditOp::Insert(y as usize));
        } else {
            x -= 1;
            ops.push(EditOp::Delete(x as usize));
        }
    }

    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        ops.push(EditOp::Equal(x as usize, y as usize));
    }

    ops.reverse();
    ops
}

fn push_merged(ranges: &mut Vec<Range<usize>>, next: Range<usize>) {
    if let Some(last) = ranges.last_mut()
        && last.end == next.start
    {
        last.end = next.end;
        return;
    }
    ranges.push(next);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    Punct,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else if ch.is_whitespace() {
        CharClass::Space
    } else {
        CharClass::Punct
    }
}

/// Splits `line` into contiguous UTF-8 byte ranges of words, whitespace runs, or individual
/// punctuation characters so inline diffs highlight exact identifiers and delimiters.
fn tokenize(line: &str) -> Vec<Range<usize>> {
    let mut tokens = Vec::new();
    let mut iter = line.char_indices().peekable();
    while let Some((start, ch)) = iter.next() {
        let class = char_class(ch);
        let mut end = start + ch.len_utf8();
        if class != CharClass::Punct {
            while let Some(&(next_idx, next_ch)) = iter.peek() {
                if char_class(next_ch) == class {
                    end = next_idx + next_ch.len_utf8();
                    iter.next();
                } else {
                    break;
                }
            }
        }
        tokens.push(start..end);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_lines_have_no_inline_ranges() {
        let (l, r) = inline_diff("let x = 42;", "let x = 42;");
        assert!(l.is_empty());
        assert!(r.is_empty());
    }

    #[test]
    fn highlights_changed_identifier_and_inserted_braces() {
        let left = "use aimer::range::Slider;";
        let right = "use aimer::range::{RangeChangeCallback, Slider};";
        let (l, r) = inline_diff(left, right);
        assert!(l.is_empty());
        let right_parts: Vec<&str> = r.iter().map(|rg| &right[rg.clone()]).collect();
        assert_eq!(right_parts, vec!["{RangeChangeCallback, ", "}"]);
    }

    #[test]
    fn highlights_replaced_word_on_both_sides() {
        let left = "    AimerApp, ChildBuilder, Column,";
        let right = "    AimerApp, BuildContextRetain, Column,";
        let (l, r) = inline_diff(left, right);
        assert_eq!(
            l.iter()
                .map(|rg| &left[rg.clone()])
                .collect::<Vec<_>>(),
            vec!["ChildBuilder"]
        );
        assert_eq!(
            r.iter()
                .map(|rg| &right[rg.clone()])
                .collect::<Vec<_>>(),
            vec!["BuildContextRetain"]
        );
    }

    #[test]
    fn handles_multibyte_utf8_and_combining_marks_safely() {
        let left = "let s = \"café\u{0301} 世界\";";
        let right = "let s = \"café\u{0301} 宇宙\";";
        let (l, r) = inline_diff(left, right);
        for rg in &l {
            assert!(left.is_char_boundary(rg.start));
            assert!(left.is_char_boundary(rg.end));
        }
        for rg in &r {
            assert!(right.is_char_boundary(rg.start));
            assert!(right.is_char_boundary(rg.end));
        }
        assert_eq!(
            l.iter()
                .map(|rg| &left[rg.clone()])
                .collect::<Vec<_>>(),
            vec!["世界"]
        );
        assert_eq!(
            r.iter()
                .map(|rg| &right[rg.clone()])
                .collect::<Vec<_>>(),
            vec!["宇宙"]
        );
    }
}
