use super::*;
use serde_json::Value;

#[cfg(feature = "data")]
pub fn tree(out: &mut Preview, ext: &str, stop: &Stop) -> std::result::Result<(), ()> {
    let text = &out.text;
    match ext {
        "xml" | "plist" => {
            let doc = roxmltree::Document::parse(text).map_err(|_| ())?;
            if ext == "plist" && !doc.root_element().has_tag_name("plist") {
                return Err(());
            }
            for node in doc.descendants().filter(|n| n.is_element() || n.is_text()) {
                if stop.is_stopped() {
                    return Err(());
                }
                let depth = node.ancestors().take(131).count() - 2;
                if depth > 128 {
                    return Err(());
                }
                let label = if node.is_element() {
                    let mut label = node.tag_name().name().to_owned();
                    for attr in node.attributes() {
                        label.push_str(&format!(" {}={:?}", attr.name(), attr.value()));
                    }
                    label
                } else {
                    node.text().unwrap_or_default().trim().to_owned()
                };
                if !label.is_empty() {
                    out.blocks.push(Block::Node { depth, label });
                }
            }
            return Ok(());
        }
        "jsonl" => {
            for (i, line) in text.lines().enumerate() {
                let v = serde_json::from_str(line).map_err(|_| ())?;
                walk(&v, 0, i.to_string(), &mut out.blocks, stop)?;
            }
            if out.blocks.is_empty() {
                return Err(());
            }
            return Ok(());
        }
        _ => {}
    }
    let value = match ext {
        "toml" => toml::from_str(text).map_err(|_| ())?,
        "yml" | "yaml" => serde_yaml_ng::from_str(text).map_err(|_| ())?,
        _ => serde_json::from_str(text).map_err(|_| ())?,
    };
    walk(&value, 0, ext.to_owned(), &mut out.blocks, stop)
}
#[cfg(feature = "data")]
fn walk(
    value: &Value,
    depth: usize,
    mut label: String,
    blocks: &mut Vec<Block>,
    stop: &Stop,
) -> std::result::Result<(), ()> {
    if depth > 128 || stop.is_stopped() {
        return Err(());
    }
    if !value.is_array() && !value.is_object() {
        label.push_str(&format!(" = {value}"));
    }
    blocks.push(Block::Node { depth, label });
    match value {
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                walk(item, depth + 1, i.to_string(), blocks, stop)?
            }
        }
        Value::Object(items) => {
            for (key, item) in items {
                walk(item, depth + 1, key.clone(), blocks, stop)?
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(feature = "notebooks")]
fn strings(value: &Value) -> std::result::Result<String, ()> {
    if let Some(s) = value.as_str() {
        return Ok(s.into());
    }
    value
        .as_array()
        .ok_or(())?
        .iter()
        .map(|s| s.as_str().ok_or(()))
        .collect()
}

#[cfg(feature = "notebooks")]
pub fn notebook(out: &mut Preview, stop: &Stop) -> std::result::Result<(), ()> {
    let root: Value = serde_json::from_str(&out.text).map_err(|_| ())?;
    for cell in root["cells"].as_array().ok_or(())? {
        if stop.is_stopped() {
            return Err(());
        }
        let source = strings(&cell["source"])?;
        match cell["cell_type"].as_str() {
            Some("markdown" | "raw") => out.blocks.push(Block::Paragraph(source)),
            Some("code") => {
                out.blocks.push(Block::Code(source));
                for result in cell["outputs"].as_array().ok_or(())? {
                    let text = [
                        &result["text"],
                        &result["data"]["text/plain"],
                        &result["traceback"],
                    ]
                    .into_iter()
                    .find(|v| !v.is_null());
                    for mime in ["image/png", "image/jpeg"] {
                        use base64::{Engine, engine::general_purpose::STANDARD};
                        if let Some(data) = result["data"].get(mime) {
                            let encoded = strings(data)?.split_whitespace().collect::<String>();
                            let bytes = STANDARD.decode(encoded).map_err(|_| ())?;
                            out.blocks.push(Block::Image {
                                description: mime.into(),
                                bytes,
                            });
                        }
                    }
                    if let Some(text) = text {
                        out.blocks.push(Block::Output(strings(text)?));
                    } else if result["data"].is_null() {
                        out.note(Notice::SkippedContent);
                    }
                    if result["data"].as_object().is_some_and(|obj| {
                        obj.keys().any(|k| {
                            !matches!(k.as_str(), "text/plain" | "image/png" | "image/jpeg")
                        })
                    }) {
                        out.note(Notice::SkippedContent);
                    }
                }
            }
            _ => return Err(()),
        }
    }
    Ok(())
}
