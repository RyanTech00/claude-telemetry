//! Blocking HTTPS with JSON bodies (ureq + rustls: no OpenSSL, no runtime).

use serde_json::Value;
use std::sync::OnceLock;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub body: String,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn json(&self) -> Option<Value> {
        serde_json::from_str(&self.body).ok()
    }
}

fn builder() -> ureq::AgentBuilder {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .user_agent(&format!("cc-telemetry/{}", crate::util::VERSION))
}

/// For requests that carry a secret (the Supabase key in `apikey`, the
/// machine key in `X-Api-Key`, a bot token in the URL): never follows a
/// redirect, since ureq would send those headers on to the new host. A 3xx
/// comes back as a non-ok `Response`.
fn api_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| builder().redirects(0).build())
}

/// For public downloads that carry no secret (GitHub releases, the price
/// list): follows redirects, HTTPS only.
fn public_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| builder().https_only(true).build())
}

/// Send a request that carries a secret; redirects are not followed. HTTP
/// error statuses come back as a `Response`; only transport failures (DNS,
/// TLS, timeout) are `Err`.
pub fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
) -> Result<Response, String> {
    send(api_agent(), method, url, headers, body)
}

/// `request` for public URLs with no secret in them: follows redirects,
/// HTTPS only.
pub fn request_public(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
) -> Result<Response, String> {
    send(public_agent(), method, url, headers, body)
}

fn send(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
) -> Result<Response, String> {
    let mut req = agent.request(method, url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let res = match body {
        Some(b) => req
            .set("Content-Type", "application/json")
            .send_string(&b.to_string()),
        None => req.call(),
    };
    let resp = match res {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return Err(transport_error(&e)),
    };
    let status = resp.status();
    let body = resp
        .into_string()
        .map_err(|e| format!("reading the response: {e}"))?;
    Ok(Response { status, body })
}

/// Download raw bytes from a public URL (release assets), following
/// redirects, HTTPS only. Never give it a secret.
pub fn get_bytes(url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let mut req = public_agent().get(url).timeout(Duration::from_secs(300));
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = req.call().map_err(|e| match e {
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        e => transport_error(&e),
    })?;
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut resp.into_reader(), &mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Is `url` a base URL we may send a secret to: `https://`, or `http://`
/// only to this machine (a local Supabase in development)?
pub fn is_secure_base_url(url: &str) -> bool {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host_port.is_empty() || host_port.contains('@') {
        return false;
    }
    match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => {
            let host = if let Some(v6) = host_port.strip_prefix('[') {
                v6.split(']').next().unwrap_or("")
            } else {
                host_port.split(':').next().unwrap_or("")
            };
            host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
        }
        _ => false,
    }
}

/// Transport errors without the URL (it can carry query values).
fn transport_error(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Transport(t) => format!("{}: {}", t.kind(), t.message().unwrap_or("")),
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
    }
}

/// Percent-encode a query value (RFC 3986 unreserved characters kept).
pub fn encode(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secure_base_urls() {
        for ok in [
            "https://abc.supabase.co",
            "https://abc.supabase.co/",
            " HTTPS://abc.supabase.co ",
            "http://localhost:54321",
            "http://127.0.0.1:54321/",
            "http://[::1]:54321",
        ] {
            assert!(is_secure_base_url(ok), "{ok}");
        }
        for bad in [
            "http://abc.supabase.co",
            "http://localhost.example.com",
            "http://127.0.0.1.example.com",
            "http://user@localhost",
            "https://",
            "ftp://abc.supabase.co",
            "abc.supabase.co",
            "",
        ] {
            assert!(!is_secure_base_url(bad), "{bad}");
        }
    }
}
