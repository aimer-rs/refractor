//! Whether a formatted text says what the text it was made from said.

use aimer::markdown::{MarkdownBlock, MarkdownDocument, MarkdownInline};

use super::syntax::SPACE;

/// Compares what the preview's parser reads in `before` and in `after`, where the places of line breaks in a paragraph do
/// not count, and the letters of the two, which also covers what the parser drops: comments and unused definitions.
pub(super) fn same_content(before: &str, after: &str) -> Result<(), String> {
    if before == after {
        return Ok(());
    }
    let mut was = MarkdownDocument::parse(before)
        .map_err(|error| format!("it cannot be checked: {error}"))?;
    let changed = || "formatting would change what the document says".to_owned();
    let mut is = MarkdownDocument::parse(after).map_err(|_| changed())?;
    was.blocks.iter_mut().for_each(normalize);
    is.blocks.iter_mut().for_each(normalize);
    let letters = |text: &'_ str| {
        text.chars()
            .filter(|c| c.is_alphabetic())
            .collect::<String>()
    };
    if was == is && letters(before) == letters(after) {
        Ok(())
    } else {
        Err(changed())
    }
}

fn normalize(block: &mut MarkdownBlock) {
    match block {
        MarkdownBlock::Heading { content, .. } => normalize_inlines(content),
        MarkdownBlock::Paragraph(content) => normalize_inlines(content),
        MarkdownBlock::Blockquote(blocks)
        | MarkdownBlock::FootnoteDefinition { blocks, .. }
        | MarkdownBlock::Aligned { blocks, .. } => blocks.iter_mut().for_each(normalize),
        MarkdownBlock::Details {
            summary, blocks, ..
        } => {
            normalize_inlines(summary);
            blocks.iter_mut().for_each(normalize);
        }
        MarkdownBlock::List { items, .. } => items
            .iter_mut()
            .for_each(|item| item.blocks.iter_mut().for_each(normalize)),
        MarkdownBlock::Table { rows, .. } => rows
            .iter_mut()
            .for_each(|row| row.cells.iter_mut().for_each(normalize_inlines)),
        _ => {}
    }
}

/// Makes a line break in a paragraph a space, joins the runs of text, and makes each run of space in them one.
fn normalize_inlines(inlines: &mut Vec<MarkdownInline>) {
    let mut out = Vec::with_capacity(inlines.len());
    let mut text = String::new();
    let flush = |text: &mut String, out: &mut Vec<MarkdownInline>| {
        let words = text.split([' ', '\t', '\n', '\r']);
        let mut joined = String::with_capacity(text.len());
        for (at, word) in words.enumerate() {
            if at > 0 && !joined.ends_with(' ') {
                joined.push(' ');
            }
            joined.push_str(word);
        }
        // The space beside a break that is shown, or at an end, is not shown.
        if matches!(out.last(), None | Some(MarkdownInline::HardBreak)) {
            joined = joined.trim_start_matches(' ').to_owned();
        }
        if !joined.is_empty() {
            out.push(MarkdownInline::Text(joined.into()));
        }
        text.clear();
    };
    for mut inline in std::mem::take(inlines) {
        match &mut inline {
            MarkdownInline::Text(part) => {
                text.push_str(part);
                continue;
            }
            MarkdownInline::SoftBreak => {
                text.push(' ');
                continue;
            }
            MarkdownInline::HardBreak => text.truncate(text.trim_end_matches(SPACE).len()),
            MarkdownInline::Emphasis(children)
            | MarkdownInline::Strong(children)
            | MarkdownInline::Delete(children)
            | MarkdownInline::Link {
                content: children, ..
            } => normalize_inlines(children),
            MarkdownInline::Code(code) if code.contains('\n') => *code = one_line(code).into(),
            MarkdownInline::Image { alt, .. } if alt.contains('\n') => *alt = one_line(alt).into(),
            _ => {}
        }
        flush(&mut text, &mut out);
        out.push(inline);
    }
    text.truncate(text.trim_end_matches(SPACE).len());
    flush(&mut text, &mut out);
    *inlines = out;
}

/// `text` with each line break, and the space around it, as one space: what a code span or the text of an image says.
fn one_line(text: &str) -> String {
    text.split('\n')
        .map(|line| line.trim_matches(SPACE))
        .collect::<Vec<_>>()
        .join(" ")
}
