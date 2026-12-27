use super::*;

pub fn parse(out: &mut Preview, stop: &Stop) -> std::result::Result<(), ()> {
    let mut best = None;
    for sep in *b",\t;|" {
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(sep)
            .has_headers(false)
            .from_reader(out.text.as_bytes());
        let mut rows = Vec::new();
        let mut records = reader.records().peekable();
        while let Some(row) = records.next() {
            if stop.is_stopped() {
                return Err(());
            }
            if out.notices.contains(&Notice::Prefix) && records.peek().is_none() {
                break;
            }
            let Ok(row) = row else {
                rows.clear();
                break;
            };
            if row.len() < 2 {
                rows.clear();
                break;
            }
            rows.push(Block::Row(row.iter().map(str::to_owned).collect()));
        }
        if !rows.is_empty()
            && best
                .as_ref()
                .is_none_or(|old: &Vec<Block>| rows.len() > old.len())
        {
            best = Some(rows);
        }
    }
    out.blocks = best.ok_or(())?;
    Ok(())
}
