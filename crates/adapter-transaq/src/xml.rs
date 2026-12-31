//! Minimal TRANSAQ XML helpers. The connector speaks a small tag subset;
//! no external XML crate is required.

pub fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn find_open(xml: &str, tag: &str, from: usize) -> Option<usize> {
    let needle = format!("<{tag}");
    let mut cursor = from;
    while let Some(rel) = xml[cursor..].find(&needle) {
        let at = cursor + rel;
        let after = at + needle.len();
        let next = xml[after..].chars().next();
        if matches!(next, Some('>' | ' ' | '/' | '\n' | '\r' | '\t')) {
            return Some(at);
        }
        cursor = after;
    }
    None
}

/// First element named `tag`, including nested children, as the outer slice.
pub fn element<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    elements(xml, tag).into_iter().next()
}

pub fn elements<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut from = 0;
    let close = format!("</{tag}>");
    while let Some(start) = find_open(xml, tag, from) {
        let after_name = start + 1 + tag.len();
        let Some(gt_rel) = xml[after_name..].find('>') else {
            break;
        };
        let gt = after_name + gt_rel;
        if xml[start..=gt].ends_with("/>")
            || xml.as_bytes().get(gt.saturating_sub(1)) == Some(&b'/')
        {
            out.push(&xml[start..=gt]);
            from = gt + 1;
            continue;
        }
        let body_start = gt + 1;
        if let Some(end_rel) = xml[body_start..].find(&close) {
            let end = body_start + end_rel + close.len();
            out.push(&xml[start..end]);
            from = end;
        } else {
            break;
        }
    }
    out
}

pub fn tag_text(xml: &str, tag: &str) -> Option<String> {
    let el = element(xml, tag)?;
    if el.ends_with("/>") {
        return Some(String::new());
    }
    let open_end = el.find('>')? + 1;
    let close = format!("</{tag}>");
    let close_at = el.rfind(&close)?;
    Some(unescape(el[open_end..close_at].trim()))
}

pub fn attr(xml: &str, name: &str) -> Option<String> {
    let open_end = xml.find('>')?;
    let head = &xml[..open_end];
    let key = format!("{name}=\"");
    let start = head.find(&key)? + key.len();
    let end = head[start..].find('"')? + start;
    Some(unescape(&head[start..end]))
}

pub fn command_result_ok(xml: &str) -> Result<(), String> {
    let success = attr(xml, "success").or_else(|| tag_text(xml, "success"));
    if success.as_deref() == Some("false") {
        let message = tag_text(xml, "message")
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let trimmed = xml.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            })
            .unwrap_or_else(|| "TRANSAQ отклонил команду.".into());
        return Err(message);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nested_security_and_escapes_password() {
        let xml = "<securities><security><seccode>SBER</seccode><board>TQBR</board></security></securities>";
        let rows = elements(xml, "security");
        assert_eq!(rows.len(), 1);
        assert_eq!(tag_text(rows[0], "seccode").as_deref(), Some("SBER"));
        assert_eq!(escape("a&b<c"), "a&amp;b&lt;c");
        assert_eq!(
            attr(r#"<result success="true" transactionid="9"/>"#, "success").as_deref(),
            Some("true")
        );
    }
}
