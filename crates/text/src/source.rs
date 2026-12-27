use super::*;
use std::sync::LazyLock;
use syntect::parsing::{ParseState, ScopeStack, SyntaxSet};

static GRAMMARS: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Include these notices in the application's acknowledgements.
pub fn grammar_licenses() -> String {
    let mut md = String::new();
    for license in two_face::acknowledgement::listing().for_syntaxes() {
        license.write_md(&mut md);
    }
    md
}

pub fn highlight(out: &mut Preview, ext: &str, stop: &Stop) -> Result<()> {
    let key = match ext {
        "jsonl" => "json",
        "plist" => "xml",
        _ => ext,
    };
    let Some(syntax) = GRAMMARS.find_syntax_by_extension(key) else {
        if out.blocks.is_empty() {
            out.note(Notice::DisabledOrUnknown);
        }
        return Ok(());
    };
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut offset = 0;
    for (i, line) in out.text.split_inclusive('\n').enumerate() {
        stop.check()?;
        if i >= 1024
            || line.trim_end_matches(['\r', '\n']).len() > 2048
            || offset + line.len() > 65536
        {
            break;
        }
        let Ok(changes) = state.parse_line(line, &GRAMMARS) else {
            break;
        };
        let mut at = 0;
        for (end, change) in changes {
            push(&mut out.spans, &stack, offset + at..offset + end);
            if stack.apply(&change).is_err() {
                out.note(Notice::PlainTail);
                return Ok(());
            }
            at = end;
        }
        push(&mut out.spans, &stack, offset + at..offset + line.len());
        offset += line.len();
    }
    if offset < out.text.len() {
        out.note(Notice::PlainTail);
    }
    Ok(())
}
fn push(spans: &mut Vec<Span>, stack: &ScopeStack, range: std::ops::Range<usize>) {
    if !range.is_empty()
        && let Some(scope) = stack.as_slice().last()
    {
        spans.push(Span {
            range,
            kind: scope.build_string(),
        });
    }
}
