use super::FormattedDocument;
use pdf_writer::{Content, Name, Pdf, Rect, Ref, Str};
use uturis_base::{Result, Stop};

/// A plain text printout. Pictures use their alternative text.
pub struct Pages {
    pub pdf: Vec<u8>,
    pub more: bool,
    pub substitutions: usize,
}
impl FormattedDocument {
    /// Lay out the copyable text on at most 1,000 pages using PDF's standard Courier font.
    pub fn pages(&self, most: usize, stop: &Stop) -> Result<Pages> {
        stop.check()?;
        let text = self.plain_text();
        let mut lines = text
            .split('\n')
            .flat_map(|line| {
                let mut chunks = vec![String::new()];
                for (i, c) in line.chars().enumerate() {
                    if i > 0 && i % 84 == 0 {
                        chunks.push(String::new());
                    }
                    chunks[i / 84].push(c);
                }
                chunks
            })
            .peekable();
        let mut pdf = Pdf::new();
        pdf.catalog(Ref::new(1)).pages(Ref::new(2));
        pdf.type1_font(Ref::new(3)).base_font(Name(b"Courier"));
        let mut kids = Vec::new();
        let mut substitutions = 0;
        for i in 0..most.min(1000) as i32 {
            stop.check()?;
            if lines.peek().is_none() {
                break;
            }
            let id = Ref::new(4 + i * 2);
            let stream = Ref::new(5 + i * 2);
            kids.push(id);
            let mut page = pdf.page(id);
            page.parent(Ref::new(2))
                .media_box(Rect::new(0., 0., 595., 842.))
                .contents(stream);
            page.resources().fonts().pair(Name(b"F"), Ref::new(3));
            drop(page);
            let mut content = Content::new();
            content
                .begin_text()
                .set_font(Name(b"F"), 10.)
                .next_line(42., 810.);
            for line in lines.by_ref().take(55) {
                let bytes: Vec<_> = line
                    .chars()
                    .map(|c| match c {
                        ' '..='~' => c as u8,
                        '\t' | '\r' => b' ',
                        _ => {
                            substitutions += 1;
                            b'?'
                        }
                    })
                    .collect();
                content.next_line(0., -14.).show(Str(&bytes));
            }
            content.end_text();
            pdf.stream(stream, &content.finish());
        }
        pdf.pages(Ref::new(2)).count(kids.len() as i32).kids(kids);
        Ok(Pages {
            pdf: pdf.finish(),
            more: lines.peek().is_some() || self.stopped.is_some(),
            substitutions,
        })
    }
}
