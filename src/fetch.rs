// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
use crate::{Store, flags};
use imap_codec::imap_types::fetch::{MessageDataItemName as Item, Section};
use mail_parser::{Address, ContentType, Message, MessageParser, MimeHeaders, PartType};
use std::io::Write;

fn string(value: Option<&str>) -> String {
    let Some(s) = value else { return "NIL".into() };
    if !s.is_ascii() || s.contains(['\r', '\n']) {
        let s = s.replace('\0', "");
        return format!("{{{}}}\r\n{s}", s.len());
    }
    format!(
        "\"{}\"",
        s.replace('\0', "")
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    )
}

fn addresses(list: Option<&Address>) -> String {
    let mut out = String::new();
    for addr in list.into_iter().flat_map(|a| a.iter()) {
        if let Some((local, domain)) = addr.address.as_deref().and_then(|a| a.rsplit_once('@')) {
            out += &format!(
                "({} NIL {} {})",
                string(addr.name.as_deref()),
                string(Some(local)),
                string(Some(domain))
            );
        }
    }
    if out.is_empty() {
        "NIL".into()
    } else {
        format!("({out})")
    }
}
fn envelope(m: &Message) -> String {
    let fields = [
        string(m.header_raw("Date").map(str::trim)),
        string(m.subject()),
        addresses(m.from()),
        addresses(m.sender().or(m.from())),
        addresses(m.reply_to().or(m.from())),
        addresses(m.to()),
        addresses(m.cc()),
        addresses(m.bcc()),
        string(m.header_raw("In-Reply-To").map(str::trim)),
        string(m.header_raw("Message-ID").map(str::trim)),
    ];
    format!("({})", fields.join(" "))
}
fn params(content: Option<&ContentType>) -> String {
    let pairs: Vec<_> = content
        .and_then(|c| c.attributes())
        .unwrap_or_default()
        .iter()
        .flat_map(|a| [string(Some(&a.name)), string(Some(&a.value))])
        .collect();
    if pairs.is_empty() {
        "NIL".into()
    } else {
        format!("({})", pairs.join(" "))
    }
}
fn structure(m: &Message, index: usize, ext: bool, depth: u8) -> Result<String, &'static str> {
    if depth > 32 {
        return Err("MIME nesting limit");
    }
    let p = &m.parts[index];
    let ct = p.content_type();
    let subtype = string(ct.and_then(|c| c.c_subtype.as_deref()).or(Some("plain")));
    let disp = match p.content_disposition() {
        Some(d) => format!("({} {})", string(Some(&d.c_type)), params(Some(d))),
        None => "NIL".into(),
    };
    let mut fields = Vec::new();
    if let PartType::Multipart(ids) = &p.body {
        for id in ids {
            fields.push(structure(m, *id as usize, ext, depth + 1)?);
        }
        fields.push(subtype);
        if ext {
            fields.push(params(ct));
        }
    } else {
        let ty = ct.map(|c| c.c_type.as_ref()).unwrap_or("text");
        let body = &m.raw_message[p.offset_body as usize..p.offset_end as usize];
        fields.extend([
            string(Some(ty)),
            subtype,
            params(ct),
            string(p.content_id()),
            string(p.content_description()),
            string(p.content_transfer_encoding().or(Some("7BIT"))),
            body.len().to_string(),
        ]);
        if let PartType::Message(nested) = &p.body {
            fields.push(envelope(nested));
            fields.push(structure(nested, 0, ext, depth + 1)?);
        }
        if ty.eq_ignore_ascii_case("text") || matches!(p.body, PartType::Message(_)) {
            fields.push(body.iter().filter(|b| **b == b'\n').count().to_string());
        }
        if ext {
            fields.push("NIL".into());
        }
    }
    if ext {
        fields.push(disp);
    }
    Ok(format!("({})", fields.join(" ")))
}

fn section(m: &Message, sec: &Section) -> Result<(String, Vec<u8>), &'static str> {
    use Section::*;
    let (path, kind) = match sec {
        Part(p) => (Some(p), ""),
        Mime(p) => (Some(p), "MIME"),
        Header(p) => (p.as_ref(), "HEADER"),
        HeaderFields(p, _) => (p.as_ref(), "HEADER.FIELDS"),
        HeaderFieldsNot(p, _) => (p.as_ref(), "HEADER.FIELDS.NOT"),
        Text(p) => (p.as_ref(), "TEXT"),
    };
    let mut parts = Vec::new();
    let mut index = 0;
    if let Some(path) = path {
        for n in path.0.as_ref() {
            if let PartType::Multipart(ids) = &m.parts[index].body {
                index = *ids.get(n.get() as usize - 1).ok_or("unknown MIME part")? as usize;
            } else if !(parts.is_empty() && n.get() == 1) {
                return Err("unknown MIME part");
            }
            parts.push(n.to_string());
        }
    }
    let mut label = kind.to_owned();
    let p = &m.parts[index];
    let head = &m.raw_message[p.offset_header as usize..p.offset_body as usize];
    let body = &m.raw_message[p.offset_body as usize..p.offset_end as usize];
    let bytes = match sec {
        HeaderFields(_, names) | HeaderFieldsNot(_, names) => {
            let exclude = matches!(sec, HeaderFieldsNot(..));
            let mut selected = Vec::new();
            let mut include = false;
            let mut labels = Vec::new();
            for name in names.as_ref() {
                let n = std::str::from_utf8(name.as_ref()).map_err(|_| "bad header field")?;
                if !n
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                {
                    return Err("unsupported header field");
                }
                labels.push(n);
            }
            label = format!("{kind} ({})", labels.join(" "));
            for line in head.split_inclusive(|b| *b == b'\n') {
                if line == b"\r\n" || line == b"\n" {
                    break;
                }
                if !line.starts_with(b" ") && !line.starts_with(b"\t") {
                    include = line.iter().position(|b| *b == b':').is_some_and(|i| {
                        labels
                            .iter()
                            .any(|n| line[..i].eq_ignore_ascii_case(n.as_bytes()))
                    }) != exclude;
                }
                if include {
                    selected.extend(line);
                }
            }
            selected.extend(b"\r\n");
            selected
        }
        Header(_) | Mime(_) => head.to_vec(),
        _ => body.to_vec(),
    };
    if !label.is_empty() {
        parts.push(label);
    }
    Ok((parts.join("."), bytes))
}

pub fn message(
    db: &Store,
    id: u32,
    items: &[Item],
    uid: bool,
    readonly: bool,
) -> Result<Vec<u8>, &'static str> {
    let mut result = Vec::new();
    let mut bits = db.flags(id);
    let mark = !readonly
        && items.iter().any(|i| {
            matches!(
                i,
                Item::Rfc822 | Item::Rfc822Text | Item::BodyExt { peek: false, .. }
            )
        });
    if mark {
        bits |= 1;
    }
    let raw = std::cell::OnceCell::new();
    let message = std::cell::OnceCell::new();
    let bytes = || raw.get_or_init(|| db.raw(id));
    let mime = || {
        message
            .get_or_init(|| MessageParser::default().parse(bytes().as_slice()))
            .as_ref()
            .ok_or("malformed MIME")
    };
    if uid && !items.contains(&Item::Uid) {
        write!(result, "UID {id}").unwrap();
    }
    for item in items {
        if !result.is_empty() {
            result.push(b' ');
        }
        match item {
            Item::Uid => write!(result, "UID {id}"),
            Item::Flags => write!(result, "FLAGS ({})", flags(bits)),
            Item::InternalDate => write!(result, "INTERNALDATE \"{}\"", db.received(id)),
            Item::Rfc822Size => write!(result, "RFC822.SIZE {}", db.size(id)),
            Item::Envelope => write!(result, "ENVELOPE {}", envelope(mime()?)),
            Item::Body | Item::BodyStructure => {
                let ext = matches!(item, Item::BodyStructure);
                write!(
                    result,
                    "{} {}",
                    if ext { "BODYSTRUCTURE" } else { "BODY" },
                    structure(mime()?, 0, ext, 0)?
                )
            }
            _ => {
                let (mut label, data, range) = match item {
                    Item::Rfc822 => ("RFC822".into(), bytes().clone(), None),
                    Item::Rfc822Header => (
                        "RFC822.HEADER".into(),
                        section(mime()?, &Section::Header(None))?.1,
                        None,
                    ),
                    Item::Rfc822Text => (
                        "RFC822.TEXT".into(),
                        section(mime()?, &Section::Text(None))?.1,
                        None,
                    ),
                    Item::BodyExt {
                        section: s,
                        partial,
                        ..
                    } => {
                        let (label, data) = match s {
                            Some(s) => section(mime()?, s)?,
                            None => (String::new(), bytes().clone()),
                        };
                        (format!("BODY[{label}]"), data, *partial)
                    }
                    _ => return Err("unsupported FETCH item"),
                };
                let slice = if let Some((start, count)) = range {
                    label += &format!("<{start}>");
                    let at = (start as usize).min(data.len());
                    &data[at..at.saturating_add(count.get() as usize).min(data.len())]
                } else {
                    &data
                };
                if result.len() + slice.len() > 16 * 1024 * 1024 {
                    return Err("fetch fewer items");
                }
                write!(result, "{label} {{{}}}\r\n", slice.len()).unwrap();
                result.extend(slice);
                Ok(())
            }
        }
        .unwrap();
    }
    if mark {
        db.set_flags(id, bits);
    }
    Ok(result)
}
