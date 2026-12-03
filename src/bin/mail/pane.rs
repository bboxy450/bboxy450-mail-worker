// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
use anyhow::Result;
use bboxy450_mail_worker::client::Client;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    sync::mpsc,
    thread,
    time::Duration,
};

fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .collect()
}
fn render(c: &Client, uid: Option<u64>) -> Result<String> {
    let me = c.get("/info")?;
    let mut text = format!(
        "{}   {}   {}\n\n",
        clean(me["address"].as_str().unwrap_or("")),
        clean(me["actor"].as_str().unwrap_or("")),
        if me["paused"] == true {
            "automation paused"
        } else {
            "automation active"
        }
    );
    if let Some(id) = uid {
        let thread = c.get(&format!("/messages/{id}"))?;
        let raw = c.raw(id)?;
        if let Some(m) = mail_parser::MessageParser::default().parse(&raw) {
            text += &format!(
                "{}\n{}\n\n",
                clean(m.subject().unwrap_or("(no subject)")),
                clean(m.header_raw("From").unwrap_or(""))
            );
            for line in m.body_text(0).unwrap_or_default().lines().take(24) {
                text += &clean(line);
                text.push('\n');
            }
        }
        text += &format!(
            "\nThread {}\n",
            if thread["held"] == true {
                "under human control"
            } else {
                "active"
            }
        );
        for event in thread["events"].as_array().into_iter().flatten().take(16) {
            text += &event_line(event);
        }
    } else {
        for m in c.get("/messages")?["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(20)
        {
            text += &format!(
                "{:>5}  {:<26.26}  {}\n",
                m["uid"],
                clean(m["sender"].as_str().unwrap_or("")),
                clean(m["subject"].as_str().unwrap_or("(no subject)"))
            );
        }
        text += "\nRecent activity\n";
        for event in c.get("/activity")?["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(12)
        {
            text += &event_line(event);
        }
    }
    Ok(text)
}
fn event_line(e: &Value) -> String {
    format!(
        "  {}  {}  {}  {}\n",
        e["at"].as_str().unwrap_or(""),
        clean(e["actor"].as_str().unwrap_or("")),
        clean(e["kind"].as_str().unwrap_or("")),
        clean(&e["detail"].to_string())
    )
}
pub fn show(c: Client, once: bool) -> Result<()> {
    if once {
        print!("{}", render(&c, None)?);
        return Ok(());
    }
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for l in io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let mut uid = None;
    let mut draft: Option<(String, Value)> = None;
    let mut status = String::new();
    loop {
        let (screen, help) = if let Some((id, d)) = &draft {
            let content = &d["content"];
            (
                format!(
                    "Draft {}   revision {}   {}\nTo {}\nSubject {}\n\n{}",
                    clean(id),
                    d["revision"],
                    d["state"],
                    clean(content["to"].as_str().unwrap_or("")),
                    clean(content["subject"].as_str().unwrap_or("")),
                    content["text"]
                        .as_str()
                        .unwrap_or("")
                        .lines()
                        .map(clean)
                        .collect::<Vec<_>>()
                        .join("\n")
                ),
                "edit <replacement text> · send · inbox · quit",
            )
        } else {
            (
                render(&c, uid)?,
                "Enter a UID · draft <id> · inbox · pause/resume · hold/release · quit",
            )
        };
        print!("\x1b[2J\x1b[H{screen}\n\n{status}\n{help}\n> ");
        io::stdout().flush()?;
        let line = match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(l) => l,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break,
        };
        let command = line.trim();
        status.clear();
        match command {
            "quit" | "q" => break,
            "inbox" => {
                uid = None;
                draft = None;
            }
            _ if command.starts_with("draft ") => {
                let id = command[6..].trim();
                if super::component(id).is_err() {
                    status = "Invalid draft ID".into();
                    continue;
                }
                match c.get(&format!("/drafts/{id}")) {
                    Ok(d) => draft = Some((id.into(), d)),
                    Err(e) => status = clean(&e.to_string()),
                }
            }
            _ if command == "send" || command.starts_with("edit ") => {
                let Some((id, d)) = &draft else {
                    status = "Open a draft first".into();
                    continue;
                };
                let path = format!("/drafts/{id}");
                let result = if command == "send" {
                    c.post(&format!("{path}/send"), json!({"revision":d["revision"]}))
                } else {
                    let mut payload = d["content"].clone();
                    payload["text"] = json!(&command[5..]);
                    payload["revision"] = d["revision"].clone();
                    payload["uid"] = d["uid"].clone();
                    c.post(&path, payload)
                };
                status = match result {
                    Ok(v) => clean(&v.to_string()),
                    Err(e) => clean(&e.to_string()),
                };
                if let Ok(fresh) = c.get(&path) {
                    draft = Some((id.clone(), fresh));
                }
            }
            "pause" | "resume" | "hold" | "release" => {
                let target = if matches!(command, "hold" | "release") {
                    if uid.is_none() {
                        status = "Select a message first".into();
                        continue;
                    }
                    uid
                } else {
                    None
                };
                if let Err(e) = c.post(
                    "/policy",
                    json!({"uid":target.unwrap_or(0),"paused":matches!(command,"pause"|"hold")}),
                ) {
                    status = clean(&e.to_string());
                }
            }
            _ => {
                if let Ok(id) = command.parse::<u64>() {
                    if c.get(&format!("/messages/{id}")).is_ok() {
                        uid = Some(id)
                    } else {
                        status = "Message unavailable".into()
                    }
                }
            }
        }
    }
    Ok(())
}
