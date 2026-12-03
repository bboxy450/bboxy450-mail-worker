// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use bboxy450_mail_worker::client::Client;
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

pub fn serve(c: Client, imap: u16, smtp: u16) -> Result<()> {
    let info = c.get("/info")?;
    ensure!(
        matches!(info["role"].as_str(), Some("client" | "owner")),
        "pair the desktop with a client credential"
    );
    let imap_socket = TcpListener::bind(("127.0.0.1", imap))?;
    let smtp_socket = TcpListener::bind(("127.0.0.1", smtp))?;
    let address = info["address"]
        .as_str()
        .context("missing address")?
        .to_owned();
    println!(
        "{}",
        json!({"address":address,"imap":imap_socket.local_addr()?.to_string(),"smtp":smtp_socket.local_addr()?.to_string(),"security":"loopback","authentication":"mailbox credential"})
    );
    std::io::stdout().flush()?;
    let connections = Arc::new(AtomicUsize::new(0));
    thread::scope(|s| {
        for (listener, incoming) in [(imap_socket, true), (smtp_socket, false)] {
            let c = c.clone();
            let address = address.clone();
            let connections = connections.clone();
            s.spawn(move || {
                for socket in listener.incoming().flatten() {
                    if connections.fetch_add(1, Ordering::SeqCst) >= 32 {
                        connections.fetch_sub(1, Ordering::SeqCst);
                        continue;
                    }
                    let c = c.clone();
                    let addr = address.clone();
                    let connections = connections.clone();
                    thread::spawn(move || {
                        let result = (|| {
                            socket.set_read_timeout(Some(Duration::from_secs(900)))?;
                            socket.set_write_timeout(Some(Duration::from_secs(30)))?;
                            if incoming {
                                imap_session(socket, &c)
                            } else {
                                smtp_session(socket, &c, &addr)
                            }
                        })();
                        if result.is_err() {
                            eprintln!("mail bridge session ended before completion");
                        }
                        connections.fetch_sub(1, Ordering::SeqCst);
                    });
                }
            });
        }
    });
    Ok(())
}
fn line(reader: &mut BufReader<TcpStream>, limit: usize) -> Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    let n = reader
        .take(limit as u64 + 1)
        .read_until(b'\n', &mut bytes)?;
    if n == 0 {
        return Ok(None);
    }
    ensure!(n <= limit && bytes.ends_with(b"\r\n"), "line framing");
    Ok(Some(bytes))
}
fn imap_session(mut writer: TcpStream, c: &Client) -> Result<()> {
    let mut reader = BufReader::new(writer.try_clone()?);
    let opened = c.post("/imap", json!({}))?;
    let session = opened["session"].as_str().context("missing session ID")?;
    let path = format!("/imap/{session}");
    let run = (|| -> Result<()> {
        writer.write_all(b"* OK bboxy-mail ready\r\n")?;
        while let Some(bytes) = line(&mut reader, 8192)? {
            let cmd = std::str::from_utf8(&bytes)?;
            let mut res = match c.request("POST", &path, Some(&json!({"line":cmd}))) {
                Ok(r) => r,
                Err(_) => {
                    writer.write_all(b"* BYE mailbox unavailable; reconnect\r\n")?;
                    break;
                }
            };
            let closed = res
                .headers()
                .get("X-Mail-Closed")
                .is_some_and(|v| v == "true");
            std::io::copy(&mut res.body_mut().as_reader(), &mut writer)?;
            if closed {
                break;
            }
        }
        Ok(())
    })();
    let _ = c.post(&format!("{path}/close"), json!({}));
    run
}
fn address_arg(arg: &str, prefix: &str) -> Option<String> {
    let (name, v) = arg.split_once(':')?;
    if !name.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let value = v.trim_start().strip_prefix('<')?.split_once('>')?.0;
    if value.contains(['\r', '\n', ' ', '<', '>']) || !value.contains('@') {
        return None;
    }
    Some(value.into())
}
fn auth_response(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    challenge: &str,
) -> Result<Vec<u8>> {
    write!(writer, "334 {challenge}\r\n")?;
    let response = line(reader, 1024)?.context("authentication interrupted")?;
    Ok(STANDARD.decode(&response[..response.len() - 2])?)
}
fn smtp_session(mut w: TcpStream, c: &Client, address: &str) -> Result<()> {
    let mut r = BufReader::new(w.try_clone()?);
    let mut authenticated = false;
    let mut sender = false;
    let mut recipient = None;
    w.write_all(b"220 localhost bboxy-mail\r\n")?;
    while let Some(bytes) = line(&mut r, 8192)? {
        let text = std::str::from_utf8(&bytes[..bytes.len() - 2])?;
        let (command, arg) = text.split_once(' ').unwrap_or((text, ""));
        let reply = match command.to_ascii_uppercase().as_str() {
            "EHLO" | "HELO" => {
                sender = false;
                recipient = None;
                "250-localhost\r\n250-AUTH PLAIN LOGIN\r\n250 SIZE 950000"
            }
            "QUIT" => {
                w.write_all(b"221 bye\r\n")?;
                break;
            }
            "NOOP" => "250 ok",
            "RSET" => {
                sender = false;
                recipient = None;
                "250 reset"
            }
            "AUTH" => {
                let (kind, initial) = arg.split_once(' ').unwrap_or((arg, ""));
                let ok = if kind.eq_ignore_ascii_case("PLAIN") {
                    let data = if initial.is_empty() {
                        auth_response(&mut r, &mut w, "")?
                    } else {
                        STANDARD.decode(initial)?
                    };
                    let fields: Vec<_> = data.split(|b| *b == 0).collect();
                    fields.len() == 3
                        && (fields[0].is_empty() || fields[0] == fields[1])
                        && fields[1].eq_ignore_ascii_case(address.as_bytes())
                        && c.valid_secret(fields[2])
                } else if kind.eq_ignore_ascii_case("LOGIN") {
                    let user = if initial.is_empty() {
                        auth_response(&mut r, &mut w, "VXNlcm5hbWU6")?
                    } else {
                        STANDARD.decode(initial)?
                    };
                    let pass = auth_response(&mut r, &mut w, "UGFzc3dvcmQ6")?;
                    user.eq_ignore_ascii_case(address.as_bytes()) && c.valid_secret(&pass)
                } else {
                    false
                };
                if !ok {
                    w.write_all(b"535 authentication failed\r\n")?;
                    break;
                }
                authenticated = true;
                "235 authenticated"
            }
            _ if !authenticated => "530 authenticate first",
            "MAIL" => {
                recipient = None;
                sender = address_arg(arg, "FROM").is_some_and(|a| a.eq_ignore_ascii_case(address));
                if sender {
                    "250 sender accepted"
                } else {
                    "553 invalid sender"
                }
            }
            "RCPT" if sender => {
                if recipient.is_some() {
                    "452 one envelope recipient per submission"
                } else {
                    recipient = address_arg(arg, "TO");
                    if recipient.is_some() {
                        "250 recipient accepted"
                    } else {
                        "501 invalid recipient"
                    }
                }
            }
            "DATA" if sender && recipient.is_some() => {
                w.write_all(b"354 end with a single dot\r\n")?;
                let mut raw = Vec::new();
                let mut large = false;
                loop {
                    let bytes = line(&mut r, 65536)?.context("truncated message")?;
                    if bytes == b".\r\n" {
                        break;
                    }
                    let part = bytes.strip_prefix(b".").unwrap_or(&bytes);
                    large |= raw.len() + part.len() > 950000;
                    if !large {
                        raw.extend(part);
                    }
                }
                sender = false;
                let to = recipient.take().unwrap();
                if large {
                    "552 message too large"
                } else {
                    match c.post("/smtp", json!({"to":to,"raw":STANDARD.encode(raw)})) {
                        Ok(value) if value["state"] == "sent" => "250 submitted",
                        Err(e) if e.to_string().starts_with("HTTP 400") => {
                            "554 invalid message or From address"
                        }
                        _ => "451 submission unresolved; inspect mailbox history",
                    }
                }
            }
            _ => "503 command unavailable in this state",
        };
        write!(w, "{reply}\r\n")?;
    }
    Ok(())
}
