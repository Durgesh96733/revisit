//! WhatsApp Cloud API: the HTTPS transport and where the token is kept.
//! The host is fixed to graph.facebook.com, TLS certificates are always
//! verified (Windows' own TLS stack), no redirects are followed, and nothing
//! is logged.

use revisit_core::messaging::{
    CloudRequest, CloudResponse, CloudTransport, GRAPH_HOST, GRAPH_VERSION,
};
use revisit_core::retention::SecretStore;
use std::time::Duration;

pub struct GraphTransport {
    agent: ureq::Agent,
}

impl GraphTransport {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .build(),
            )
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent("Revisit")
            .build()
            .into();
        Self { agent }
    }
}

/// Path pieces are digits, letters, `/`, `?`, `=` and `_` only (they are
/// built by the core from validated ids), so nothing can change the host.
fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.contains("..")
        && p.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/?=_,".contains(&b))
}

impl CloudTransport for GraphTransport {
    fn call(&self, req: &CloudRequest) -> Result<CloudResponse, String> {
        if !safe_path(&req.path) {
            return Err("bad path".into());
        }
        let url = format!("https://{GRAPH_HOST}/{GRAPH_VERSION}/{}", req.path);
        let auth = zeroize::Zeroizing::new(format!("Bearer {}", req.token.as_str()));
        let result = match &req.body {
            None => self
                .agent
                .get(&url)
                .header("Authorization", auth.as_str())
                .call(),
            Some(b) => self
                .agent
                .post(&url)
                .header("Authorization", auth.as_str())
                .header("Content-Type", "application/json")
                .send(serde_json::to_vec(b).map_err(|_| "encode".to_string())?),
        };
        let mut resp = result.map_err(|_| "network".to_string())?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(64 * 1024)
            .read_to_string()
            .unwrap_or_default();
        Ok(CloudResponse { status, body })
    }
}

#[cfg(windows)]
pub fn secret_store(app_id: &str) -> Box<dyn SecretStore> {
    Box::new(revisit_core::credstore::CredentialManagerStore::new(app_id))
}

/// Development builds on other platforms keep the token in memory only.
#[cfg(not(windows))]
pub fn secret_store(_app_id: &str) -> Box<dyn SecretStore> {
    Box::new(revisit_core::retention::MemorySecretStore::default())
}

/// Open a WhatsApp chat link in the default browser / WhatsApp app.
/// Anything other than a `https://wa.me/<number>?text=…` link is refused.
pub fn open_wa(url: &str) -> Result<(), String> {
    if !revisit_core::messaging::is_allowed_link(url) {
        return Err("refused".into());
    }
    open::that_detached(url)
        .map_err(|_| "Couldn't open WhatsApp. Is a browser installed?".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_graph_paths_and_wa_links() {
        assert!(safe_path("123456/messages"));
        assert!(safe_path("123456?fields=display_phone_number"));
        assert!(!safe_path("/evil.com"));
        assert!(!safe_path("123@evil.com/x"));
        assert!(!safe_path("../me"));
        assert!(!safe_path("1#x"));
        assert!(open_wa("https://evil.com/919876543210").is_err());
        assert!(open_wa("file:///C:/Windows/System32/calc.exe").is_err());
    }
}
