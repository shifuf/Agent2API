//! Small namespace-independent DAV/S3 XML reader; never treats an unparsed response as empty.
/// Validate the complete document before a listing can authorize collection deletion.
/// Comments, processing instructions and CDATA are skipped without treating their text as tags.
pub(crate) fn response_count(xml: &str, expected_root: &str) -> Result<usize, String> {
    let invalid = || "XML document is incomplete or structurally invalid".to_string();
    let mut stack = Vec::new();
    let mut cursor = 0;
    let mut roots = 0;
    let mut responses = 0;
    while cursor < xml.len() {
        let Some(offset) = xml[cursor..].find('<') else {
            if stack.is_empty() && !xml[cursor..].trim().is_empty() { return Err(invalid()); }
            break;
        };
        let start = cursor + offset;
        if stack.is_empty() && !xml[cursor..start].trim().trim_start_matches('\u{feff}').is_empty() { return Err(invalid()); }
        let rest = &xml[start..];
        if rest.starts_with("<!--") {
            cursor = start + rest.find("-->").ok_or_else(invalid)? + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            if stack.is_empty() { return Err(invalid()); }
            cursor = start + rest.find("]]>").ok_or_else(invalid)? + 3;
            continue;
        }
        if rest.starts_with("<?") {
            cursor = start + rest.find("?>").ok_or_else(invalid)? + 2;
            continue;
        }
        if rest.starts_with("<!") { return Err(invalid()); }
        let mut quote = None;
        let mut end = None;
        for (index, byte) in rest.bytes().enumerate().skip(1) {
            if byte == b'<' { return Err(invalid()); }
            if let Some(open) = quote {
                if byte == open { quote = None; }
            } else if byte == b'\'' || byte == b'"' {
                quote = Some(byte);
            } else if byte == b'>' {
                end = Some(start + index);
                break;
            }
        }
        let end = end.ok_or_else(invalid)?;
        let tag = xml[start + 1..end].trim();
        let closing = tag.starts_with('/');
        let empty = !closing && tag.ends_with('/');
        let content = if closing { tag[1..].trim() } else { tag.trim_end_matches('/').trim() };
        let name = content.split_whitespace().next().ok_or_else(invalid)?;
        if !name.bytes().next().is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_:-.".contains(&byte)) {
            return Err(invalid());
        }
        if closing {
            if content != name || stack.pop() != Some(name) { return Err(invalid()); }
        } else {
            if stack.is_empty() {
                if roots != 0 || name.rsplit(':').next() != Some(expected_root) { return Err(invalid()); }
                roots += 1;
            }
            if name.rsplit(':').next() == Some("response") { responses += 1; }
            if !empty { stack.push(name); }
        }
        cursor = end + 1;
    }
    if roots != 1 || !stack.is_empty() { return Err(invalid()); }
    Ok(responses)
}

pub(crate) fn blocks<'a>(xml: &'a str, tag: &str) -> Result<Vec<&'a str>, String> {
    let expression = format!(r"(?s)<(?:[A-Za-z_][\w.-]*:)?{tag}\b[^>]*>(.*?)</(?:[A-Za-z_][\w.-]*:)?{tag}\s*>");
    let pattern = regex::Regex::new(&expression).map_err(|e|e.to_string())?;
    Ok(pattern.captures_iter(xml).filter_map(|cap|cap.get(1).map(|m|m.as_str())).collect())
}

fn decode_entities(mut value: &str) -> Result<String, String> {
    let mut result = String::new();
    while let Some(at) = value.find('&') {
        result.push_str(&value[..at]);
        let tail = &value[at + 1..];
        let end = tail.find(';').ok_or_else(|| "XML entity has no terminator".to_string())?;
        let entity = &tail[..end];
        let decoded = match entity {
            "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'',
            _ => {
                let code = if let Some(hex) = entity.strip_prefix("#x").or_else(||entity.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else { entity.strip_prefix('#').and_then(|decimal|decimal.parse::<u32>().ok()) };
                let code = code.filter(|value| matches!(*value, 0x9 | 0xa | 0xd | 0x20..=0xd7ff | 0xe000..=0xfffd | 0x10000..=0x10ffff))
                    .and_then(char::from_u32).ok_or_else(|| "Unsupported or invalid XML entity".to_string())?;
                code
            }
        };
        result.push(decoded);
        value = &tail[end + 1..];
    }
    result.push_str(value);
    Ok(result)
}

fn decode_text(mut value: &str) -> Result<String, String> {
    let mut result = String::new();
    while let Some(at) = value.find("<![CDATA[") {
        result.push_str(&decode_entities(&value[..at])?);
        let tail = &value[at + 9..];
        let end = tail.find("]]>").ok_or_else(|| "Unclosed XML CDATA".to_string())?;
        result.push_str(&tail[..end]);
        value = &tail[end + 3..];
    }
    result.push_str(&decode_entities(value)?);
    Ok(result)
}

pub(crate) fn text(xml: &str, tag: &str) -> Result<Option<String>, String> {
    blocks(xml, tag)?.first().map(|value|decode_text(value.trim())).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_entities_are_decoded_once_for_dav_hrefs_and_s3_tokens() {
        assert_eq!(text("<d:href>/history/2026&#45;11&#x2d;25/</d:href>", "href").unwrap().as_deref(), Some("/history/2026-11-25/"));
        assert_eq!(text("<NextContinuationToken>page:2 &amp;&#43;中文</NextContinuationToken>", "NextContinuationToken").unwrap().as_deref(), Some("page:2 &+中文"));
        assert_eq!(text("<Key>&amp;#45;</Key>", "Key").unwrap().as_deref(), Some("&#45;"));
    }
    #[test]
    fn cdata_text_keeps_literal_entities() {
        assert_eq!(text("<Key><![CDATA[page:2 &amp;+中文]]></Key>", "Key").unwrap().as_deref(), Some("page:2 &amp;+中文"));
    }
}
