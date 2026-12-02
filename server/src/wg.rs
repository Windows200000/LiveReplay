//! Player names proven with a Wargaming login (Wargaming's OpenID login of the public developer API).
//!
//! Without it, the first uploader key that uploads for a player name owns that name (and with it the
//! right to delete that player's uploads), so anyone could take a name first. With `WG_APP_ID` set
//! (an application id from https://developers.wargaming.net), the app can sign in with Wargaming:
//!
//! 1. the app asks `POST /api/auth/wg/start?realm=EU` (with its key) and opens the returned URL;
//! 2. the player signs in on Wargaming's own page; Wargaming sends the browser back to
//!    `/api/auth/wg/callback?state=..&status=ok&access_token=..&account_id=..`;
//! 3. the server asks Wargaming whether that access token belongs to that account (the account's
//!    private data is only returned for its own token) and takes the nickname from Wargaming's answer;
//! 4. that player name now belongs to the key that started the login, also if another key had
//!    claimed it before, and is marked as proven (`verified.json`: name -> Wargaming account id).
//!
//! Uploads (battles and game data) are only accepted for names this key proved, unless
//! `REQUIRE_WG_LOGIN=0`. Signing in also moves every battle uploaded under that name (by any key)
//! to the signed-in key.
//! The access token is used once and then signed out; it is never stored. Passwords never reach
//! this server (the login happens on Wargaming's site).

/// Wargaming API host of a realm (as `version.xml` of the game names it).
pub fn api_host(realm: &str) -> Option<&'static str> {
    match realm.trim().to_ascii_uppercase().as_str() {
        "EU" => Some("api.worldoftanks.eu"),
        "NA" | "US" => Some("api.worldoftanks.com"),
        "ASIA" | "SEA" => Some("api.worldoftanks.asia"),
        _ => None,
    }
}

pub fn app_id() -> Option<String> {
    std::env::var("WG_APP_ID").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Uploads need a name proven with a Wargaming login: always when the login is set up, unless
/// `REQUIRE_WG_LOGIN=0` (for a test server).
pub fn required() -> bool {
    app_id().is_some() && !std::env::var("REQUIRE_WG_LOGIN").is_ok_and(|v| v == "0" || v.eq_ignore_ascii_case("false"))
}

/// This server's public address (`PUBLIC_URL`, else `https://` + `DOMAIN`).
pub fn public_url() -> String {
    if let Ok(u) = std::env::var("PUBLIC_URL") {
        return u.trim_end_matches('/').to_string();
    }
    format!("https://{}", std::env::var("DOMAIN").unwrap_or_else(|_| "wot.arne.my".into()).trim())
}

pub fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Wargaming's login page; it sends the browser back to our callback with this `state`.
pub fn login_url(app: &str, realm: &str, state: &str) -> Option<String> {
    let host = api_host(realm)?;
    let back = format!("{}/api/auth/wg/callback?state={state}", public_url());
    Some(format!("https://{host}/wot/auth/login/?application_id={app}&redirect_uri={}", url_encode(&back)))
}

/// The sign-in page itself, asked for by the server: with a "Server" application id Wargaming only
/// answers requests from the server's registered address, so the browser can't open the login
/// URL above directly. With `nofollow=1` Wargaming returns the address of its actual sign-in page
/// (which any browser may open) instead of redirecting.
pub fn sign_in_page(app: &str, realm: &str, state: &str) -> Result<String, String> {
    let url = format!("{}&nofollow=1", login_url(app, realm, state).ok_or("unknown realm")?);
    let v: serde_json::Value = agent().get(&url).call().map_err(|e| format!("Wargaming did not answer: {e}"))?.body_mut().read_json().map_err(|e| e.to_string())?;
    if v.get("status").and_then(|s| s.as_str()) != Some("ok") {
        let msg = v.pointer("/error/message").and_then(|m| m.as_str()).unwrap_or("error");
        return Err(format!("Wargaming: {msg}"));
    }
    let loc = v.pointer("/data/location").and_then(|l| l.as_str()).ok_or("Wargaming returned no sign-in page")?;
    if !wargaming_url(loc) {
        return Err("unexpected sign-in address from Wargaming".into());
    }
    Ok(loc.to_string())
}

/// An https address on one of Wargaming's own sites (host parsed strictly: no user part, no
/// tricks with `?`, `#` or `\` before the path).
pub fn wargaming_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.contains(['@', '\\', ':', ' ']) || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return false;
    }
    ["wargaming.net", "worldoftanks.eu", "worldoftanks.com", "worldoftanks.asia"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(15))).build().into()
}

/// Ask Wargaming whether `token` is a valid sign-in of `account`; returns the account's nickname.
pub fn verify(app: &str, realm: &str, account: i64, token: &str) -> Result<String, String> {
    let host = api_host(realm).ok_or("unknown realm")?;
    let url = format!(
        "https://{host}/wot/account/info/?application_id={app}&account_id={account}&access_token={}&fields=nickname,private.is_bound_to_phone",
        url_encode(token)
    );
    let v: serde_json::Value = agent().get(&url).call().map_err(|e| format!("Wargaming did not answer: {e}"))?.body_mut().read_json().map_err(|e| e.to_string())?;
    if v.get("status").and_then(|s| s.as_str()) != Some("ok") {
        let msg = v.pointer("/error/message").and_then(|m| m.as_str()).unwrap_or("error");
        return Err(format!("Wargaming: {msg}"));
    }
    let acc = v.pointer(&format!("/data/{account}")).ok_or("no such account")?;
    // Private data comes only with a token of this very account.
    if acc.get("private").is_none_or(|p| p.is_null()) {
        return Err("the sign-in does not belong to this account".into());
    }
    let nick = acc.get("nickname").and_then(|n| n.as_str()).ok_or("no nickname")?.to_string();
    // The token is not needed any more.
    let _ = agent().post(&format!("https://{host}/wot/auth/logout/")).send_form([("application_id", app), ("access_token", token)]);
    Ok(nick)
}

/// Small page shown in the browser after the login.
pub fn page(ok: bool, text: &str) -> String {
    let esc: String = text.chars().map(|c| match c {
        '<' => "&lt;".to_string(),
        '>' => "&gt;".to_string(),
        '&' => "&amp;".to_string(),
        '"' => "&quot;".to_string(),
        c => c.to_string(),
    }).collect();
    let (title, color) = if ok { ("Signed in", "#7c7") } else { ("Sign-in failed", "#e77") };
    format!(
        "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\"><title>LiveReplay - {title}</title>\
<body style=\"background:#14181f;color:#ddd;font:16px system-ui,sans-serif;display:flex;align-items:center;justify-content:center;height:90vh;margin:0 16px\">\
<div><h2 style=\"color:{color}\">{title}</h2><p>{esc}</p><p style=\"color:#888\">You can close this window and go back to LiveReplay.</p></div>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_url_is_encoded() {
        std::env::set_var("PUBLIC_URL", "https://example.org");
        let u = login_url("abc123", "eu", "STATE").unwrap();
        assert_eq!(u, "https://api.worldoftanks.eu/wot/auth/login/?application_id=abc123&redirect_uri=https%3A%2F%2Fexample.org%2Fapi%2Fauth%2Fwg%2Fcallback%3Fstate%3DSTATE");
        assert!(login_url("a", "RU", "s").is_none());
    }

    #[test]
    fn only_wargaming_hosts() {
        assert!(wargaming_url("https://eu.wargaming.net/id/openid/?a=b"));
        assert!(wargaming_url("https://api.worldoftanks.eu/wot/auth/login/"));
        for bad in ["http://eu.wargaming.net/", "https://evil.com?.wargaming.net", "https://evil.com#x.wargaming.net", "https://wargaming.net@evil.com/", "https://evil.com\\.wargaming.net", "https://notwargaming.net/", "https://eu.wargaming.net:8443/"] {
            assert!(!wargaming_url(bad), "{bad}");
        }
    }

    #[test]
    fn page_escapes() {
        assert!(page(false, "<script>").contains("&lt;script&gt;"));
    }
}
