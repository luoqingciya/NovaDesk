use std::net::IpAddr;

/// Normalizes user-entered signaling endpoints, allowing bare domains
/// (`desk.example.com`), `https://`/`http://`, IPv4, bracketed/raw IPv6, and full `ws://`/`wss://` URLs.
pub fn normalize_signal_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Signaling URL must not be empty".to_string());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("Signaling URL must not contain whitespace".to_string());
    }

    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("wss://") {
        ("wss", r)
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        ("ws", r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        ("wss", r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        ("ws", r)
    } else if let Some((other, _)) = trimmed.split_once("://") {
        return Err(format!("Unsupported URL scheme: {other}"));
    } else {
        // Bare host/domain or IPv6 literal without scheme
        if trimmed.parse::<IpAddr>().is_ok() && trimmed.contains(':') {
            return Ok(format!("ws://[{trimmed}]:18081/ws/v1"));
        }
        let (auth, _) = match trimmed.find('/') {
            Some(idx) => (&trimmed[..idx], &trimmed[idx..]),
            None => (trimmed, ""),
        };
        let (host, port) =
            split_host_port(auth).ok_or_else(|| "Invalid signaling server address".to_string())?;
        let is_ip_or_local =
            host == "localhost" || host.starts_with('[') || host.parse::<IpAddr>().is_ok();
        let inferred_scheme = if is_ip_or_local || port == Some("18081") {
            "ws"
        } else {
            "wss"
        };
        let default_rest = if is_ip_or_local && port.is_none() {
            if trimmed.contains('/') {
                let (a, p) = trimmed.split_once('/').unwrap();
                return Ok(format!("{inferred_scheme}://{a}:18081/{p}"));
            }
            return Ok(format!("{inferred_scheme}://{trimmed}:18081/ws/v1"));
        } else {
            trimmed
        };
        (inferred_scheme, default_rest)
    };

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    let (host, _port) = split_host_port(authority)
        .ok_or_else(|| "Signaling server host must not be empty".to_string())?;
    if host.is_empty() {
        return Err("Signaling server host must not be empty".to_string());
    }
    let normalized_path = if path.is_empty() || path == "/" {
        "/ws/v1"
    } else {
        path
    };
    Ok(format!("{scheme}://{authority}{normalized_path}"))
}

/// Derives STUN server endpoints for NAT hole punching: prefers the NovaDesk Signal host's
/// built-in UDP STUN responder (`:3478`), plus public fallback STUN servers when non-loopback.
pub fn derive_stun_servers(signal_url: &str) -> Vec<String> {
    let Some(host) = extract_url_host(signal_url) else {
        return Vec::new();
    };
    let mut servers = vec![format!("{host}:3478")];
    if !is_loopback_host(&host) {
        servers.push("stun.cloudflare.com:3478".to_string());
        servers.push("stun.miwifi.com:3478".to_string());
    }
    servers
}

/// Rewrites `ws(s)://127.0.0.1:<port>/...` or `localhost` in `relay_url` to the host
/// used in `signal_url` when `signal_url` points to a non-loopback address (including domains & IPv6).
pub fn rewrite_relay_url_host_if_loopback(relay_url: &str, signal_url: &str) -> String {
    let Some((sig_auth, _)) = split_scheme_authority_path(signal_url) else {
        return relay_url.to_string();
    };
    let (sig_scheme, sig_authority) = sig_auth;
    let Some((sig_host, sig_port)) = split_host_port(sig_authority) else {
        return relay_url.to_string();
    };
    if is_loopback_host(sig_host) {
        return relay_url.to_string();
    }
    let Some((scheme_rest, path)) = split_scheme_authority_path(relay_url) else {
        return relay_url.to_string();
    };
    let (relay_scheme, authority) = scheme_rest;
    let Some((relay_host, relay_port)) = split_host_port(authority) else {
        return relay_url.to_string();
    };
    if !is_loopback_host(relay_host) {
        return relay_url.to_string();
    }
    let out_scheme = if sig_scheme.eq_ignore_ascii_case("wss") {
        "wss"
    } else {
        relay_scheme
    };
    // When Caddy/Nginx terminates wss:// on default port 443, relay runs behind the same domain /ws/relay/v1.
    if out_scheme == "wss" && sig_port.is_none() {
        return format!("wss://{sig_host}{path}");
    }
    match relay_port {
        Some(port) => format!("{out_scheme}://{sig_host}:{port}{path}"),
        None => format!("{out_scheme}://{sig_host}{path}"),
    }
}

fn extract_url_host(url: &str) -> Option<String> {
    let ((_, authority), _) = split_scheme_authority_path(url)?;
    let (host, _) = split_host_port(authority)?;
    Some(host.to_string())
}

fn split_scheme_authority_path(url: &str) -> Option<((&str, &str), &str)> {
    let (scheme, rest) = url.split_once("://")?;
    match rest.find('/') {
        Some(idx) => Some(((scheme, &rest[..idx]), &rest[idx..])),
        None => Some(((scheme, rest), "")),
    }
}

fn split_host_port(authority: &str) -> Option<(&str, Option<&str>)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &authority[..end + 2];
        let after = &rest[end + 1..];
        let port = after.strip_prefix(':');
        return Some((host, port));
    }
    match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && !p.is_empty() => Some((h, Some(p))),
        _ if !authority.is_empty() => Some((authority, None)),
        _ => None,
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(
        host,
        "127.0.0.1" | "localhost" | "[::1]" | "::1" | "0.0.0.0"
    )
}
