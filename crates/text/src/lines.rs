use super::*;

pub fn parse(out: &mut Preview, ext: &str, stop: &Stop) -> std::result::Result<(), ()> {
    if cfg!(feature = "terminal") && matches!(ext, "log" | "ansi" | "nfo") {
        return terminal(out, stop);
    }
    let diff = cfg!(feature = "diff") && matches!(ext, "diff" | "patch");
    let markup =
        cfg!(feature = "markup") && matches!(ext, "adoc" | "org" | "wiki" | "textile" | "rst");
    let man = cfg!(feature = "manual") && (ext == "man" || matches!(ext.as_bytes(), [b'1'..=b'9']));
    let cards = cfg!(feature = "cards") && matches!(ext, "ics" | "vcf");
    let subtitles = cfg!(feature = "cards") && matches!(ext, "srt" | "vtt");
    if !(diff || markup || man || cards || subtitles) {
        #[cfg(not(feature = "source"))]
        out.note(Notice::DisabledOrUnknown);
        return Ok(());
    }
    let mut pos = 0;
    let mut recognized = false;
    let mut lines = out.text.split_inclusive('\n').peekable();
    while let Some(raw) = lines.next() {
        if stop.is_stopped() {
            return Err(());
        }
        let line = raw.trim_end_matches(['\r', '\n']);
        if diff {
            if line.starts_with(['+', '-']) {
                out.spans.push(Span {
                    range: pos..pos + line.len(),
                    kind: if line.starts_with('+') {
                        "added"
                    } else {
                        "removed"
                    }
                    .into(),
                });
                recognized = true;
            }
            pos += raw.len();
            continue;
        }
        if cards && let Some((key, value)) = line.split_once(':') {
            recognized |= key == "BEGIN";
            out.blocks.push(Block::Field(key.into(), value.into()));
        } else if subtitles && let Some((from, to)) = line.split_once("-->") {
            let mut words = String::new();
            while let Some(next) = lines.next_if(|s| !s.trim().is_empty()) {
                words.push_str(next);
            }
            if words.is_empty() || !from.contains(':') || !to.contains(':') {
                return Err(());
            }
            out.blocks.push(Block::Row(vec![
                from.trim().into(),
                to.trim().into(),
                words,
            ]));
            recognized = true;
        } else {
            let title = if man {
                [".TH ", ".SH ", ".SS "]
                    .iter()
                    .find_map(|p| line.strip_prefix(p))
            } else if markup {
                if ext == "rst"
                    && !line.is_empty()
                    && lines
                        .next_if(|l| {
                            l.trim().len() >= 3 && l.trim().chars().all(|c| "=-~".contains(c))
                        })
                        .is_some()
                {
                    Some(line)
                } else if ext == "textile" && line.starts_with('h') {
                    line.split_once(". ").map(|p| p.1)
                } else if line.starts_with(['=', '*']) {
                    Some(line.trim_matches(['=', '*', ' ']))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(title) = title {
                recognized = true;
                out.blocks.push(Block::Heading(title.into()));
            } else {
                out.blocks.push(Block::Paragraph(line.into()));
            }
        }
    }
    if cards
        && !out.text.trim_end().ends_with(if ext == "vcf" {
            "END:VCARD"
        } else {
            "END:VCALENDAR"
        })
    {
        return Err(());
    }
    if recognized || markup {
        Ok(())
    } else {
        Err(())
    }
}

fn terminal(out: &mut Preview, stop: &Stop) -> std::result::Result<(), ()> {
    let input = std::mem::take(&mut out.text);
    let mut chars = input.chars().peekable();
    let mut color = None;
    let mut start = 0;
    let mut broken = false;
    while let Some(c) = chars.next() {
        if stop.is_stopped() {
            return Err(());
        }
        if c == '\x1b' {
            if let Some(code) = color.take() {
                out.spans.push(Span {
                    range: start..out.text.len(),
                    kind: format!("ansi-{code}"),
                });
            }
            match chars.next() {
                Some('[') => {
                    let mut args = String::new();
                    let end = loop {
                        match chars.next() {
                            Some(c) if ('@'..='~').contains(&c) => break c,
                            Some(c) => {
                                if args.len() < 128 {
                                    args.push(c)
                                }
                            }
                            None => {
                                broken = true;
                                break '\0';
                            }
                        }
                    };
                    if end == 'm' {
                        for code in args.split(';') {
                            match code.parse::<u8>().unwrap_or(0) {
                                0 | 39 => color = None,
                                n @ (30..=37 | 90..=97) => color = Some(n),
                                _ => out.note(Notice::UnsupportedStyle),
                            }
                        }
                    } else {
                        out.note(Notice::RemovedControl)
                    }
                }
                Some(']' | 'P' | '_' | '^') => {
                    out.note(Notice::RemovedControl);
                    loop {
                        match chars.next() {
                            Some('\x07') => break,
                            Some('\x1b') if chars.next_if_eq(&'\\').is_some() => break,
                            None => {
                                broken = true;
                                break;
                            }
                            _ => {}
                        }
                    }
                }
                Some(_) => out.note(Notice::RemovedControl),
                None => broken = true,
            }
            start = out.text.len();
        } else if c.is_control() && !matches!(c, '\n' | '\t') {
            out.note(Notice::RemovedControl)
        } else {
            out.text.push(c)
        }
    }
    if let Some(code) = color {
        out.spans.push(Span {
            range: start..out.text.len(),
            kind: format!("ansi-{code}"),
        });
    }
    if broken { Err(()) } else { Ok(()) }
}
