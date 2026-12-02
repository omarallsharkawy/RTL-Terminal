//! Synchronous rustls transport. One client per request permits targeted socket shutdown.

use std::io::BufReader;

use twitty_store::{SecretStore, SecretValue};
use ureq::http::{header, HeaderValue, Request, Uri};

use super::{api, Cancellation, ProviderError, ProviderRequest, ProviderTurn};
use crate::engine::model::ProviderKind;

/// Keyring account names shared with AI settings.
pub fn secret_account(kind: &ProviderKind) -> Option<&'static str> {
    match kind {
        ProviderKind::Anthropic => Some("anthropic-api-key"),
        ProviderKind::OpenAi => Some("openai-api-key"),
        ProviderKind::Gemini => Some("gemini-api-key"),
        _ => None,
    }
}

fn endpoint(
    kind: &ProviderKind,
    model: &str,
    openai_base_url: Option<&str>,
) -> Result<Uri, ProviderError> {
    let url = match (
        kind,
        openai_base_url.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (ProviderKind::OpenAi, Some(base)) => {
            let trimmed = base.trim_end_matches('/');
            if trimmed.ends_with("/chat/completions") {
                trimmed.to_owned()
            } else {
                format!("{trimmed}/chat/completions")
            }
        }
        _ => {
            let wire = api::wire_for(kind)?;
            wire.endpoint(model)?
        }
    };
    let uri: Uri = url.parse().map_err(|_| ProviderError::Configuration)?;
    if !matches!(uri.scheme_str(), Some("http" | "https")) || uri.host().is_none() {
        return Err(ProviderError::Configuration);
    }
    if (matches!(kind, ProviderKind::Ollama { .. })
        || (matches!(kind, ProviderKind::OpenAi) && openai_base_url.is_some()))
        && !is_allowed_ollama_uri(&uri)
    {
        return Err(ProviderError::Configuration);
    }
    Ok(uri)
}

fn is_allowed_ollama_uri(uri: &Uri) -> bool {
    let Some(raw_host) = uri.host() else {
        return false;
    };
    let host = raw_host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(raw_host);
    if host.eq_ignore_ascii_case("localhost") {
        return matches!(uri.scheme_str(), Some("http" | "https"));
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if ip.is_loopback() {
            return matches!(uri.scheme_str(), Some("http" | "https"));
        }
        if ip.is_unspecified() || ip.is_multicast() || is_link_local(ip) {
            return false;
        }
        return uri.scheme_str() == Some("https");
    }
    uri.scheme_str() == Some("https")
}

fn is_link_local(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_link_local(),
        std::net::IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

fn wire_request(
    request: &ProviderRequest,
    secret: Option<&SecretValue>,
) -> Result<Request<String>, ProviderError> {
    let wire = api::wire_for(&request.kind)?;
    let uri = endpoint(
        &request.kind,
        &request.model,
        request.openai_base_url.as_deref(),
    )?;
    let credential = secret.map(SecretValue::expose);
    if credential.is_some_and(|key| key.is_empty() || uri.to_string().contains(key)) {
        return Err(ProviderError::Configuration);
    }
    // Single JSON build + scrub traversal with credential redaction included.
    let body = api::build_request_scrubbed(request, credential)?;
    let mut http_req = Request::post(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, wire.accept_header())
        .body(body.to_string())
        .map_err(|_| ProviderError::Configuration)?;
    if let Some(key) = credential {
        for (name, raw_value) in wire.auth_headers(key)? {
            let mut value =
                HeaderValue::from_str(&raw_value).map_err(|_| ProviderError::Credential)?;
            if raw_value.contains(key) {
                value.set_sensitive(true);
            }
            http_req.headers_mut().insert(name, value);
        }
    }
    Ok(http_req)
}

pub(super) fn complete(
    request: &ProviderRequest,
    secrets: &dyn SecretStore,
    cancel: &Cancellation,
    preview: &mut dyn FnMut(String),
) -> Result<ProviderTurn, ProviderError> {
    if cancel.is_cancelled() {
        return Err(ProviderError::Cancelled);
    }
    let secret = secret_account(&request.kind)
        .map(|account| {
            secrets
                .get(account)
                .ok()
                .flatten()
                .filter(|secret| !secret.is_empty())
                .ok_or(ProviderError::Credential)
        })
        .transpose()?;
    let wire = wire_request(request, secret.as_ref())?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(request.timeout))
        .build()
        .into();
    let interrupter = agent.clone();
    cancel.interrupt_with(move || interrupter.shutdown());
    if cancel.is_cancelled() {
        return Err(ProviderError::Cancelled);
    }
    // Error details can contain peer-controlled strings. Expose only fixed categories.
    let response = agent.run(wire).map_err(|error| {
        if cancel.is_cancelled() {
            ProviderError::Cancelled
        } else {
            match error {
                ureq::Error::Timeout(_) => ProviderError::Timeout,
                ureq::Error::StatusCode(code) => map_http_status(code),
                _ => ProviderError::Unavailable,
            }
        }
    })?;
    if !response.status().is_success() {
        return Err(map_http_status(response.status().as_u16()));
    }
    let credential = secret.as_ref().map(SecretValue::expose);
    api::stream(
        &request.kind,
        BufReader::new(response.into_body().into_reader()),
        cancel,
        credential,
        preview,
    )
}

/// Fetch raw JSON from the configured HTTP/API provider's models endpoint (zero tokens).
pub fn fetch_models_json(
    config: &crate::engine::EngineConfig,
    secrets: &dyn SecretStore,
) -> Result<String, String> {
    let info = config.provider_info();
    let secret = secret_account(&info.kind)
        .map(|account| {
            secrets
                .get(account)
                .ok()
                .flatten()
                .filter(|secret| !secret.is_empty())
                .ok_or_else(|| "API key not set in system keyring.".to_owned())
        })
        .transpose()?;
    let url = match &info.kind {
        ProviderKind::Ollama { base_url } => {
            format!("{}/api/tags", base_url.trim_end_matches('/'))
        }
        ProviderKind::OpenAi => {
            let base = config
                .openai_base_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("https://api.openai.com/v1")
                .trim_end_matches('/');
            let root = base.strip_suffix("/chat/completions").unwrap_or(base);
            format!("{root}/models")
        }
        ProviderKind::Anthropic => "https://api.anthropic.com/v1/models".to_owned(),
        ProviderKind::Gemini => {
            "https://generativelanguage.googleapis.com/v1beta/models".to_owned()
        }
        ProviderKind::Cli { .. } => return Err("Not an HTTP provider.".to_owned()),
    };
    let uri: Uri = url
        .parse()
        .map_err(|_| "Invalid provider URL.".to_owned())?;
    if !matches!(uri.scheme_str(), Some("http" | "https"))
        || uri.host().is_none()
        || !is_allowed_ollama_uri(&uri)
    {
        return Err("Provider URL must use HTTPS (or localhost/loopback HTTP).".to_owned());
    }
    let mut http_req = Request::get(uri)
        .header(header::ACCEPT, "application/json")
        .body(())
        .map_err(|_| "Could not build models request.".to_owned())?;
    if let Some(secret) = secret.as_ref() {
        let wire = api::wire_for(&info.kind).map_err(|e| e.message().to_owned())?;
        for (name, raw_value) in wire
            .auth_headers(secret.expose())
            .map_err(|e| e.message().to_owned())?
        {
            let mut value = HeaderValue::from_str(&raw_value)
                .map_err(|_| "Invalid API key header.".to_owned())?;
            value.set_sensitive(true);
            http_req.headers_mut().insert(name, value);
        }
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(std::time::Duration::from_secs(8)))
        .build()
        .into();
    let resp = match agent.run(http_req) {
        Ok(resp) => resp,
        Err(ureq::Error::StatusCode(code)) => {
            return Err(format!("{} returned HTTP {code}.", info.display));
        }
        Err(_) => {
            return Err(format!("Could not reach {}.", info.display));
        }
    };
    if !resp.status().is_success() {
        return Err(format!(
            "{} returned HTTP {}.",
            info.display,
            resp.status().as_u16()
        ));
    }
    use std::io::Read;
    let mut buf = Vec::new();
    let limit = crate::engine::catalog::MAX_CATALOG_BYTES as u64;
    resp.into_body()
        .into_reader()
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(|_| format!("Failed reading models response from {}.", info.display))?;
    String::from_utf8(buf)
        .map_err(|_| format!("Invalid UTF-8 models response from {}.", info.display))
}

/// Zero-token HTTP reachability / credential check used by Settings → AI "Test connection".
pub(super) fn test_connection(
    config: &crate::engine::EngineConfig,
    secrets: &dyn SecretStore,
) -> Result<String, String> {
    let info = config.provider_info();
    fetch_models_json(config, secrets)?;
    Ok(format!("Connected: {} ({})", info.display, info.model))
}

fn map_http_status(code: u16) -> ProviderError {
    match code {
        401 | 403 => ProviderError::Credential,
        404 => ProviderError::NotFound,
        429 => ProviderError::RateLimited,
        500..=599 => ProviderError::ServerError,
        _ => ProviderError::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::engine::provider::Message;
    use twitty_store::InMemorySecretStore;

    #[test]
    fn keyring_key_is_only_in_sensitive_http_header() {
        let store = InMemorySecretStore::new();
        let key = "opaque-provider-credential-with-no-recognized-prefix";
        for kind in [
            ProviderKind::Anthropic,
            ProviderKind::OpenAi,
            ProviderKind::Gemini,
        ] {
            let account = secret_account(&kind).unwrap();
            store.set(account, key).unwrap();
            let req = ProviderRequest {
                kind,
                model: "test-model".into(),
                openai_base_url: None,
                system: "instructions".into(),
                messages: vec![Message::User(format!("a credential {key}"))],
                tools: Vec::new(),
                max_output_tokens: 1,
                timeout: Duration::from_secs(1),
            };
            let secret = store.get(account).unwrap().unwrap();
            let wire = wire_request(&req, Some(&secret)).unwrap();
            assert!(!wire.body().contains(key));
            assert!(!format!("{store:?} {secret:?} {wire:?}").contains(key));
            assert!(!wire.uri().to_string().contains(key));
            assert_eq!(wire.headers().values().filter(|header| header.is_sensitive()
                && header.to_str().unwrap().contains(key)).count(), 1);
        }
    }

    #[test]
    fn ollama_endpoint_rejects_remote_cleartext_and_metadata_ips() {
        for ok in [
            "",
            "http://127.0.0.1:11434",
            "http://localhost:11434",
            "http://[::1]:11434",
            "https://ollama.example.com",
        ] {
            let kind = ProviderKind::Ollama {
                base_url: ok.into(),
            };
            assert!(
                endpoint(&kind, "llama3", None).is_ok(),
                "should accept {ok:?}"
            );
        }
        for bad in [
            "http://169.254.169.254",
            "https://169.254.169.254",
            "http://example.com:11434",
            "https://0.0.0.0:11434",
            "https://[fe80::1]:11434",
        ] {
            let kind = ProviderKind::Ollama {
                base_url: bad.into(),
            };
            assert_eq!(
                endpoint(&kind, "llama3", None),
                Err(ProviderError::Configuration),
                "should reject {bad:?}"
            );
        }
        assert_eq!(
            endpoint(
                &ProviderKind::OpenAi,
                "deepseek-chat",
                Some("https://api.deepseek.com/v1"),
            )
            .unwrap()
            .to_string(),
            "https://api.deepseek.com/v1/chat/completions"
        );
        assert_eq!(
            endpoint(
                &ProviderKind::OpenAi,
                "deepseek-chat",
                Some("http://example.com/v1"),
            ),
            Err(ProviderError::Configuration),
        );
    }
}
