//! Public-internet security primitives for QuickAgent Hub:
//! invite-code registration gate, bounded per-IP/per-account rate limiting,
//! login failure lockout, per-IP KDF concurrency guard, and strict response headers.

use super::{Result, error, hash};
use axum::{
    Extension,
    extract::ConnectInfo,
    http::{HeaderMap, HeaderValue, Request, StatusCode, header},
    middleware::Next,
    response::Response,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const MAX_TRACKED_KEYS: usize = 4096;
const LOCKOUT_WINDOW: Duration = Duration::from_secs(15 * 60);
const LOCKOUT_DURATION: Duration = Duration::from_secs(5 * 60);
const LOCKOUT_THRESHOLD: usize = 8;

#[derive(Clone, Debug)]
pub struct HubSecurityConfig {
    pub invite_code: Option<String>,
    pub trust_proxy: bool,
    pub allowed_origins: Vec<String>,
    pub rate_limits_enabled: bool,
}

impl Default for HubSecurityConfig {
    fn default() -> Self {
        Self {
            invite_code: None,
            trust_proxy: false,
            allowed_origins: Vec::new(),
            rate_limits_enabled: true,
        }
    }
}

impl HubSecurityConfig {
    pub fn normalized(mut self) -> Self {
        self.invite_code = self
            .invite_code
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self.allowed_origins = self
            .allowed_origins
            .into_iter()
            .map(|s| s.trim().trim_end_matches('/').to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        self
    }

    pub fn invite_required(&self) -> bool {
        self.invite_code.is_some()
    }
}

#[derive(Default)]
struct LimiterState {
    buckets: HashMap<String, VecDeque<Instant>>,
    failures: HashMap<String, FailureEntry>,
    active_kdf_ips: HashSet<String>,
}

struct FailureEntry {
    attempts: VecDeque<Instant>,
    locked_until: Option<Instant>,
}

#[derive(Clone)]
pub struct HubSecurity {
    config: Arc<HubSecurityConfig>,
    state: Arc<Mutex<LimiterState>>,
}

impl HubSecurity {
    pub fn new(config: HubSecurityConfig) -> Self {
        Self {
            config: Arc::new(config.normalized()),
            state: Arc::new(Mutex::new(LimiterState::default())),
        }
    }

    pub fn invite_required(&self) -> bool {
        self.config.invite_required()
    }

    pub fn verify_invite_code(&self, provided: Option<&str>) -> Result<()> {
        let Some(expected) = self.config.invite_code.as_deref() else {
            return Ok(());
        };
        let got = provided.map(str::trim).unwrap_or("");
        if got.is_empty() {
            return Err(error(StatusCode::FORBIDDEN, "注册需要填写正确的邀请码"));
        }
        // Compare fixed-length SHA-256 digests in constant time to avoid length/timing leaks.
        let expected_digest = hash(expected);
        let got_digest = hash(got);
        let mut diff = 0u8;
        for (a, b) in expected_digest.iter().zip(got_digest.iter()) {
            diff |= a ^ b;
        }
        if diff != 0 {
            return Err(error(StatusCode::FORBIDDEN, "注册需要填写正确的邀请码"));
        }
        Ok(())
    }

    pub fn client_ip(
        &self,
        peer: Option<Extension<ConnectInfo<SocketAddr>>>,
        headers: &HeaderMap,
    ) -> String {
        if self.config.trust_proxy {
            if let Some(xff) = headers
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split(',').next())
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 64)
            {
                return xff.to_owned();
            }
            if let Some(real_ip) = headers
                .get("x-real-ip")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 64)
            {
                return real_ip.to_owned();
            }
        }
        peer.map(|Extension(ConnectInfo(addr))| addr.ip().to_string())
            .unwrap_or_else(|| "direct".to_owned())
    }

    pub fn check_rate(
        &self,
        scope: &str,
        key: &str,
        max_hits: usize,
        window_secs: u64,
    ) -> Result<()> {
        if !self.config.rate_limits_enabled {
            return Ok(());
        }
        let now = Instant::now();
        let window = Duration::from_secs(window_secs);
        let mut st = self
            .state
            .lock()
            .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "限流服务暂不可用"))?;
        if st.buckets.len() >= MAX_TRACKED_KEYS {
            st.buckets.retain(|_, q| {
                q.back()
                    .is_some_and(|last| now.saturating_duration_since(*last) < Duration::from_secs(300))
            });
            if st.buckets.len() >= MAX_TRACKED_KEYS {
                st.buckets.clear();
            }
        }
        let full_key = format!("{scope}:{key}");
        let queue = st.buckets.entry(full_key).or_default();
        while queue
            .front()
            .is_some_and(|ts| now.saturating_duration_since(*ts) >= window)
        {
            queue.pop_front();
        }
        if queue.len() >= max_hits {
            return Err(error(
                StatusCode::TOO_MANY_REQUESTS,
                "请求过于频繁，请稍后再试",
            ));
        }
        queue.push_back(now);
        Ok(())
    }

    pub fn check_account_lockout(&self, account_key: &str) -> Result<()> {
        if !self.config.rate_limits_enabled {
            return Ok(());
        }
        let now = Instant::now();
        let norm = account_key.trim().to_ascii_lowercase();
        let mut st = self
            .state
            .lock()
            .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "限流服务暂不可用"))?;
        if let Some(entry) = st.failures.get_mut(&norm) {
            if let Some(until) = entry.locked_until {
                if now < until {
                    return Err(error(
                        StatusCode::TOO_MANY_REQUESTS,
                        "登录失败次数过多，请 5 分钟后再试",
                    ));
                }
                entry.locked_until = None;
                entry.attempts.clear();
            }
        }
        Ok(())
    }

    pub fn record_login_failure(&self, account_key: &str) {
        if !self.config.rate_limits_enabled {
            return;
        }
        let now = Instant::now();
        let norm = account_key.trim().to_ascii_lowercase();
        let Ok(mut st) = self.state.lock() else {
            return;
        };
        if st.failures.len() >= MAX_TRACKED_KEYS {
            st.failures.retain(|_, entry| {
                entry.locked_until.is_some_and(|u| now < u)
                    || entry
                        .attempts
                        .back()
                        .is_some_and(|last| now.saturating_duration_since(*last) < LOCKOUT_WINDOW)
            });
            if st.failures.len() >= MAX_TRACKED_KEYS {
                st.failures.clear();
            }
        }
        let entry = st.failures.entry(norm).or_insert_with(|| FailureEntry {
            attempts: VecDeque::new(),
            locked_until: None,
        });
        while entry
            .attempts
            .front()
            .is_some_and(|ts| now.saturating_duration_since(*ts) >= LOCKOUT_WINDOW)
        {
            entry.attempts.pop_front();
        }
        entry.attempts.push_back(now);
        if entry.attempts.len() >= LOCKOUT_THRESHOLD {
            entry.locked_until = Some(now + LOCKOUT_DURATION);
        }
    }

    pub fn clear_login_failure(&self, account_key: &str) {
        let norm = account_key.trim().to_ascii_lowercase();
        if let Ok(mut st) = self.state.lock() {
            st.failures.remove(&norm);
        }
    }

    /// Prevent a single IP from occupying multiple global KDF worker slots at once.
    pub fn acquire_ip_kdf_guard(&self, ip: &str) -> Result<IpKdfGuard> {
        if !self.config.rate_limits_enabled {
            return Ok(IpKdfGuard {
                state: None,
                ip: String::new(),
            });
        }
        let mut st = self
            .state
            .lock()
            .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "限流服务暂不可用"))?;
        if !st.active_kdf_ips.insert(ip.to_owned()) {
            return Err(error(
                StatusCode::TOO_MANY_REQUESTS,
                "登录处理中，请稍候片刻再试",
            ));
        }
        Ok(IpKdfGuard {
            state: Some(self.state.clone()),
            ip: ip.to_owned(),
        })
    }
}

pub struct IpKdfGuard {
    state: Option<Arc<Mutex<LimiterState>>>,
    ip: String,
}

impl Drop for IpKdfGuard {
    fn drop(&mut self) {
        if let Some(state) = &self.state
            && let Ok(mut st) = state.lock()
        {
            st.active_kdf_ips.remove(&self.ip);
        }
    }
}

pub async fn security_headers(req: Request<axum::body::Body>, next: Next) -> Response {
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    res
}

pub fn build_cors_layer(allowed_origins: &[String]) -> Option<tower_http::cors::CorsLayer> {
    if allowed_origins.is_empty() {
        return None;
    }
    let parsed: Vec<HeaderValue> = allowed_origins
        .iter()
        .filter_map(|origin| HeaderValue::from_str(origin).ok())
        .collect();
    if parsed.is_empty() {
        return None;
    }
    Some(
        tower_http::cors::CorsLayer::new()
            .allow_origin(parsed)
            .allow_methods([
                axum::http::Method::GET,
                axum::http::Method::POST,
                axum::http::Method::OPTIONS,
            ])
            .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
    )
}
