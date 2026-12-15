use crate::db::{now_unix, Db};
use axum::http::HeaderMap;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

pub const SESSION_COOKIE_NAME: &str = "duckapi_session";
const SESSION_TTL_SECS: i64 = 60 * 60 * 24 * 7; // 7 days
const LOGIN_WINDOW: Duration = Duration::from_secs(60);
const MAX_LOGIN_FAILURES: usize = 10;

pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn constant_time_eq_str(a: &str, b: &str) -> bool {
    let ha = Sha256::digest(a.as_bytes());
    let hb = Sha256::digest(b.as_bytes());
    bool::from(ha.as_slice().ct_eq(hb.as_slice()))
}

pub fn generate_client_token() -> (String, String, String) {
    let mut bytes = [0u8; 20];
    rand::thread_rng().fill_bytes(&mut bytes);
    let raw = format!("dk_{}", hex::encode(bytes));
    let prefix: String = raw.chars().take(10).collect();
    let hash = sha256_hex(&raw);
    (raw, prefix, hash)
}

pub fn extract_client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    if let Some(real_ip) = headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return real_ip.to_string();
    }
    if let Some(xff) = headers
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
    {
        if let Some(last_hop) = xff
            .rsplit(',')
            .map(str::trim)
            .find(|s| !s.is_empty())
        {
            return last_hop.to_string();
        }
    }
    peer.map(|s| s.ip().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

pub fn is_https_request(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(',').next().unwrap_or("").trim().eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

pub fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for val in headers.get_all(axum::http::header::COOKIE) {
        if let Ok(s) = val.to_str() {
            for part in s.split(';') {
                if let Some((k, v)) = part.trim().split_once('=') {
                    if k.trim() == name {
                        return Some(v.trim().to_string());
                    }
                }
            }
        }
    }
    None
}

pub fn extract_bearer_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .trim();
    let (scheme, token) = raw.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let tok = token.trim();
    if tok.is_empty() {
        None
    } else {
        Some(tok.to_string())
    }
}

pub struct AuthManager {
    admin_password: String,
    session_secret: [u8; 32],
    gateway_api_key: Option<String>,
    login_failures: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl AuthManager {
    pub fn new(admin_password: String, gateway_api_key: Option<String>) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"duckapi-session-v1:");
        hasher.update(admin_password.as_bytes());
        let session_secret: [u8; 32] = hasher.finalize().into();

        Self {
            admin_password,
            session_secret,
            gateway_api_key,
            login_failures: Mutex::new(HashMap::new()),
        }
    }

    pub fn verify_admin_password(&self, candidate: &str) -> bool {
        constant_time_eq_str(candidate, &self.admin_password)
    }

    pub fn is_login_throttled(&self, ip: &str) -> bool {
        let now = Instant::now();
        let mut map = match self.login_failures.lock() {
            Ok(g) => g,
            Err(_) => return false,
        };
        if let Some(q) = map.get_mut(ip) {
            while q.front().is_some_and(|t| now.duration_since(*t) > LOGIN_WINDOW) {
                q.pop_front();
            }
            q.len() >= MAX_LOGIN_FAILURES
        } else {
            false
        }
    }

    pub fn record_login_failure(&self, ip: &str) {
        let now = Instant::now();
        if let Ok(mut map) = self.login_failures.lock() {
            let q = map.entry(ip.to_string()).or_default();
            while q.front().is_some_and(|t| now.duration_since(*t) > LOGIN_WINDOW) {
                q.pop_front();
            }
            q.push_back(now);
            if map.len() > 2048 {
                map.retain(|_, v| {
                    v.back()
                        .is_some_and(|t| now.duration_since(*t) <= LOGIN_WINDOW)
                });
            }
        }
    }

    pub fn clear_login_failures(&self, ip: &str) {
        if let Ok(mut map) = self.login_failures.lock() {
            map.remove(ip);
        }
    }

    pub fn sign_session(&self) -> String {
        self.sign_session_at(now_unix())
    }

    pub fn sign_session_at(&self, now: i64) -> String {
        let expiry = now + SESSION_TTL_SECS;
        let payload = expiry.to_string();
        let mut mac = HmacSha256::new_from_slice(&self.session_secret).expect("HMAC accepts any key size");
        mac.update(payload.as_bytes());
        let sig = hex::encode(mac.finalize().into_bytes());
        format!("{payload}.{sig}")
    }

    pub fn verify_session_value(&self, value: &str, now: i64) -> bool {
        let Some((exp_str, sig_hex)) = value.split_once('.') else {
            return false;
        };
        let Ok(exp) = exp_str.parse::<i64>() else {
            return false;
        };
        if exp <= now {
            return false;
        }
        let Ok(sig_bytes) = hex::decode(sig_hex) else {
            return false;
        };
        let mut mac = HmacSha256::new_from_slice(&self.session_secret).expect("HMAC accepts any key size");
        mac.update(exp_str.as_bytes());
        let expected = mac.finalize().into_bytes();
        sig_bytes.len() == expected.len() && bool::from(sig_bytes.as_slice().ct_eq(expected.as_slice()))
    }

    pub fn is_admin_authenticated(&self, headers: &HeaderMap) -> bool {
        let Some(val) = extract_cookie(headers, SESSION_COOKIE_NAME) else {
            return false;
        };
        self.verify_session_value(&val, now_unix())
    }

    pub fn build_session_cookie(&self, https: bool) -> String {
        let token = self.sign_session();
        let secure = if https { "; Secure" } else { "" };
        format!(
            "{SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={SESSION_TTL_SECS}{secure}"
        )
    }

    pub fn build_logout_cookie(&self, https: bool) -> String {
        let secure = if https { "; Secure" } else { "" };
        format!("{SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0{secure}")
    }

    pub fn verify_gateway_request(&self, headers: &HeaderMap, db: &Db) -> Result<bool, String> {
        let Some(token) = extract_bearer_token(headers) else {
            return Ok(false);
        };
        if let Some(ref static_key) = self.gateway_api_key {
            if constant_time_eq_str(&token, static_key) {
                return Ok(true);
            }
        }
        let hash = sha256_hex(&token);
        db.verify_and_touch_client_key_hash(&hash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn session_cookie_rejects_tampering_and_expiry() {
        let auth = AuthManager::new("super-secret-pass".into(), None);
        let token = auth.sign_session_at(1_000_000);
        assert!(auth.verify_session_value(&token, 1_000_010));
        assert!(!auth.verify_session_value(&token, 1_000_000 + SESSION_TTL_SECS + 1));
        assert!(!auth.verify_session_value(&format!("{token}0"), 1_000_010));

        // Different password invalidates existing session
        let rotated = AuthManager::new("new-password".into(), None);
        assert!(!rotated.verify_session_value(&token, 1_000_010));
    }

    #[test]
    fn client_ip_prefers_x_real_ip_then_rightmost_xff() {
        let mut h = HeaderMap::new();
        h.insert(
            "x-forwarded-for",
            HeaderValue::from_static("1.2.3.4, 198.51.100.7"),
        );
        assert_eq!(extract_client_ip(&h, None), "198.51.100.7");

        h.insert("x-real-ip", HeaderValue::from_static("203.0.113.9"));
        assert_eq!(extract_client_ip(&h, None), "203.0.113.9");
    }

    #[test]
    fn login_throttle_triggers_after_10_failures() {
        let auth = AuthManager::new("pass".into(), None);
        for _ in 0..9 {
            auth.record_login_failure("203.0.113.5");
            assert!(!auth.is_login_throttled("203.0.113.5"));
        }
        auth.record_login_failure("203.0.113.5");
        assert!(auth.is_login_throttled("203.0.113.5"));
        assert!(!auth.is_login_throttled("203.0.113.6"));
        auth.clear_login_failures("203.0.113.5");
        assert!(!auth.is_login_throttled("203.0.113.5"));
    }

    #[test]
    fn gateway_bearer_accepts_env_and_db_keys() {
        let db = Db::open_in_memory().unwrap();
        let auth = AuthManager::new("pass".into(), Some("env_key_123".into()));

        let mut h_env = HeaderMap::new();
        h_env.insert("authorization", HeaderValue::from_static("Bearer env_key_123"));
        assert!(auth.verify_gateway_request(&h_env, &db).unwrap());

        let (raw, prefix, hash) = generate_client_token();
        let created = db.create_client_key("openwebui", &prefix, &hash).unwrap();

        let mut h_db = HeaderMap::new();
        h_db.insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {raw}")).unwrap(),
        );
        assert!(auth.verify_gateway_request(&h_db, &db).unwrap());

        db.toggle_client_key(&created.id, false).unwrap();
        assert!(!auth.verify_gateway_request(&h_db, &db).unwrap());
    }
}
