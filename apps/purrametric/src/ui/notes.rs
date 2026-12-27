//! Shows what is new in a version, written as a small part of Markdown.

use std::ops::Range;

use gpui::{prelude::*, *};

use crate::theme::Palette;

#[derive(Debug, PartialEq)]
enum Block {
    Heading(String),
    Item(String),
    Text(String),
}

pub fn notes(markdown: &str, p: &Palette) -> Div {
    let blocks = blocks(markdown).into_iter().map(|block| match block {
        Block::Heading(text) => div().pt(px(6.0)).child(rich(&text)),
        Block::Text(text) => div().child(rich(&text)),
        Block::Item(text) => div()
            .flex()
            .gap(px(8.0))
            .child(div().flex_none().text_color(p.faint).child("•"))
            .child(div().flex_1().min_w_0().child(rich(&text))),
    });
    div().flex().flex_col().gap(px(6.0)).children(blocks)
}

/// Joins the lines an editor broke. Headings have a `#`, or are bold and alone on their line.
fn blocks(markdown: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut is_open = false;
    for line in markdown.lines() {
        let text = line.trim();
        let is_bold = text.len() > 4 && text.starts_with("**") && text.ends_with("**");
        if text.is_empty() {
            is_open = false;
        } else if text.starts_with('#') || is_bold {
            let title = text.trim_start_matches('#').trim().trim_matches('*');
            blocks.push(Block::Heading(format!("**{title}**")));
            is_open = false;
        } else if let Some(item) = text.strip_prefix("- ") {
            blocks.push(Block::Item(item.to_owned()));
            is_open = true;
        } else if let (true, Some(Block::Item(last) | Block::Text(last))) =
            (is_open, blocks.last_mut())
        {
            last.push(' ');
            last.push_str(text);
        } else {
            blocks.push(Block::Text(text.to_owned()));
            is_open = true;
        }
    }
    blocks
}

fn rich(text: &str) -> StyledText {
    let (text, bold) = without_marks(text);
    let bold = bold
        .into_iter()
        .map(|range| (range, FontWeight::SEMIBOLD.into()));
    StyledText::new(text).with_highlights(bold)
}

/// Takes out the marks for bold text and code, and tells where the bold text is then.
fn without_marks(text: &str) -> (String, Vec<Range<usize>>) {
    let mut plain = String::with_capacity(text.len());
    let mut bold = Vec::new();
    for (index, part) in text.split("**").enumerate() {
        let start = plain.len();
        plain.extend(part.chars().filter(|&c| c != '`'));
        if index % 2 == 1 {
            bold.push(start..plain.len());
        }
    }
    (plain, bold)
}

#[cfg(test)]
mod tests {
    use super::{Block, blocks, without_marks};

    #[test]
    fn broken_lines_become_one_item() {
        let markdown =
            "**New: presets**\n- Import `presets` from\n  other programs\n- More\n\nBye.";
        assert_eq!(
            blocks(markdown),
            [
                Block::Heading("**New: presets**".into()),
                Block::Item("Import `presets` from other programs".into()),
                Block::Item("More".into()),
                Block::Text("Bye.".into()),
            ]
        );
    }

    #[test]
    fn bold_text_is_found_after_taking_out_the_marks() {
        let (text, bold) = without_marks("Turn on **Höhen** in `EQ`");
        assert_eq!(text, "Turn on Höhen in EQ");
        assert_eq!(&text[bold[0].clone()], "Höhen");
        assert_eq!(bold.len(), 1);
    }
}
