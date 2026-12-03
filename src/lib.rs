// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
#[cfg(not(target_arch = "wasm32"))]
pub mod client;
mod fetch;

use imap_codec::{
    CommandCodec,
    decode::Decoder,
    imap_types::{
        command::CommandBody as C,
        fetch::MacroOrMessageDataItemNames as Items,
        flag::{Flag, StoreResponse, StoreType},
        mailbox::{ListMailbox, Mailbox},
        search::SearchKey,
        sequence::{Sequence, SequenceSet},
        status::StatusDataItemName as S,
    },
};
use std::{io::Write, num::NonZeroU32};
use subtle::ConstantTimeEq;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    pub type Store;
    #[wasm_bindgen(method)]
    fn ids(this: &Store) -> Vec<u32>;
    #[wasm_bindgen(method)]
    fn expunge(this: &Store);
    #[wasm_bindgen(method)]
    fn validity(this: &Store) -> u32;
    #[wasm_bindgen(method,js_name=nextUid)]
    fn next_uid(this: &Store) -> u32;
    #[wasm_bindgen(method)]
    fn raw(this: &Store, uid: u32) -> Vec<u8>;
    #[wasm_bindgen(method)]
    fn flags(this: &Store, uid: u32) -> u32;
    #[wasm_bindgen(method,js_name=setFlags)]
    fn set_flags(this: &Store, uid: u32, flags: u32);
    #[wasm_bindgen(method)]
    fn received(this: &Store, uid: u32) -> String;
    #[wasm_bindgen(method)]
    fn size(this: &Store, uid: u32) -> u32;
}

fn matches(set: &SequenceSet, n: u32, last: u32) -> bool {
    let Some(last) = NonZeroU32::new(last) else {
        return false;
    };
    set.0.as_ref().iter().any(|seq| match seq {
        Sequence::Single(x) => x.expand(last).get() == n,
        Sequence::Range(a, b) => {
            let (a, b) = (a.expand(last).get(), b.expand(last).get());
            (a.min(b)..=a.max(b)).contains(&n)
        }
    })
}

const FLAGS: [(&str, u32); 5] = [
    ("\\Seen", 1),
    ("\\Answered", 2),
    ("\\Flagged", 4),
    ("\\Draft", 8),
    ("\\Deleted", 16),
];
fn flags(bits: u32) -> String {
    FLAGS
        .iter()
        .filter(|(_, bit)| bits & bit != 0)
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(" ")
}
#[derive(Default, PartialEq, serde::Serialize, serde::Deserialize)]
enum State {
    #[default]
    Login,
    Auth,
    Selected,
    Closed,
}
#[wasm_bindgen]
#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct Session {
    state: State,
    readonly: bool,
    known: Vec<u32>,
}
#[wasm_bindgen]
impl Session {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }
    pub fn checkpoint(&self) -> String {
        serde_json::to_string(self).unwrap()
    }
    pub fn resume(checkpoint: &str) -> Result<Session, JsError> {
        Ok(serde_json::from_str(checkpoint)?)
    }
    pub fn closed(&self) -> bool {
        self.state == State::Closed
    }
    pub fn command(&mut self, line: &[u8], db: &Store, address: &str, secret: &str) -> Vec<u8> {
        let codec = CommandCodec::new();
        let Ok(([], cmd)) = codec.decode(line) else {
            let prefix = line.split(|b| *b == b' ').next().unwrap_or_default();
            if let Ok(tag) = imap_codec::imap_types::core::Tag::try_from(prefix) {
                return format!("{} BAD malformed or unsupported command\r\n", tag.as_ref())
                    .into_bytes();
            }
            self.state = State::Closed;
            return b"* BYE invalid command tag\r\n".to_vec();
        };
        let mut out = Vec::new();
        let result = self.run(cmd.body, db, address, secret, &mut out);
        let tag = cmd.tag.as_ref();
        match result {
            Ok(status) => write!(out, "{tag} OK {status}\r\n").unwrap(),
            Err(reason) => write!(out, "{tag} NO {reason}\r\n").unwrap(),
        }
        out
    }
}
impl Session {
    fn run(
        &mut self,
        cmd: C,
        db: &Store,
        address: &str,
        secret: &str,
        out: &mut Vec<u8>,
    ) -> Result<&'static str, &'static str> {
        let selected = self.state == State::Selected;
        let examining = matches!(cmd, C::Examine { .. });
        let lsub = matches!(cmd, C::Lsub { .. });
        match cmd {
            C::Capability => out.extend(b"* CAPABILITY IMAP4rev1\r\n"),
            C::Logout => {
                self.state = State::Closed;
                out.extend(b"* BYE logging out\r\n")
            }
            C::Noop => {
                if selected {
                    self.sync(db, out, true)?;
                }
            }
            C::Login { username, password } if self.state == State::Login => {
                if secret.is_empty()
                    || !bool::from(password.declassify().as_ref().ct_eq(secret.as_bytes()))
                    || !username.as_ref().eq_ignore_ascii_case(address.as_bytes())
                {
                    self.state = State::Closed;
                    return Err("authentication failed");
                }
                self.state = State::Auth;
            }
            _ if self.state == State::Login => return Err("authenticate first"),
            C::List {
                reference,
                mailbox_wildcard,
            }
            | C::Lsub {
                reference,
                mailbox_wildcard,
            } => {
                let pattern = match &mailbox_wildcard {
                    ListMailbox::Token(x) => x.as_ref(),
                    ListMailbox::String(x) => x.as_ref(),
                };
                let name = if lsub { "LSUB" } else { "LIST" };
                if matches!(reference,Mailbox::Other(ref s) if s.as_ref().is_empty()) {
                    if pattern.is_empty() {
                        write!(out, "* {name} (\\Noselect) NIL \"\"\r\n").unwrap();
                    } else if glob(pattern, b"INBOX") {
                        write!(out, "* {name} () NIL INBOX\r\n").unwrap();
                    }
                }
            }
            C::Select { mailbox } | C::Examine { mailbox } => {
                self.state = State::Auth;
                if mailbox != Mailbox::Inbox {
                    return Err("unknown mailbox");
                }
                self.state = State::Selected;
                self.readonly = examining;
                self.known = db.ids();
                let available = flags(31);
                let permanent = if examining { "" } else { &available };
                write!(out,"* FLAGS ({available})\r\n* {} EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY {}] stable\r\n* OK [UIDNEXT {}] next\r\n* OK [PERMANENTFLAGS ({permanent})] flags\r\n",self.known.len(),db.validity(),db.next_uid()).unwrap();
                return Ok(if examining {
                    "[READ-ONLY] examined"
                } else {
                    "[READ-WRITE] selected"
                });
            }
            C::Status {
                mailbox: Mailbox::Inbox,
                item_names,
            } => {
                let ids = db.ids();
                let mut values = Vec::new();
                for item in item_names.iter() {
                    let (label, n) = match item {
                        S::Messages => ("MESSAGES", ids.len() as u32),
                        S::Recent => ("RECENT", 0),
                        S::UidNext => ("UIDNEXT", db.next_uid()),
                        S::UidValidity => ("UIDVALIDITY", db.validity()),
                        S::Unseen => (
                            "UNSEEN",
                            ids.iter().filter(|id| db.flags(**id) & 1 == 0).count() as u32,
                        ),
                        _ => return Err("unsupported STATUS item"),
                    };
                    values.push(format!("{label} {n}"));
                }
                write!(out, "* STATUS INBOX ({})\r\n", values.join(" ")).unwrap();
            }
            _ if !selected => return Err("select INBOX first"),
            C::Close => {
                if !self.readonly {
                    db.expunge();
                }
                self.state = State::Auth;
            }
            C::Unselect => self.state = State::Auth,
            C::Check => {
                self.sync(db, out, true)?;
            }
            C::Expunge => {
                if self.readonly {
                    return Err("read-only mailbox");
                }
                db.expunge();
                self.sync(db, out, true)?;
            }
            C::Fetch {
                uid,
                sequence_set,
                macro_or_item_names,
            } => {
                let ids = self.sync(db, out, false)?;
                let items = match &macro_or_item_names {
                    Items::Macro(m) => m.expand(),
                    Items::MessageDataItemNames(v) => v.clone(),
                };
                for (i, id) in ids.iter().copied().enumerate() {
                    if matches(
                        &sequence_set,
                        if uid { id } else { i as u32 + 1 },
                        if uid {
                            *ids.last().unwrap()
                        } else {
                            ids.len() as u32
                        },
                    ) {
                        let data = fetch::message(db, id, &items, uid, self.readonly)?;
                        if out.len() + data.len() > 24 * 1024 * 1024 {
                            return Err("fetch a smaller batch");
                        }
                        write!(out, "* {} FETCH (", i + 1).unwrap();
                        out.extend(data);
                        out.extend(b")\r\n");
                    }
                }
            }
            C::Store {
                sequence_set,
                uid,
                flags: requested,
                kind,
                response,
            } => {
                if self.readonly {
                    return Err("read-only mailbox");
                }
                let mut bits = 0;
                for f in requested {
                    bits |= match f {
                        Flag::Seen => 1,
                        Flag::Answered => 2,
                        Flag::Flagged => 4,
                        Flag::Draft => 8,
                        Flag::Deleted => 16,
                        _ => return Err("unsupported flag"),
                    };
                }
                let ids = self.sync(db, out, false)?;
                for (i, id) in ids.iter().copied().enumerate() {
                    if matches(
                        &sequence_set,
                        if uid { id } else { i as u32 + 1 },
                        if uid {
                            *ids.last().unwrap()
                        } else {
                            ids.len() as u32
                        },
                    ) {
                        let old = db.flags(id);
                        let new = match kind {
                            StoreType::Replace => bits,
                            StoreType::Add => old | bits,
                            StoreType::Remove => old & !bits,
                        };
                        db.set_flags(id, new);
                        if response == StoreResponse::Answer {
                            write!(
                                out,
                                "* {} FETCH (UID {id} FLAGS ({}))\r\n",
                                i + 1,
                                flags(new)
                            )
                            .unwrap();
                        }
                    }
                }
            }
            C::Search { criteria, uid, .. } => {
                let ids = self.sync(db, out, false)?;
                let mut found = Vec::new();
                for (i, id) in ids.iter().copied().enumerate() {
                    let n = i as u32 + 1;
                    let mut yes = true;
                    for key in criteria.as_ref() {
                        yes &= match key {
                            SearchKey::All => true,
                            SearchKey::Seen => db.flags(id) & 1 != 0,
                            SearchKey::Unseen => db.flags(id) & 1 == 0,
                            SearchKey::Uid(s) => matches(s, id, *ids.last().unwrap()),
                            SearchKey::SequenceSet(s) => matches(s, n, ids.len() as u32),
                            _ => return Err("unsupported search key"),
                        };
                    }
                    if yes {
                        found.push(if uid { id } else { n })
                    }
                }
                out.extend(b"* SEARCH");
                for n in found {
                    write!(out, " {n}").unwrap()
                }
                out.extend(b"\r\n");
            }
            _ => return Err("unsupported command"),
        }
        Ok("completed")
    }
    fn sync(
        &mut self,
        db: &Store,
        out: &mut Vec<u8>,
        allow_expunge: bool,
    ) -> Result<Vec<u32>, &'static str> {
        let ids = db.ids();
        // FETCH, STORE and SEARCH cannot renumber an active session's sequence set.
        if !ids.starts_with(&self.known) {
            if !allow_expunge {
                return Err("mailbox changed; issue NOOP or reselect INBOX");
            }
            let mut seq = 0;
            self.known.retain(|id| {
                if ids.binary_search(id).is_ok() {
                    seq += 1;
                    true
                } else {
                    write!(out, "* {} EXPUNGE\r\n", seq + 1).unwrap();
                    false
                }
            });
        }
        if self.known.len() != ids.len() {
            write!(out, "* {} EXISTS\r\n", ids.len()).unwrap();
        }
        self.known.clone_from(&ids);
        Ok(ids)
    }
}

// Only one flat mailbox is exposed. Match the five possible prefix lengths.
fn glob(pattern: &[u8], name: &[u8]) -> bool {
    let mut reachable = vec![false; name.len() + 1];
    reachable[0] = true;
    for &p in pattern {
        if p == b'*' || p == b'%' {
            for i in 1..=name.len() {
                reachable[i] |= reachable[i - 1]
            }
        } else {
            for i in (1..=name.len()).rev() {
                reachable[i] = reachable[i - 1] && p.eq_ignore_ascii_case(&name[i - 1])
            }
            reachable[0] = false;
        }
    }
    reachable[name.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_flat_namespace_without_exponential_backtracking() {
        for pattern in [b"in%".as_slice(), b"*B*X", b"%", b"INBOX"] {
            assert!(glob(pattern, b"INBOX"));
        }
        assert!(!glob(b"*sent*", b"INBOX"));
    }
}

#[wasm_bindgen]
pub fn summary(raw: &[u8]) -> String {
    let m = mail_parser::MessageParser::default().parse(raw);
    let field = |name| {
        m.as_ref()
            .and_then(|m| m.header_raw(name))
            .unwrap_or("")
            .trim()
            .chars()
            .take(512)
            .collect::<String>()
    };
    serde_json::json!({"from":field("From"),"subject":field("Subject"),"message_id":field("Message-ID")}).to_string()
}
#[wasm_bindgen]
pub fn valid_sender(raw: &[u8], expected: &str) -> bool {
    use mail_parser::{HeaderName, MessageParser};
    let Some(m) = MessageParser::default().parse(raw) else {
        return false;
    };
    let headers = &m.parts[0].headers;
    if headers
        .iter()
        .filter(|h| h.name == HeaderName::From)
        .count()
        != 1
        || headers.iter().any(|h| {
            matches!(
                h.name,
                HeaderName::Sender
                    | HeaderName::ResentFrom
                    | HeaderName::Bcc
                    | HeaderName::ResentBcc
            )
        })
    {
        return false;
    }
    let Some(from) = m.from() else { return false };
    let mut addrs = from.iter();
    addrs
        .next()
        .and_then(|a| a.address.as_deref())
        .is_some_and(|a| a.eq_ignore_ascii_case(expected))
        && addrs.next().is_none()
}
