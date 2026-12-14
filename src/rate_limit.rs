use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

#[derive(Clone, Default)]
pub struct RateLimiter {
    buckets: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
}

#[derive(Clone, Debug)]
pub struct RateLimitResult {
    pub allowed: bool,
    pub limit: usize,
    pub remaining: usize,
    pub retry_after_secs: u64,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn check(&self, key: &str, limit: usize, window: Duration) -> RateLimitResult {
        let now = Instant::now();
        let mut map = self.buckets.lock().await;

        if map.len() > 5000 {
            map.retain(|_, q| {
                while let Some(&front) = q.front() {
                    if now.duration_since(front) >= window {
                        q.pop_front();
                    } else {
                        break;
                    }
                }
                !q.is_empty()
            });
        }

        let queue = map.entry(key.to_string()).or_default();
        while let Some(&front) = queue.front() {
            if now.duration_since(front) >= window {
                queue.pop_front();
            } else {
                break;
            }
        }

        if queue.len() >= limit {
            let retry_after_secs = queue
                .front()
                .map(|&oldest| {
                    let elapsed = now.duration_since(oldest);
                    window
                        .saturating_sub(elapsed)
                        .as_secs()
                        .max(1)
                })
                .unwrap_or(1);

            return RateLimitResult {
                allowed: false,
                limit,
                remaining: 0,
                retry_after_secs,
            };
        }

        queue.push_back(now);
        let remaining = limit.saturating_sub(queue.len());

        RateLimitResult {
            allowed: true,
            limit,
            remaining,
            retry_after_secs: 0,
        }
    }
}

pub fn extract_client_ip(headers: &HeaderMap, peer: SocketAddr) -> String {
    if let Some(forwarded) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
        if let Some(first) = forwarded.split(',').next().map(str::trim) {
            if !first.is_empty() {
                return first.to_string();
            }
        }
    }
    if let Some(real_ip) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
        let trimmed = real_ip.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    peer.ip().to_string()
}

pub fn apply_rate_limit_headers(headers: &mut HeaderMap, res: &RateLimitResult) {
    if let Ok(v) = HeaderValue::from_str(&res.limit.to_string()) {
        headers.insert("x-ratelimit-limit", v);
    }
    if let Ok(v) = HeaderValue::from_str(&res.remaining.to_string()) {
        headers.insert("x-ratelimit-remaining", v);
    }
    if !res.allowed {
        if let Ok(v) = HeaderValue::from_str(&res.retry_after_secs.to_string()) {
            headers.insert("retry-after", v);
        }
    }
}

pub fn rate_limited_response(res: &RateLimitResult) -> Response {
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "error": "Too many payment requests. Please wait a moment and try again."
        })),
    )
        .into_response();
    apply_rate_limit_headers(response.headers_mut(), res);
    response
}
