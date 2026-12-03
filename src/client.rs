// bboxy450-mail-worker · Credit reuse: https://github.com/bboxy450/bboxy450-mail-worker/blob/main/ATTRIBUTION.md
//! Blocking HTTPS mailbox client shared by the CLI, receptionist, pane and bridge.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs, io::Write, path::Path, time::Duration};

#[derive(Serialize, Deserialize, Clone)]
pub struct Pairing {
    pub url: String,
    pub token: String,
}
impl Pairing {
    pub fn load(path: &Path) -> Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                fs::metadata(path)
                    .context("run bboxy-mail setup first")?
                    .permissions()
                    .mode()
                    & 0o077
                    == 0,
                "mail profile must be private (0600)"
            );
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    pub fn save(&self, path: &Path) -> Result<()> {
        let parent = path.parent().context("invalid config path")?;
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        tmp.write_all(&serde_json::to_vec(self)?)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }
}

#[derive(Clone)]
pub struct Client {
    pairing: Pairing,
    agent: ureq::Agent,
}
impl Client {
    pub fn new(pairing: Pairing) -> Result<Self> {
        let uri: ureq::http::Uri = pairing.url.parse()?;
        ensure!(
            uri.authority().is_some_and(|a| !a.as_str().contains('@'))
                && uri.query().is_none()
                && uri.path() == "/",
            "expected Worker origin only"
        );
        ensure!(
            uri.scheme_str() == Some("https")
                || (uri.scheme_str() == Some("http") && uri.host() == Some("127.0.0.1")),
            "HTTPS required outside loopback"
        );
        ensure!(
            pairing.token.len() >= 24
                && pairing
                    .token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
            "invalid credential format"
        );
        let agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .into();
        Ok(Self { pairing, agent })
    }
    pub fn request(
        &self,
        method: &str,
        path: &str,
        data: Option<&Value>,
    ) -> Result<ureq::http::Response<ureq::Body>> {
        ensure!(
            path.starts_with('/') && !path.contains(".."),
            "invalid API path"
        );
        let url = format!("{}/v1{}", self.pairing.url.trim_end_matches('/'), path);
        let auth = format!("Bearer {}", self.pairing.token);
        let mut response = match method {
            "GET" => self.agent.get(&url).header("Authorization", auth).call()?,
            "DELETE" => self
                .agent
                .delete(&url)
                .header("Authorization", auth)
                .call()?,
            "POST" => self
                .agent
                .post(&url)
                .header("Authorization", auth)
                .send_json(data.context("missing request")?)?,
            _ => bail!("invalid method"),
        };
        if !response.status().is_success() {
            let code = response.status();
            let err: Value = response.body_mut().read_json().unwrap_or_default();
            bail!("HTTP {code} {}", err);
        }
        Ok(response)
    }
    pub fn get(&self, path: &str) -> Result<Value> {
        Ok(self.request("GET", path, None)?.body_mut().read_json()?)
    }
    pub fn post(&self, path: &str, data: Value) -> Result<Value> {
        Ok(self
            .request("POST", path, Some(&data))?
            .body_mut()
            .read_json()?)
    }
    pub fn delete(&self, path: &str) -> Result<Value> {
        Ok(self.request("DELETE", path, None)?.body_mut().read_json()?)
    }
    pub fn raw(&self, uid: u64) -> Result<Vec<u8>> {
        Ok(self
            .request("GET", &format!("/messages/{uid}/raw"), None)?
            .body_mut()
            .with_config()
            .limit(8 * 1024 * 1024)
            .read_to_vec()?)
    }
    pub fn changes(&self, after: u64) -> Result<Value> {
        self.get(&format!("/changes?after={after}"))
    }
    pub fn valid_secret(&self, candidate: &[u8]) -> bool {
        use subtle::ConstantTimeEq;
        self.pairing.token.as_bytes().ct_eq(candidate).into()
    }
}
