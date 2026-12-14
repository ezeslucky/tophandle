use crate::config::AppConfig;
use crate::domain::{rank_users, RankedUser, UserRecord};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Deserialize, Serialize)]
pub struct RecordPaymentResult {
    pub already_recorded: bool,
    pub username: String,
    pub total_usd_cents: i64,
    pub rank: i64,
}

pub async fn fetch_ranked_users(
    config: &AppConfig,
    http: &Client,
    limit: Option<usize>,
) -> Result<Vec<RankedUser>, String> {
    if !config.has_supabase() {
        return Ok(Vec::new());
    }

    let mut url = format!(
        "{}/rest/v1/users?select=id,username,total_usd_cents,created_at&total_usd_cents=gt.0&order=total_usd_cents.desc,created_at.asc",
        config.supabase_url
    );
    if let Some(l) = limit {
        url.push_str(&format!("&limit={l}"));
    }

    let res = http
        .get(&url)
        .header("apikey", &config.supabase_anon_key)
        .header("Authorization", format!("Bearer {}", config.supabase_anon_key))
        .send()
        .await
        .map_err(|e| format!("Supabase request failed: {e}"))?;

    if !res.status().is_success() {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        return Err(format!("Supabase query failed ({status}): {body}"));
    }

    let rows: Vec<UserRecord> = res
        .json()
        .await
        .map_err(|e| format!("Failed to parse Supabase users: {e}"))?;

    Ok(rank_users(rows))
}

pub async fn record_paypal_payment(
    config: &AppConfig,
    http: &Client,
    username: &str,
    capture_id: &str,
    order_id: &str,
    amount_usd_cents: i64,
    source: &str,
) -> Result<RecordPaymentResult, String> {
    if config.supabase_url.is_empty() || config.supabase_service_role_key.is_empty() {
        return Err("Missing SUPABASE_URL or SUPABASE_SERVICE_ROLE_KEY".to_string());
    }

    let url = format!(
        "{}/rest/v1/rpc/record_paypal_payment",
        config.supabase_url
    );

    let res = http
        .post(&url)
        .header("apikey", &config.supabase_service_role_key)
        .header(
            "Authorization",
            format!("Bearer {}", config.supabase_service_role_key),
        )
        .header("Content-Type", "application/json")
        .json(&json!({
            "p_username": username,
            "p_capture_id": capture_id,
            "p_order_id": order_id,
            "p_amount_usd_cents": amount_usd_cents,
            "p_source": source
        }))
        .send()
        .await
        .map_err(|e| format!("Supabase RPC request failed: {e}"))?;

    if !res.status().is_success() {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        return Err(format!("Database error recording payment ({status}): {body}"));
    }

    res.json::<RecordPaymentResult>()
        .await
        .map_err(|e| format!("Invalid RPC response: {e}"))
}
