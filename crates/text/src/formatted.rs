//! Formatted previews of HTML and Markdown documents (#330).
//!
//! A document becomes a flat list of blocks that hold styled runs of text.
//! Only text and structure are kept. Scripts, style sheets, event handler
//! attributes, forms, frames and embedded objects are dropped, so nothing
//! in the preview can run. Nothing a document refers to is read or fetched:
//! an image becomes a placeholder with its source as text, and a link keeps
//! its target only so that the reader can see it.

mod html;
mod pages;
pub use pages::Pages;
mod markdown;
#[cfg(test)]
mod tests;

use uturis_base::{Error as ArchiveError, Stop as CancellationToken};

/// The most blocks a formatted preview holds. A longer document stops here,
/// and the Text view still shows the whole preview.
pub const MAX_BLOCKS: usize = 20_000;
/// The most bytes of text a formatted preview holds.
pub const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
/// Quotes and lists nested deeper than this are drawn at this depth.
pub const MAX_DEPTH: u8 = 16;
/// Parser events between two cancellation checks.
const CANCEL_INTERVAL: usize = 1024;

/// The kinds of document that have a formatted preview.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FormattedKind {
    Html,
    Markdown,
}

impl FormattedKind {
    /// The kind of an entry, from the extension of its name.
    pub fn for_name(name: &str) -> Option<Self> {
        let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
        let (_, extension) = file.rsplit_once('.')?;
        match extension.to_ascii_lowercase().as_str() {
            "html" | "htm" | "xhtml" | "xht" | "shtml" => Some(Self::Html),
            "md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdwn" => Some(Self::Markdown),
            _ => None,
        }
    }
}

/// How a run of text is drawn.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub underline: bool,
    /// The placeholder of an image, which is never loaded.
    pub image: bool,
}

/// Text in one style. `link` is the target of a link or the source of an
/// image placeholder, shown to the reader and never opened.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Run {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

/// The marker of a list item.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Marker {
    Bullet,
    Number(u64),
    Task { checked: bool },
}

/// One row of a table.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TableRow {
    pub header: bool,
    pub cells: Vec<Vec<Run>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Content {
    Paragraph(Vec<Run>),
    Heading {
        level: u8,
        runs: Vec<Run>,
    },
    Item {
        marker: Marker,
        runs: Vec<Run>,
    },
    /// Preformatted text, kept as written.
    Code(String),
    Rule,
    Table(Vec<TableRow>),
}

/// A block and how deep it is nested in quotes and lists.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Block {
    pub quote: u8,
    pub list: u8,
    pub content: Content,
}

/// Why a formatted preview ends before the document does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    Input,
    Blocks,
    Text,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FormattedDocument {
    pub blocks: Vec<Block>,
    pub stopped: Option<Stop>,
}

impl FormattedDocument {
    /// The text of the preview without formatting, one block per line,
    /// for copying.
    pub fn plain_text(&self) -> String {
        let mut text = String::new();
        let runs = |text: &mut String, runs: &[Run]| {
            for run in runs {
                text.push_str(&run.text);
            }
        };
        for block in &self.blocks {
            if !text.is_empty() {
                text.push('\n');
            }
            match &block.content {
                Content::Paragraph(content) | Content::Heading { runs: content, .. } => {
                    runs(&mut text, content);
                }
                Content::Item {
                    marker,
                    runs: content,
                } => {
                    text.push_str(&marker_text(*marker));
                    text.push(' ');
                    runs(&mut text, content);
                }
                Content::Code(code) => text.push_str(code),
                Content::Rule => text.push_str("---"),
                Content::Table(rows) => {
                    for (index, row) in rows.iter().enumerate() {
                        if index != 0 {
                            text.push('\n');
                        }
                        for (cell_index, cell) in row.cells.iter().enumerate() {
                            if cell_index != 0 {
                                text.push('\t');
                            }
                            runs(&mut text, cell);
                        }
                    }
                }
            }
        }
        text
    }
}

/// The text a list marker is drawn with.
pub fn marker_text(marker: Marker) -> String {
    match marker {
        Marker::Bullet => "\u{2022}".to_owned(),
        Marker::Number(number) => format!("{number}."),
        Marker::Task { checked: false } => "\u{2610}".to_owned(),
        Marker::Task { checked: true } => "\u{2611}".to_owned(),
    }
}

/// Parse a document for its formatted preview, off the UI thread.
pub fn parse(
    kind: FormattedKind,
    text: &str,
    cancel: &CancellationToken,
) -> Result<FormattedDocument, ArchiveError> {
    cancel.check()?;
    read(kind, text.as_bytes(), Budget::default(), cancel)
}

#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub input: usize,
    pub text: usize,
    pub blocks: usize,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            input: 2 * MAX_TEXT_BYTES,
            text: MAX_TEXT_BYTES,
            blocks: MAX_BLOCKS,
        }
    }
}

/// Read a UTF-8 prefix and one extra byte to distinguish a short file from a cut one.
pub fn read(
    kind: FormattedKind,
    mut input: impl std::io::Read,
    mut limits: Budget,
    cancel: &CancellationToken,
) -> Result<FormattedDocument, ArchiveError> {
    limits.blocks = limits.blocks.min(MAX_BLOCKS);
    limits.text = limits.text.min(MAX_TEXT_BYTES);
    limits.input = limits.input.min(2 * MAX_TEXT_BYTES);
    let mut bytes = Vec::new();
    let mut chunk = [0; 8192];
    while bytes.len() <= limits.input {
        cancel.check()?;
        let want = chunk.len().min(limits.input + 1 - bytes.len());
        match input.read(&mut chunk[..want]) {
            Ok(0) => break,
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(ArchiveError::Read(e)),
        }
    }
    let cut = bytes.len() > limits.input;
    bytes.truncate(limits.input);
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(e) if cut && e.error_len().is_none() => {
            std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default()
        }
        Err(_) => return Err(ArchiveError::damaged("expected UTF-8")),
    };
    let mut builder = Builder {
        limits,
        ..Builder::default()
    };
    match kind {
        FormattedKind::Html => html::parse(text, &mut builder, cancel)?,
        FormattedKind::Markdown => markdown::parse(text, &mut builder, cancel)?,
    }
    cancel.check()?;
    let mut document = builder.finish();
    if cut && document.stopped.is_none() {
        document.stopped = Some(Stop::Input);
    }
    Ok(document)
}

fn check_cancel(cancel: &CancellationToken) -> Result<(), ArchiveError> {
    cancel.check()
}

/// The inline block that text goes into.
#[derive(Debug)]
enum Open {
    Paragraph(Vec<Run>),
    Heading(u8, Vec<Run>),
    Item(Marker, Vec<Run>),
    Code(String),
}

#[derive(Debug, Default)]
struct Counts {
    bold: u32,
    italic: u32,
    code: u32,
    strike: u32,
    underline: u32,
}

#[derive(Debug, Default)]
struct Table {
    rows: Vec<TableRow>,
    row: Option<TableRow>,
    cell: Option<Vec<Run>>,
    caption: Vec<Run>,
    /// Tables inside this one, whose cells are read as text of its cell.
    nested: u32,
}

/// Collects blocks from either parser and keeps the limits.
#[derive(Debug, Default)]
struct Builder {
    limits: Budget,
    blocks: Vec<Block>,
    text_bytes: usize,
    stopped: Option<Stop>,
    open: Option<Open>,
    counts: Counts,
    links: Vec<String>,
    quote: u32,
    /// The next number of each open list, or `None` for a bullet list.
    lists: Vec<Option<u64>>,
    /// The marker of a list item whose text has not started.
    marker: Option<Marker>,
    table: Option<Table>,
    /// Text is dropped while this is above zero (script, style and the like).
    suppressed: u32,
}

impl Builder {
    fn full(&self) -> bool {
        self.stopped.is_some()
    }

    fn depth(value: usize) -> u8 {
        u8::try_from(value).unwrap_or(u8::MAX).min(MAX_DEPTH)
    }

    fn push(&mut self, content: Content) {
        if self.stopped == Some(Stop::Blocks) {
            return;
        }
        if self.blocks.len() >= self.limits.blocks {
            self.stopped = Some(Stop::Blocks);
            return;
        }
        self.blocks.push(Block {
            quote: Self::depth(self.quote as usize),
            list: Self::depth(self.lists.len()),
            content,
        });
    }

    fn style(&self) -> Style {
        Style {
            bold: self.counts.bold > 0,
            italic: self.counts.italic > 0,
            code: self.counts.code > 0,
            strike: self.counts.strike > 0,
            underline: self.counts.underline > 0,
            image: false,
        }
    }

    /// Keep a complete UTF-8 prefix. Never shorten an address.
    fn keep<'a>(&mut self, text: &'a str, address: usize) -> &'a str {
        if self.full() {
            return "";
        }
        let room = self
            .limits
            .text
            .saturating_sub(self.text_bytes)
            .saturating_sub(address);
        let end = text.floor_char_boundary(room.min(text.len()));
        if end < text.len() {
            self.stopped = Some(Stop::Text);
        }
        if end > 0 {
            self.text_bytes += end + address;
        }
        &text[..end]
    }

    /// The runs text goes into now, opening a paragraph or the pending
    /// list item when no block is open.
    fn runs(&mut self) -> Option<&mut Vec<Run>> {
        if let Some(table) = &mut self.table {
            if let Some(cell) = &mut table.cell {
                return Some(cell);
            }
            if table.row.is_none() {
                return Some(&mut table.caption);
            }
            return None;
        }
        if self.open.is_none() {
            self.open = Some(match self.marker.take() {
                Some(marker) => Open::Item(marker, Vec::new()),
                None => Open::Paragraph(Vec::new()),
            });
        }
        match self.open.as_mut()? {
            Open::Paragraph(runs) | Open::Heading(_, runs) | Open::Item(_, runs) => Some(runs),
            Open::Code(_) => None,
        }
    }

    fn append(&mut self, text: &str, style: Style, link: Option<String>) {
        let text = self.keep(text, link.as_ref().map_or(0, String::len));
        if text.is_empty() {
            return;
        }
        let Some(runs) = self.runs() else {
            return;
        };
        if let Some(last) = runs.last_mut()
            && last.style == style
            && last.link == link
        {
            last.text.push_str(text);
        } else {
            runs.push(Run {
                text: text.to_owned(),
                style,
                link,
            });
        }
    }

    /// Text kept as written (Markdown text, HTML inside `pre`).
    fn text(&mut self, text: &str) {
        if self.suppressed > 0 || self.full() {
            return;
        }
        if matches!(self.open, Some(Open::Code(_))) {
            let kept = self.keep(text, 0);
            if let Some(Open::Code(code)) = &mut self.open {
                code.push_str(kept);
            }
            return;
        }
        let style = self.style();
        let link = self.links.last().cloned();
        self.append(text, style, link);
    }

    /// HTML text outside `pre`: white space collapses to one space, and
    /// none starts a block.
    fn collapsed_text(&mut self, text: &str) {
        if self.suppressed > 0 || self.full() {
            return;
        }
        if matches!(self.open, Some(Open::Code(_))) {
            self.text(text);
            return;
        }
        let mut collapsed = String::with_capacity(text.len());
        let mut space = self.ends_with_space();
        for character in text.chars() {
            if matches!(character, ' ' | '\t' | '\n' | '\r' | '\x0c') {
                if !space {
                    collapsed.push(' ');
                    space = true;
                }
            } else {
                collapsed.push(character);
                space = false;
            }
        }
        self.text(&collapsed);
    }

    /// Whether the text so far ends a word, so that leading white space of
    /// the next text adds nothing.
    fn ends_with_space(&self) -> bool {
        let runs = match &self.table {
            Some(table) => table
                .cell
                .as_ref()
                .or((table.row.is_none()).then_some(&table.caption)),
            None => match &self.open {
                Some(Open::Paragraph(runs) | Open::Heading(_, runs) | Open::Item(_, runs)) => {
                    Some(runs)
                }
                Some(Open::Code(_)) => return false,
                None => None,
            },
        };
        runs.and_then(|runs| runs.last())
            .is_none_or(|run| run.text.ends_with([' ', '\n']))
    }

    fn line_break(&mut self) {
        if self.suppressed > 0 {
            return;
        }
        if let Some(Open::Code(_)) = &self.open {
            self.text("\n");
            return;
        }
        let style = self.style();
        self.append("\n", style, None);
    }

    fn image(&mut self, alt: &str, source: Option<&str>) {
        if self.suppressed > 0 {
            return;
        }
        let alt = alt.trim();
        let text = if alt.is_empty() {
            "[Image]".to_owned()
        } else {
            format!("[Image: {alt}]")
        };
        let style = Style {
            image: true,
            ..Style::default()
        };
        self.append(&text, style, source.map(str::to_owned));
    }

    /// End the open inline block, if any.
    fn end_block(&mut self) {
        let Some(open) = self.open.take() else {
            return;
        };
        let content = match open {
            Open::Paragraph(runs) => {
                let runs = trimmed(runs);
                if runs.is_empty() {
                    return;
                }
                Content::Paragraph(runs)
            }
            Open::Heading(level, runs) => {
                let runs = trimmed(runs);
                if runs.is_empty() {
                    return;
                }
                Content::Heading { level, runs }
            }
            Open::Item(marker, runs) => Content::Item {
                marker,
                runs: trimmed(runs),
            },
            Open::Code(mut code) => {
                if code.ends_with('\n') {
                    code.pop();
                }
                Content::Code(code)
            }
        };
        self.push(content);
    }

    /// End the open block and any list item still waiting for its text.
    fn end_block_and_marker(&mut self) {
        self.end_block();
        if let Some(marker) = self.marker.take() {
            self.push(Content::Item {
                marker,
                runs: Vec::new(),
            });
        }
    }

    fn paragraph(&mut self) {
        if self.table.is_some() {
            return;
        }
        self.end_block();
        self.open = Some(match self.marker.take() {
            Some(marker) => Open::Item(marker, Vec::new()),
            None => Open::Paragraph(Vec::new()),
        });
    }

    fn heading(&mut self, level: u8) {
        if self.table.is_some() {
            return;
        }
        self.end_block_and_marker();
        self.open = Some(Open::Heading(level.clamp(1, 6), Vec::new()));
    }

    fn code_block(&mut self) {
        if self.table.is_some() {
            return;
        }
        self.end_block_and_marker();
        self.open = Some(Open::Code(String::new()));
    }

    fn rule(&mut self) {
        if self.table.is_some() {
            return;
        }
        self.end_block_and_marker();
        self.push(Content::Rule);
    }

    fn start_quote(&mut self) {
        if self.table.is_some() {
            return;
        }
        self.end_block_and_marker();
        self.quote = self.quote.saturating_add(1);
    }

    fn end_quote(&mut self) {
        if self.table.is_some() || self.quote == 0 {
            return;
        }
        self.end_block_and_marker();
        self.quote -= 1;
    }

    fn start_list(&mut self, start: Option<u64>) {
        if self.table.is_some() {
            return;
        }
        self.end_block_and_marker();
        self.lists.push(start);
    }

    fn end_list(&mut self) {
        if self.table.is_some() || self.lists.is_empty() {
            return;
        }
        self.end_block_and_marker();
        self.lists.pop();
    }

    fn start_item(&mut self) {
        if self.table.is_some() {
            return;
        }
        self.end_block_and_marker();
        let marker = match self.lists.last_mut() {
            Some(Some(number)) => {
                let marker = Marker::Number(*number);
                *number = number.saturating_add(1);
                marker
            }
            Some(None) | None => Marker::Bullet,
        };
        self.marker = Some(marker);
    }

    fn end_item(&mut self) {
        if self.table.is_some() {
            return;
        }
        self.end_block_and_marker();
    }

    /// A task list item: the marker of the item that has just started.
    fn task(&mut self, checked: bool) {
        match &mut self.open {
            Some(Open::Item(marker, runs)) if runs.is_empty() => {
                *marker = Marker::Task { checked };
            }
            _ => {
                if self.marker.is_some() {
                    self.marker = Some(Marker::Task { checked });
                }
            }
        }
    }

    fn start_link(&mut self, target: &str) {
        self.links.push(target.to_owned());
    }

    fn end_link(&mut self) {
        self.links.pop();
    }

    fn start_table(&mut self) {
        if let Some(table) = &mut self.table {
            table.nested = table.nested.saturating_add(1);
            return;
        }
        self.end_block_and_marker();
        self.table = Some(Table::default());
    }

    fn end_table(&mut self) {
        let Some(table) = &mut self.table else {
            return;
        };
        if table.nested > 0 {
            table.nested -= 1;
            return;
        }
        let mut table = self.table.take().unwrap_or_default();
        close_row(&mut table);
        let caption = trimmed(std::mem::take(&mut table.caption));
        if !caption.is_empty() {
            self.push(Content::Paragraph(caption));
        }
        if !table.rows.is_empty() {
            self.push(Content::Table(table.rows));
        }
    }

    fn start_row(&mut self, header: bool) {
        let Some(table) = &mut self.table else {
            return;
        };
        if table.nested > 0 {
            return;
        }
        close_row(table);
        table.row = Some(TableRow {
            header,
            cells: Vec::new(),
        });
    }

    fn end_row(&mut self) {
        if let Some(table) = &mut self.table
            && table.nested == 0
        {
            close_row(table);
        }
    }

    fn start_cell(&mut self, header: bool) {
        let Some(table) = &mut self.table else {
            return;
        };
        if table.nested > 0 {
            if table.cell.as_ref().is_some_and(|cell| !cell.is_empty()) {
                self.collapsed_text(" ");
            }
            return;
        }
        close_cell(table);
        let row = table.row.get_or_insert_with(TableRow::default);
        if header && row.cells.is_empty() {
            row.header = true;
        }
        table.cell = Some(Vec::new());
    }

    fn end_cell(&mut self) {
        if let Some(table) = &mut self.table
            && table.nested == 0
        {
            close_cell(table);
        }
    }

    fn finish(mut self) -> FormattedDocument {
        self.end_block_and_marker();
        while self.table.is_some() {
            if let Some(table) = &mut self.table {
                table.nested = 0;
            }
            self.end_table();
        }
        FormattedDocument {
            blocks: self.blocks,
            stopped: self.stopped,
        }
    }
}

fn close_cell(table: &mut Table) {
    if let Some(cell) = table.cell.take() {
        table
            .row
            .get_or_insert_with(TableRow::default)
            .cells
            .push(trimmed(cell));
    }
}

fn close_row(table: &mut Table) {
    close_cell(table);
    if let Some(row) = table.row.take()
        && !row.cells.is_empty()
    {
        table.rows.push(row);
    }
}

/// Drop white space at both ends of a block's runs, and runs left empty.
fn trimmed(mut runs: Vec<Run>) -> Vec<Run> {
    if let Some(first) = runs.first_mut() {
        let start = first.text.len() - first.text.trim_start().len();
        first.text.drain(..start);
    }
    if let Some(last) = runs.last_mut() {
        let end = last.text.trim_end().len();
        last.text.truncate(end);
    }
    runs.retain(|run| !run.text.is_empty());
    runs
}

impl Run {
    /// Decode only inline raster image data. Remote and relative addresses stay in the run.
    pub fn embedded_image(&self, most: usize) -> Result<Option<Vec<u8>>, ArchiveError> {
        let Some(link) = self.link.as_deref() else {
            return Ok(None);
        };
        if !self.style.image
            || !link
                .get(..5)
                .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
        {
            return Ok(None);
        }
        let url =
            data_url::DataUrl::process(link).map_err(|_| ArchiveError::damaged("image URL"))?;
        let mime = url.mime_type();
        if mime.type_ != "image"
            || !matches!(
                mime.subtype.as_str(),
                "png" | "jpeg" | "gif" | "webp" | "bmp"
            )
        {
            return Err(ArchiveError::not_supported("inline image type"));
        }
        let mut bytes = Vec::new();
        let mut too_large = false;
        let result = url.decode(|part| {
            if part.len() > most - bytes.len() {
                too_large = true;
                return Err(());
            }
            bytes.extend_from_slice(part);
            Ok(())
        });
        if too_large {
            return Err(ArchiveError::Limit {
                kind: uturis_base::LimitKind::InputBytes,
                most: most as u64,
                needed: None,
            });
        }
        result.map_err(|_| ArchiveError::damaged("image data"))?;
        Ok(Some(bytes))
    }
}
