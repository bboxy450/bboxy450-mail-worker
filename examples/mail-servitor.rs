// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
// Uses the Singularity Servitor port ABI:
// https://github.com/bboxy450/bboxy450-singularity/blob/main/crates/bboxy450-servitor/src/lib.rs

#[cfg(target_arch = "wasm32")]
mod guest {
    const META: &[u8] = br#"{"title":"Mailbox MIME","ports":["jobs","results"],"job":"summarize incoming MIME and validate outgoing From headers","watch":"read the results port or mailbox API","dismiss":"stop calling frame to dismiss the stateless worker"}"#;
    #[unsafe(link_section = "bboxy")]
    #[used]
    static META_SECTION: [u8; META.len()] = *META.first_chunk::<{ META.len() }>().unwrap();

    const CHUNK: usize = 64 * 1024;
    const MAX_MAIL: usize = 8 * 1024 * 1024;

    #[link(wasm_import_module = "bboxy")]
    unsafe extern "C" {
        fn recv(port: *const u8, port_len: usize, out: *mut u8, cap: usize) -> i32;
        fn send(port: *const u8, port_len: usize, bytes: *const u8, len: usize) -> i32;
    }

    fn receive(buf: &mut [u8]) -> Option<usize> {
        let n = unsafe { recv(b"jobs".as_ptr(), 4, buf.as_mut_ptr(), buf.len()) };
        usize::try_from(n).ok().filter(|&n| n <= buf.len())
    }

    // One job per frame: opcode and optional sender, MIME chunks, empty terminator.
    // A partial or oversized job yields no result and retains no state.
    #[unsafe(no_mangle)]
    pub extern "C" fn frame(_dt: f32) {
        let mut chunk = vec![0; CHUNK];
        let Some(header_size) = receive(&mut chunk) else {
            return;
        };
        let header = chunk[..header_size].to_vec();
        let mut raw = Vec::new();
        loop {
            let Some(n) = receive(&mut chunk) else {
                return;
            };
            if n == 0 {
                break;
            }
            if raw.len() + n > MAX_MAIL {
                return;
            }
            raw.extend_from_slice(&chunk[..n]);
        }
        let result = match header.as_slice() {
            [b'S'] => summary(&raw).into_bytes(),
            [b'V', expected @ ..] => {
                let Ok(expected) = std::str::from_utf8(expected) else {
                    return;
                };
                vec![u8::from(valid_sender(&raw, expected))]
            }
            _ => return,
        };
        unsafe { send(b"results".as_ptr(), 7, result.as_ptr(), result.len()) };
    }

    fn summary(raw: &[u8]) -> String {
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
    fn valid_sender(raw: &[u8], expected: &str) -> bool {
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
}
