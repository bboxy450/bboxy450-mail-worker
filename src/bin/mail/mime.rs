// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use mail_parser::{Message, MessageParser, MessagePart, MimeHeaders};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub fn parse(bytes: &[u8]) -> Result<Message<'_>> {
    MessageParser::default()
        .parse(bytes)
        .context("unparseable MIME; use --raw")
}

fn attachments<'m, 'a>(message: &'m Message<'a>) -> impl Iterator<Item = &'m MessagePart<'a>> {
    message.parts.iter().filter(|part| {
        !part.is_multipart()
            && (part.attachment_name().is_some()
                || part
                    .content_disposition()
                    .is_some_and(|value| value.c_type.eq_ignore_ascii_case("attachment")))
    })
}

fn metadata(index: usize, part: &MessagePart<'_>) -> Value {
    let media_type = part
        .content_type()
        .map(|kind| {
            format!(
                "{}/{}",
                kind.c_type,
                kind.c_subtype.as_deref().unwrap_or("plain")
            )
            .to_ascii_lowercase()
        })
        .unwrap_or_else(|| "text/plain".into());
    json!({
        "index": index, "name": bounded(part.attachment_name().unwrap_or_default(), 256),
        "type": media_type, "bytes": part.contents().len(),
        "sha256": format!("{:x}", Sha256::digest(part.contents()))
    })
}

fn bounded(text: &str, limit: usize) -> &str {
    text.char_indices()
        .nth(limit)
        .map_or(text, |(index, _)| &text[..index])
}

pub fn read(uid: u64, message: &Message<'_>) -> Value {
    let text = message.body_text(0).unwrap_or_default();
    let excerpt = bounded(&text, 32768);
    let header = |name| bounded(message.header_raw(name).unwrap_or_default().trim(), 1024);
    json!({
        "uid": uid, "subject": bounded(message.subject().unwrap_or_default(), 1024),
        "from": header("From"), "to": header("To"), "date": header("Date"),
        "text": excerpt, "truncated": excerpt.len() != text.len(),
        "attachments": attachments(message).enumerate().map(|(i, part)| metadata(i, part)).collect::<Vec<_>>()
    })
}

fn page(result: &mut Value, data: &[u8], offset: usize) -> Result<()> {
    let rest = data.get(offset..).context("offset exceeds byte count")?;
    let size = rest.len().min(49152);
    let end = offset + size;
    result["offset"] = json!(offset);
    result["next_offset"] = json!((end < data.len()).then_some(end));
    result["base64"] = json!(STANDARD.encode(&rest[..size]));
    Ok(())
}

pub fn attachment(uid: u64, message: &Message<'_>, index: usize, offset: usize) -> Result<Value> {
    let part = attachments(message)
        .nth(index)
        .context("attachment index missing")?;
    let mut result = metadata(index, part);
    result["uid"] = json!(uid);
    page(&mut result, part.contents(), offset)?;
    Ok(result)
}

pub fn raw(uid: u64, bytes: &[u8], offset: usize) -> Result<Value> {
    let mut result =
        json!({"uid": uid, "bytes": bytes.len(), "sha256": format!("{:x}", Sha256::digest(bytes))});
    page(&mut result, bytes, offset)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_pages_keep_order_bytes_and_digest() {
        let data = vec![0xff; 49157];
        let mime = format!(
            "Subject: Test\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=t\r\n\r\n--t\r\nContent-Type: text/plain\r\n\r\nhello\r\n--t\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=test.bin\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--t--\r\n",
            STANDARD.encode(&data)
        );
        let message = parse(mime.as_bytes()).unwrap();
        let info = read(3, &message);
        let attachment_info = &info["attachments"][0];
        assert_eq!(attachment_info["name"], "test.bin");
        assert_eq!(
            attachment_info["sha256"],
            format!("{:x}", Sha256::digest(&data))
        );
        let first = attachment(3, &message, 0, 0).unwrap();
        let offset = first["next_offset"].as_u64().unwrap() as usize;
        let last = attachment(3, &message, 0, offset).unwrap();
        assert!(last["next_offset"].is_null());
        let mut decoded = STANDARD.decode(first["base64"].as_str().unwrap()).unwrap();
        decoded.extend(STANDARD.decode(last["base64"].as_str().unwrap()).unwrap());
        assert_eq!(decoded, data);
        assert!(attachment(3, &message, 1, 0).is_err());
        assert!(attachment(3, &message, 0, data.len() + 1).is_err());
    }
}
