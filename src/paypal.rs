use crate::config::AppConfig;
use crate::domain::{
    format_cents_for_paypal, is_valid_username, normalize_username,
    parse_usd_to_cents, MIN_PAYMENT_CENTS,
};
use axum::http::HeaderMap;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

#[derive(Clone)]
struct CachedToken {
    access_token: String,
    expires_at: Instant,
}

#[derive(Clone, Default)]
pub struct PayPalClient {
    token_cache: Arc<RwLock<Option<CachedToken>>>,
}

#[derive(Debug, Deserialize)]
struct OAuthResponse {
    access_token: String,
    expires_in: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct CreateOrderResponse {
    id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PayPalAmount {
    currency_code: Option<String>,
    value: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PayPalCaptureNode {
    id: Option<String>,
    status: Option<String>,
    custom_id: Option<String>,
    amount: Option<PayPalAmount>,
}

#[derive(Debug, Deserialize)]
struct PayPalPayments {
    captures: Option<Vec<PayPalCaptureNode>>,
}

#[derive(Debug, Deserialize)]
struct PayPalPurchaseUnit {
    custom_id: Option<String>,
    payments: Option<PayPalPayments>,
}

#[derive(Debug, Deserialize)]
struct PayPalOrderResponse {
    id: Option<String>,
    status: Option<String>,
    purchase_units: Option<Vec<PayPalPurchaseUnit>>,
}

#[derive(Debug, Deserialize)]
struct VerifyWebhookResponse {
    verification_status: Option<String>,
}

#[derive(Debug)]
pub struct VerifiedCapture {
    pub order_id: String,
    pub capture_id: String,
    pub username: String,
    pub amount_usd_cents: i64,
}

impl PayPalClient {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn get_access_token(
        &self,
        config: &AppConfig,
        http: &Client,
    ) -> Result<String, String> {
        {
            let guard = self.token_cache.read().await;
            if let Some(ref cached) = *guard {
                if cached.expires_at > Instant::now() + Duration::from_secs(60) {
                    return Ok(cached.access_token.clone());
                }
            }
        }

        if config.paypal_client_id.is_empty() || config.paypal_client_secret.is_empty() {
            return Err("Missing PAYPAL_CLIENT_ID or PAYPAL_CLIENT_SECRET".to_string());
        }

        let creds = format!("{}:{}", config.paypal_client_id, config.paypal_client_secret);
        let auth = BASE64.encode(creds.as_bytes());
        let url = format!("{}/v1/oauth2/token", config.paypal_api_base());

        let res = http
            .post(&url)
            .header("Authorization", format!("Basic {auth}"))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body("grant_type=client_credentials")
            .send()
            .await
            .map_err(|e| format!("PayPal OAuth request failed: {e}"))?;

        if !res.status().is_success() {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            return Err(format!("PayPal OAuth failed ({status}): {text}"));
        }

        let parsed: OAuthResponse = res
            .json()
            .await
            .map_err(|e| format!("Failed to parse PayPal OAuth response: {e}"))?;

        let ttl_secs = parsed.expires_in.unwrap_or(3600).saturating_sub(60).max(60);
        let token = parsed.access_token;

        let mut guard = self.token_cache.write().await;
        *guard = Some(CachedToken {
            access_token: token.clone(),
            expires_at: Instant::now() + Duration::from_secs(ttl_secs),
        });

        Ok(token)
    }

    pub async fn create_order(
        &self,
        config: &AppConfig,
        http: &Client,
        raw_username: &str,
        amount_usd_cents: i64,
    ) -> Result<String, String> {
        let username = normalize_username(raw_username);
        if !is_valid_username(&username) {
            return Err("Invalid X username".to_string());
        }

        let token = self.get_access_token(config, http).await?;
        let value = format_cents_for_paypal(amount_usd_cents);
        let url = format!("{}/v2/checkout/orders", config.paypal_api_base());

        let res = http
            .post(&url)
            .bearer_auth(token)
            .header("Content-Type", "application/json")
            .json(&json!({
                "intent": "CAPTURE",
                "purchase_units": [
                    {
                        "reference_id": format!("tophandle_{username}"),
                        "custom_id": username,
                        "description": format!("TopHandle rank boost for @{username}"),
                        "amount": {
                            "currency_code": "USD",
                            "value": value
                        }
                    }
                ],
                "application_context": {
                    "brand_name": "TopHandle",
                    "shipping_preference": "NO_SHIPPING",
                    "user_action": "PAY_NOW"
                }
            }))
            .send()
            .await
            .map_err(|e| format!("PayPal create order request failed: {e}"))?;

        if !res.status().is_success() {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            return Err(format!("PayPal create order failed ({status}): {text}"));
        }

        let order: CreateOrderResponse = res
            .json()
            .await
            .map_err(|e| format!("Invalid PayPal create order response: {e}"))?;

        order
            .id
            .ok_or_else(|| "PayPal did not return an order ID".to_string())
    }

    pub async fn capture_order(
        &self,
        config: &AppConfig,
        http: &Client,
        order_id: &str,
    ) -> Result<VerifiedCapture, String> {
        let token = self.get_access_token(config, http).await?;
        let url = format!(
            "{}/v2/checkout/orders/{}/capture",
            config.paypal_api_base(),
            order_id
        );

        let res = http
            .post(&url)
            .bearer_auth(token)
            .header("Content-Type", "application/json")
            .send()
            .await
            .map_err(|e| format!("PayPal capture request failed: {e}"))?;

        if !res.status().is_success() {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            return Err(format!("PayPal capture failed ({status}): {text}"));
        }

        let data: PayPalOrderResponse = res
            .json()
            .await
            .map_err(|e| format!("Invalid PayPal capture response: {e}"))?;

        let unit = data
            .purchase_units
            .as_ref()
            .and_then(|u| u.first());
        let capture = unit
            .and_then(|u| u.payments.as_ref())
            .and_then(|p| p.captures.as_ref())
            .and_then(|c| c.first());

        let order_status = data.status.as_deref().unwrap_or("unknown");
        let capture_status = capture.and_then(|c| c.status.as_deref()).unwrap_or("unknown");
        if order_status != "COMPLETED" || capture_status != "COMPLETED" {
            return Err(format!(
                "Payment not completed (order={order_status}, capture={capture_status})"
            ));
        }

        let capture = capture.ok_or_else(|| "Missing capture node".to_string())?;
        let capture_id = capture
            .id
            .clone()
            .ok_or_else(|| "Missing capture ID in PayPal response".to_string())?;

        let amount = capture
            .amount
            .as_ref()
            .ok_or_else(|| "Missing amount in PayPal capture".to_string())?;

        if amount.currency_code.as_deref() != Some("USD") {
            return Err("PayPal capture must be in USD".to_string());
        }

        let amount_str = amount
            .value
            .as_deref()
            .ok_or_else(|| "Missing capture amount value".to_string())?;
        let amount_usd_cents = parse_usd_to_cents(amount_str)
            .filter(|&c| c >= MIN_PAYMENT_CENTS)
            .ok_or_else(|| "Verified capture amount is below $1.00 USD".to_string())?;

        let raw_username = capture
            .custom_id
            .as_deref()
            .or_else(|| unit.and_then(|u| u.custom_id.as_deref()))
            .unwrap_or("");
        let username = normalize_username(raw_username);
        if !is_valid_username(&username) {
            return Err("Missing or invalid username on verified PayPal order".to_string());
        }

        Ok(VerifiedCapture {
            order_id: data.id.unwrap_or_else(|| order_id.to_string()),
            capture_id,
            username,
            amount_usd_cents,
        })
    }

    pub async fn get_order_custom_id(
        &self,
        config: &AppConfig,
        http: &Client,
        order_id: &str,
    ) -> Option<String> {
        let token = self.get_access_token(config, http).await.ok()?;
        let url = format!("{}/v2/checkout/orders/{}", config.paypal_api_base(), order_id);

        let res = http
            .get(&url)
            .bearer_auth(token)
            .header("Content-Type", "application/json")
            .send()
            .await
            .ok()?;

        if !res.status().is_success() {
            return None;
        }

        let data: PayPalOrderResponse = res.json().await.ok()?;
        let raw = data
            .purchase_units?
            .into_iter()
            .next()?
            .custom_id?;
        let clean = normalize_username(&raw);
        if is_valid_username(&clean) {
            Some(clean)
        } else {
            None
        }
    }

    pub async fn verify_webhook_signature(
        &self,
        config: &AppConfig,
        http: &Client,
        headers: &HeaderMap,
        raw_body: &str,
    ) -> Result<bool, String> {
        if config.paypal_webhook_id.is_empty() {
            return Err("Missing PAYPAL_WEBHOOK_ID".to_string());
        }

        let header_str = |name: &str| -> Option<String> {
            headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
        };

        let (Some(tx_id), Some(tx_time), Some(cert_url), Some(auth_algo), Some(tx_sig)) = (
            header_str("paypal-transmission-id"),
            header_str("paypal-transmission-time"),
            header_str("paypal-cert-url"),
            header_str("paypal-auth-algo"),
            header_str("paypal-transmission-sig"),
        ) else {
            return Ok(false);
        };

        let webhook_event: Value = match serde_json::from_str(raw_body) {
            Ok(v) => v,
            Err(_) => return Ok(false),
        };

        let token = self.get_access_token(config, http).await?;
        let url = format!(
            "{}/v1/notifications/verify-webhook-signature",
            config.paypal_api_base()
        );

        let res = http
            .post(&url)
            .bearer_auth(token)
            .header("Content-Type", "application/json")
            .json(&json!({
                "auth_algo": auth_algo,
                "cert_url": cert_url,
                "transmission_id": tx_id,
                "transmission_sig": tx_sig,
                "transmission_time": tx_time,
                "webhook_id": config.paypal_webhook_id,
                "webhook_event": webhook_event
            }))
            .send()
            .await
            .map_err(|e| format!("PayPal webhook verify request failed: {e}"))?;

        if !res.status().is_success() {
            return Ok(false);
        }

        let parsed: VerifyWebhookResponse = match res.json().await {
            Ok(v) => v,
            Err(_) => return Ok(false),
        };

        Ok(parsed.verification_status.as_deref() == Some("SUCCESS"))
    }
}
