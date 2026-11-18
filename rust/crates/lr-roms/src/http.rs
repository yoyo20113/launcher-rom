//! Accès HTTP (GET seulement) commun aux modules : le `fetch` du JS. Une seule interface (`Http`) pour
//! le vrai réseau (ureq, bloquant) et pour les faux serveurs des tests.
//!
//!   let http = default_http();
//!   let r = http.get("https://…", &[("User-Agent", "launcher-rom")])?;   // erreur = réseau injoignable
//!   if r.ok() { let texte = r.text()?; }                                  // statut HTTP comme fetch

use anyhow::{Context, Result};
use std::io::Read;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Réponse : statut, adresse finale (après redirections), en-têtes, corps à lire.
pub struct HttpResponse {
    pub status: u16,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Box<dyn Read + Send>,
}

impl HttpResponse {
    /// Réponse fabriquée (tests).
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self { status, url: String::new(), headers: vec![], body: Box::new(std::io::Cursor::new(body.into())) }
    }
    pub fn json_value(status: u16, v: &serde_json::Value) -> Self {
        Self::new(status, serde_json::to_vec(v).unwrap_or_default()).with_header("content-type", "application/json")
    }
    pub fn with_header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.to_string(), v.to_string()));
        self
    }
    pub fn with_url(mut self, u: &str) -> Self {
        self.url = u.to_string();
        self
    }
    /// Statut 2xx (`res.ok`).
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn bytes(mut self) -> Result<Vec<u8>> {
        let mut v = Vec::new();
        self.body.read_to_end(&mut v).context("Lecture de la réponse interrompue")?;
        Ok(v)
    }
    pub fn text(self) -> Result<String> {
        let b = self.bytes()?;
        Ok(String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
    }
    pub fn json<T: serde::de::DeserializeOwned>(self) -> Result<T> {
        let b = self.bytes()?;
        serde_json::from_slice(&b).context("Réponse JSON illisible")
    }
}

pub trait Http: Send + Sync {
    /// GET ; Err seulement si le serveur est injoignable (un statut 404 / 500 est une réponse).
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse>;
}

pub type SharedHttp = Arc<dyn Http>;

/// Vrai réseau (ureq, redirections suivies).
pub struct UreqHttp {
    agent: ureq::Agent,
}

impl Default for UreqHttp {
    fn default() -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .build()
            .into();
        Self { agent }
    }
}

impl Http for UreqHttp {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse> {
        use ureq::ResponseExt;
        let mut req = self.agent.get(url);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let res = req.call().map_err(|e| anyhow::anyhow!("{e}"))?;
        let status = res.status().as_u16();
        let final_url = res.get_uri().to_string();
        let headers = res
            .headers()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let body = res.into_body().into_reader();
        Ok(HttpResponse { status, url: final_url, headers, body: Box::new(body) })
    }
}

/// Accès réseau partagé par défaut.
pub fn default_http() -> SharedHttp {
    static H: OnceLock<SharedHttp> = OnceLock::new();
    H.get_or_init(|| Arc::new(UreqHttp::default())).clone()
}

/// Faux serveur à partir d'une fonction (tests).
pub struct FnHttp<F>(pub F);

impl<F> Http for FnHttp<F>
where
    F: Fn(&str) -> Result<HttpResponse> + Send + Sync,
{
    fn get(&self, url: &str, _headers: &[(&str, &str)]) -> Result<HttpResponse> {
        (self.0)(url).map(|r| if r.url.is_empty() { r.with_url(url) } else { r })
    }
}

pub fn fn_http<F>(f: F) -> SharedHttp
where
    F: Fn(&str) -> Result<HttpResponse> + Send + Sync + 'static,
{
    Arc::new(FnHttp(f))
}

/// Hôte d'une adresse (pour les messages d'erreur `… sur github.com`).
pub fn host_of(u: &str) -> String {
    url::Url::parse(u).ok().and_then(|x| x.host_str().map(str::to_string)).unwrap_or_default()
}
