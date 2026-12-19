use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use teloxide::types::CopyTextButton;

use crate::buttons::{ButtonStyle, DisabledButton};

/// Bot API 10.x `RichText` subset for structured rich messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RichText {
    Plain(String),
    List(Vec<RichText>),
    Node(Box<RichTextNode>),
}

/// Tagged rich text formatting nodes (`bold`, `italic`, `code`, `url`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RichTextNode {
    Bold { text: RichText },
    Italic { text: RichText },
    Code { text: RichText },
    Url { text: RichText, url: String },
}

impl RichText {
    pub fn plain(text: impl Into<String>) -> Self {
        Self::Plain(text.into())
    }

    pub fn bold(text: impl Into<RichText>) -> Self {
        Self::Node(Box::new(RichTextNode::Bold { text: text.into() }))
    }

    pub fn italic(text: impl Into<RichText>) -> Self {
        Self::Node(Box::new(RichTextNode::Italic { text: text.into() }))
    }

    pub fn code(text: impl Into<RichText>) -> Self {
        Self::Node(Box::new(RichTextNode::Code { text: text.into() }))
    }

    pub fn url(text: impl Into<RichText>, url: impl Into<String>) -> Self {
        Self::Node(Box::new(RichTextNode::Url {
            text: text.into(),
            url: url.into(),
        }))
    }
}

impl From<String> for RichText {
    fn from(value: String) -> Self {
        Self::Plain(value)
    }
}

impl From<&str> for RichText {
    fn from(value: &str) -> Self {
        Self::Plain(value.to_owned())
    }
}

/// Horizontal cell alignment for `RichBlockTableCell` (required by Bot API 10.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Vertical cell alignment for `RichBlockTableCell` (required by Bot API 10.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableValign {
    Top,
    #[default]
    Middle,
    Bottom,
}

/// Bot API 10.x `RichBlockTableCell`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichBlockTableCell {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<RichText>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_header: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colspan: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rowspan: Option<u32>,
    pub align: TableAlign,
    pub valign: TableValign,
}

impl RichBlockTableCell {
    pub fn header(text: impl Into<RichText>, align: TableAlign) -> Self {
        Self {
            text: Some(text.into()),
            is_header: Some(true),
            colspan: None,
            rowspan: None,
            align,
            valign: TableValign::Middle,
        }
    }

    pub fn cell(text: impl Into<RichText>, align: TableAlign) -> Self {
        Self {
            text: Some(text.into()),
            is_header: None,
            colspan: None,
            rowspan: None,
            align,
            valign: TableValign::Middle,
        }
    }
}

/// Bot API 10.x `RichMessageButton` for `InputRichBlockButtons`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichMessageButton {
    pub text: RichText,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<ButtonStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub copy_text: Option<CopyTextButton>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled: Option<DisabledButton>,
}

/// Compact Bot API 10.x `InputRichBlock` subset covering structured text, tables,
/// accordions, pull quotes, buttons, and thinking indicators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputRichBlock {
    #[serde(rename = "heading")]
    SectionHeading {
        text: RichText,
        /// Relative size 1..=6 (1 is largest).
        size: u8,
    },
    Paragraph {
        text: RichText,
    },
    Table {
        cells: Vec<Vec<RichBlockTableCell>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_bordered: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_striped: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_compact: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        caption: Option<RichText>,
    },
    Details {
        summary: RichText,
        blocks: Vec<InputRichBlock>,
        #[serde(skip_serializing_if = "Option::is_none")]
        is_open: Option<bool>,
    },
    Divider {},
    Footer {
        text: RichText,
    },
    #[serde(rename = "pullquote")]
    PullQuotation {
        text: RichText,
        #[serde(skip_serializing_if = "Option::is_none")]
        credit: Option<RichText>,
    },
    Buttons {
        buttons: Vec<RichMessageButton>,
        #[serde(skip_serializing_if = "Option::is_none")]
        align: Option<TableAlign>,
    },
    Thinking {
        text: RichText,
    },
}

/// Bot API 10.x `InputRichMessage`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputRichMessage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<InputRichBlock>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_rtl: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip_entity_detection: Option<bool>,
}

impl InputRichMessage {
    pub fn from_blocks(blocks: Vec<InputRichBlock>) -> Self {
        Self {
            blocks: Some(blocks),
            ..Self::default()
        }
    }

    pub fn from_html(html: impl Into<String>) -> Self {
        Self {
            html: Some(html.into()),
            ..Self::default()
        }
    }
}

/// Column definition for [`TableSpec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableColumn {
    pub header: String,
    pub align: TableAlign,
    /// Maximum visible character width in monospace HTML fallback.
    pub max_chars: usize,
}

impl TableColumn {
    pub fn left(header: impl Into<String>, max_chars: usize) -> Self {
        Self {
            header: header.into(),
            align: TableAlign::Left,
            max_chars,
        }
    }

    pub fn right(header: impl Into<String>, max_chars: usize) -> Self {
        Self {
            header: header.into(),
            align: TableAlign::Right,
            max_chars,
        }
    }
}

/// Dual-target leaderboard / report IR that renders to both Bot API 10.x
/// [`InputRichMessage`] and a clean Telegram HTML fallback.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableSpec {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub columns: Vec<TableColumn>,
    pub rows: Vec<Vec<String>>,
    pub details_summary: Option<String>,
    pub details_body: Option<String>,
    pub footer: Option<String>,
    pub is_striped: bool,
    pub is_compact: bool,
}

impl TableSpec {
    /// Renders into a structured [`InputRichMessage`].
    pub fn to_rich_message(&self) -> InputRichMessage {
        let mut blocks = Vec::new();
        if let Some(title) = self.title.as_deref().filter(|s| !s.is_empty()) {
            blocks.push(InputRichBlock::SectionHeading {
                text: RichText::plain(title),
                size: 3,
            });
        }
        if let Some(sub) = self.subtitle.as_deref().filter(|s| !s.is_empty()) {
            blocks.push(InputRichBlock::Paragraph {
                text: RichText::italic(sub),
            });
        }

        if !self.columns.is_empty() {
            let mut cells = Vec::with_capacity(self.rows.len() + 1);
            cells.push(
                self.columns
                    .iter()
                    .map(|c| RichBlockTableCell::header(c.header.as_str(), c.align))
                    .collect(),
            );
            for row in &self.rows {
                let rendered_row = self
                    .columns
                    .iter()
                    .enumerate()
                    .map(|(idx, col)| {
                        let val = row.get(idx).map(String::as_str).unwrap_or("");
                        RichBlockTableCell::cell(val, col.align)
                    })
                    .collect();
                cells.push(rendered_row);
            }
            blocks.push(InputRichBlock::Table {
                cells,
                is_bordered: None,
                is_striped: Some(self.is_striped),
                is_compact: Some(self.is_compact),
                caption: None,
            });
        }

        if let (Some(summary), Some(body)) = (
            self.details_summary.as_deref().filter(|s| !s.is_empty()),
            self.details_body.as_deref().filter(|s| !s.is_empty()),
        ) {
            blocks.push(InputRichBlock::Details {
                summary: RichText::plain(summary),
                blocks: vec![InputRichBlock::Paragraph {
                    text: RichText::plain(body),
                }],
                is_open: Some(false),
            });
        }

        if let Some(footer) = self.footer.as_deref().filter(|s| !s.is_empty()) {
            blocks.push(InputRichBlock::Footer {
                text: RichText::plain(footer),
            });
        }

        InputRichMessage::from_blocks(blocks)
    }

    /// Renders into a clean Telegram HTML fallback (safe for all Telegram clients).
    pub fn to_html_fallback(&self) -> String {
        let mut out = String::new();
        if let Some(title) = self.title.as_deref().filter(|s| !s.is_empty()) {
            let _ = writeln!(out, "<b>{}</b>", escape_html(title));
        }
        if let Some(sub) = self.subtitle.as_deref().filter(|s| !s.is_empty()) {
            let _ = writeln!(out, "<i>{}</i>", escape_html(sub));
        }

        if !self.columns.is_empty() && !self.rows.is_empty() {
            let mut widths: Vec<usize> = self
                .columns
                .iter()
                .map(|c| c.header.chars().count().min(c.max_chars.max(1)))
                .collect();
            for row in &self.rows {
                for (idx, col) in self.columns.iter().enumerate() {
                    let cell_len = row
                        .get(idx)
                        .map(|s| s.chars().count())
                        .unwrap_or(0)
                        .min(col.max_chars.max(1));
                    if cell_len > widths[idx] {
                        widths[idx] = cell_len;
                    }
                }
            }

            let mut table = String::new();
            write_monospace_row(
                &mut table,
                &self.columns,
                &widths,
                self.columns.iter().map(|c| c.header.as_str()),
            );
            table.push('\n');
            for row in &self.rows {
                write_monospace_row(
                    &mut table,
                    &self.columns,
                    &widths,
                    (0..self.columns.len()).map(|i| row.get(i).map(String::as_str).unwrap_or("")),
                );
                table.push('\n');
            }
            if !out.is_empty() {
                out.push('\n');
            }
            let _ = writeln!(out, "<pre>{}</pre>", escape_html(table.trim_end()));
        }

        if let (Some(summary), Some(body)) = (
            self.details_summary.as_deref().filter(|s| !s.is_empty()),
            self.details_body.as_deref().filter(|s| !s.is_empty()),
        ) {
            let _ = writeln!(
                out,
                "<blockquote expandable><b>{}</b>\n{}</blockquote>",
                escape_html(summary),
                escape_html(body)
            );
        }

        if let Some(footer) = self.footer.as_deref().filter(|s| !s.is_empty()) {
            let _ = write!(out, "<i>{}</i>", escape_html(footer));
        }

        out.trim_end().to_owned()
    }
}

fn write_monospace_row<'a>(
    out: &mut String,
    columns: &[TableColumn],
    widths: &[usize],
    cells: impl Iterator<Item = &'a str>,
) {
    for (idx, (col, raw)) in columns.iter().zip(cells).enumerate() {
        if idx > 0 {
            out.push_str("  ");
        }
        let max_w = widths[idx];
        let truncated = truncate_chars(raw, max_w);
        let len = truncated.chars().count();
        let pad = max_w.saturating_sub(len);
        match col.align {
            TableAlign::Left => {
                out.push_str(&truncated);
                for _ in 0..pad {
                    out.push(' ');
                }
            }
            TableAlign::Right => {
                for _ in 0..pad {
                    out.push(' ');
                }
                out.push_str(&truncated);
            }
            TableAlign::Center => {
                let left = pad / 2;
                let right = pad - left;
                for _ in 0..left {
                    out.push(' ');
                }
                out.push_str(&truncated);
                for _ in 0..right {
                    out.push(' ');
                }
            }
        }
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    let count = input.chars().count();
    if count <= max_chars {
        return input.to_owned();
    }
    if max_chars <= 1 {
        return "…".to_owned();
    }
    let mut s: String = input.chars().take(max_chars - 1).collect();
    s.push('…');
    s
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}
