// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
use rustls::{ServerConfig, ServerConnection};
use std::io::{Read, Write};
use std::sync::Arc;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Tls(ServerConnection);

#[wasm_bindgen]
impl Tls {
    #[wasm_bindgen(constructor)]
    pub fn new(cert: &str, key: &str) -> Result<Tls, JsError> {
        let chain = rustls_pemfile::certs(&mut cert.as_bytes()).collect::<Result<Vec<_>, _>>()?;
        let key = rustls_pemfile::private_key(&mut key.as_bytes())?
            .ok_or_else(|| JsError::new("Missing TLS key"))?;
        let config = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(chain, key)?;
        Ok(Self(ServerConnection::new(Arc::new(config))?))
    }

    pub fn receive(&mut self, mut wire: &[u8]) -> Result<Vec<u8>, JsError> {
        let mut plain = Vec::new();
        while !wire.is_empty() {
            if self.0.read_tls(&mut wire)? == 0 {
                break;
            }
            let state = self.0.process_new_packets()?;
            let len = plain.len();
            plain.resize(len + state.plaintext_bytes_to_read(), 0);
            self.0.reader().read_exact(&mut plain[len..])?;
        }
        Ok(plain)
    }

    pub fn send(&mut self, plain: &[u8]) -> Result<Vec<u8>, JsError> {
        let mut wire = Vec::new();
        for chunk in plain.chunks(16384) {
            self.0.writer().write_all(chunk)?;
            while self.0.wants_write() {
                self.0.write_tls(&mut wire)?;
            }
        }
        while self.0.wants_write() {
            self.0.write_tls(&mut wire)?;
        }
        Ok(wire)
    }
}
