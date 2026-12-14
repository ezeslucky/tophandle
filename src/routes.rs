use crate::config::AppConfig;
use crate::domain::{
    compute_standing, format_usd_display, is_valid_username, normalize_username,
    parse_usd_to_cents, RankedUser, MAX_PAYMENT_CENTS, MIN_PAYMENT_CENTS,
};
use crate::paypal::PayPalClient;
use crate::rate_limit::{
    apply_rate_limit_headers, extract_client_ip, rate_limited_response, RateLimiter,
};
use crate::supabase::{fetch_ranked_users, record_paypal_payment};
use askama::Template;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::time::Duration;

#[derive(Clone)]
pub struct AppState {
    pub config: AppConfig,
    pub http: Client,
    pub paypal: PayPalClient,
    pub limiter: RateLimiter,
}

pub struct HtmlTemplate<T>(pub T);

impl<T: Template> IntoResponse for HtmlTemplate<T> {
    fn into_response(self) -> Response {
        match self.0.render() {
            Ok(html) => Html(html).into_response(),
            Err(err) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Template render error: {err}"),
            )
                .into_response(),
        }
    }
}

fn safe_json_for_script(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "[]".to_string())
        .replace("</", "<\\/")
}

#[derive(Template)]
#[template(path = "home.html")]
struct HomeTemplate {
    top_three: Vec<RankedUser>,
    rest_top_ten: Vec<RankedUser>,
    total_count: usize,
    top_username: String,
    total_pool_formatted: String,
    initial_users_json: String,
    supabase_url: String,
    supabase_anon_key: String,
    paypal_client_id: String,
}

#[derive(Template)]
#[template(path = "profile.html")]
struct ProfileTemplate {
    username: String,
    avatar_initials: String,
    rank: Option<usize>,
    rank_badge_class: String,
    total_formatted: String,
    metric_label: String,
    metric_value: String,
    above_username: String,
    above_rank: usize,
    above_total_formatted: String,
    has_above: bool,
    below_username: String,
    below_rank: usize,
    below_total_formatted: String,
    has_below: bool,
    exact_diff_formatted: String,
    show_min_note: bool,
    recommended_pay_input: String,
    quick_climb_label: String,
    initial_users_json: String,
    supabase_url: String,
    supabase_anon_key: String,
    paypal_client_id: String,
}

#[derive(Template)]
#[template(path = "invalid_handle.html")]
struct InvalidHandleTemplate {
    raw_username: String,
}

pub async fn health_check() -> Response {
    (StatusCode::OK, Json(json!({ "ok": true }))).into_response()
}

const FAVICON_SVG: &str = include_str!("../static/favicon.svg");

pub async fn favicon_svg() -> Response {
    (
        StatusCode::OK,
        [
            ("content-type", "image/svg+xml; charset=utf-8"),
            ("cache-control", "public, max-age=86400"),
        ],
        FAVICON_SVG,
    )
        .into_response()
}

pub async fn home_page(State(state): State<AppState>) -> impl IntoResponse {
    let users = fetch_ranked_users(&state.config, &state.http, None)
        .await
        .unwrap_or_default();

    let total_count = users.len();
    let total_pool_cents: i64 = users.iter().map(|u| u.total_usd_cents).sum();
    let top_username = users
        .first()
        .map(|u| format!("@{}", u.username))
        .unwrap_or_else(|| "Unclaimed".to_string());

    let top_three: Vec<RankedUser> = users.iter().filter(|u| u.rank <= 3).cloned().collect();
    let rest_top_ten: Vec<RankedUser> = users
        .iter()
        .filter(|u| u.rank > 3 && u.rank <= 10)
        .cloned()
        .collect();

    let template = HomeTemplate {
        top_three,
        rest_top_ten,
        total_count,
        top_username,
        total_pool_formatted: format_usd_display(total_pool_cents, false),
        initial_users_json: safe_json_for_script(&users),
        supabase_url: state.config.supabase_url.clone(),
        supabase_anon_key: state.config.supabase_anon_key.clone(),
        paypal_client_id: state.config.paypal_client_id.clone(),
    };

    HtmlTemplate(template)
}

pub async fn profile_page(
    State(state): State<AppState>,
    Path(raw_param): Path<String>,
) -> Response {
    let clean = normalize_username(&raw_param);
    if !is_valid_username(&clean) {
        return (
            StatusCode::BAD_REQUEST,
            HtmlTemplate(InvalidHandleTemplate {
                raw_username: raw_param,
            }),
        )
            .into_response();
    }

    let users = fetch_ranked_users(&state.config, &state.http, None)
        .await
        .unwrap_or_default();

    let standing = compute_standing(&users, &clean);
    let rank = standing.user.as_ref().map(|u| u.rank);
    let total_formatted = standing
        .user
        .as_ref()
        .map(|u| u.total_formatted.clone())
        .unwrap_or_else(|| "$0".to_string());

    let rank_badge_class = match rank {
        Some(1) => "badge-gold".to_string(),
        Some(2) => "badge-silver".to_string(),
        Some(3) => "badge-bronze".to_string(),
        _ => "badge-default".to_string(),
    };

    let (metric_label, metric_value) = match (&standing.user, &standing.below_user, standing.gap_to_next_rank_cents) {
        (Some(u), Some(below), _) if u.rank == 1 => (
            "Lead over #2".to_string(),
            format!(
                "+{}",
                format_usd_display(u.total_usd_cents - below.total_usd_cents, false)
            ),
        ),
        (Some(u), None, _) if u.rank == 1 => ("Lead over #2".to_string(), "Leading".to_string()),
        (Some(u), _, Some(_)) => (
            format!("Needed for #{}", u.rank - 1),
            format_usd_display(
                standing.recommended_pay_cents,
                standing.recommended_pay_cents % 100 != 0,
            ),
        ),
        _ => ("Minimum to rank".to_string(), "$1".to_string()),
    };

    let exact_diff_formatted = standing
        .gap_to_next_rank_cents
        .map(|g| format_usd_display(g, g % 100 != 0))
        .unwrap_or_default();

    let show_min_note = standing
        .gap_to_next_rank_cents
        .map(|g| g < MIN_PAYMENT_CENTS)
        .unwrap_or(false);

    let recommended_pay_input = if standing.recommended_pay_cents % 100 == 0 {
        (standing.recommended_pay_cents / 100).to_string()
    } else {
        format!(
            "{}.{:02}",
            standing.recommended_pay_cents / 100,
            standing.recommended_pay_cents % 100
        )
    };

    let quick_climb_label = match (&standing.user, &standing.above_user) {
        (Some(_), Some(above)) => format!(
            "Overtake #{}: {}",
            above.rank,
            format_usd_display(
                standing.recommended_pay_cents,
                standing.recommended_pay_cents % 100 != 0
            )
        ),
        _ => String::new(),
    };

    let avatar_initials: String = clean.chars().take(2).collect::<String>().to_uppercase();

    let (has_above, above_username, above_rank, above_total_formatted) = match standing.above_user {
        Some(ref a) if standing.user.is_some() => (
            true,
            a.username.clone(),
            a.rank,
            a.total_formatted.clone(),
        ),
        _ => (false, String::new(), 0, String::new()),
    };

    let (has_below, below_username, below_rank, below_total_formatted) = match standing.below_user {
        Some(ref b) => (true, b.username.clone(), b.rank, b.total_formatted.clone()),
        None => (false, String::new(), 0, String::new()),
    };

    HtmlTemplate(ProfileTemplate {
        username: clean,
        avatar_initials,
        rank,
        rank_badge_class,
        total_formatted,
        metric_label,
        metric_value,
        above_username,
        above_rank,
        above_total_formatted,
        has_above,
        below_username,
        below_rank,
        below_total_formatted,
        has_below,
        exact_diff_formatted,
        show_min_note,
        recommended_pay_input,
        quick_climb_label,
        initial_users_json: safe_json_for_script(&users),
        supabase_url: state.config.supabase_url.clone(),
        supabase_anon_key: state.config.supabase_anon_key.clone(),
        paypal_client_id: state.config.paypal_client_id.clone(),
    })
    .into_response()
}

#[derive(Deserialize)]
pub struct LeaderboardQuery {
    limit: Option<usize>,
}

pub async fn api_leaderboard(
    State(state): State<AppState>,
    Query(query): Query<LeaderboardQuery>,
) -> Response {
    let limit = query.limit.map(|l| l.clamp(1, 500));
    let users = fetch_ranked_users(&state.config, &state.http, limit)
        .await
        .unwrap_or_default();

    let mut res = (StatusCode::OK, Json(json!({ "users": users }))).into_response();
    res.headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-store"));
    res
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateOrderPayload {
    username: String,
    amount_usd: Value,
}

pub async fn api_paypal_create_order(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(payload): Json<CreateOrderPayload>,
) -> Response {
    let ip = extract_client_ip(&headers, peer);
    let rate = state
        .limiter
        .check(&format!("create:{ip}"), 15, Duration::from_secs(60))
        .await;
    if !rate.allowed {
        return rate_limited_response(&rate);
    }

    let username = normalize_username(&payload.username);
    if !is_valid_username(&username) {
        let mut res = (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "Enter a valid X username (1-15 characters: letters, numbers, underscores)"
            })),
        )
            .into_response();
        apply_rate_limit_headers(res.headers_mut(), &rate);
        return res;
    }

    let amount_str = match &payload.amount_usd {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };

    let amount_cents = match parse_usd_to_cents(&amount_str) {
        Some(c) if (MIN_PAYMENT_CENTS..=MAX_PAYMENT_CENTS).contains(&c) => c,
        _ => {
            let mut res = (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": "Amount must be between $1.00 and $100,000.00 USD"
                })),
            )
                .into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            return res;
        }
    };

    match state
        .paypal
        .create_order(&state.config, &state.http, &username, amount_cents)
        .await
    {
        Ok(order_id) => {
            let mut res = (
                StatusCode::OK,
                Json(json!({
                    "orderId": order_id,
                    "username": username,
                    "amountUsdCents": amount_cents
                })),
            )
                .into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            res
        }
        Err(err) => {
            let mut res = (StatusCode::BAD_GATEWAY, Json(json!({ "error": err }))).into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            res
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureOrderPayload {
    order_id: String,
}

fn is_valid_order_id(order_id: &str) -> bool {
    let trimmed = order_id.trim();
    (5..=64).contains(&trimmed.len())
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub async fn api_paypal_capture_order(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(payload): Json<CaptureOrderPayload>,
) -> Response {
    let ip = extract_client_ip(&headers, peer);
    let rate = state
        .limiter
        .check(&format!("capture:{ip}"), 15, Duration::from_secs(60))
        .await;
    if !rate.allowed {
        return rate_limited_response(&rate);
    }

    let order_id = payload.order_id.trim();
    if !is_valid_order_id(order_id) {
        let mut res = (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Valid PayPal orderId is required" })),
        )
            .into_response();
        apply_rate_limit_headers(res.headers_mut(), &rate);
        return res;
    }

    let verified = match state
        .paypal
        .capture_order(&state.config, &state.http, order_id)
        .await
    {
        Ok(v) => v,
        Err(err) => {
            let mut res =
                (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": err }))).into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            return res;
        }
    };

    match record_paypal_payment(
        &state.config,
        &state.http,
        &verified.username,
        &verified.capture_id,
        &verified.order_id,
        verified.amount_usd_cents,
        "capture",
    )
    .await
    {
        Ok(recorded) => {
            let mut res = (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "username": recorded.username,
                    "captureId": verified.capture_id,
                    "amountUsdCents": verified.amount_usd_cents,
                    "totalUsdCents": recorded.total_usd_cents,
                    "rank": recorded.rank,
                    "alreadyRecorded": recorded.already_recorded
                })),
            )
                .into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            res
        }
        Err(err) => {
            let mut res =
                (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": err }))).into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            res
        }
    }
}

#[derive(Deserialize)]
struct WebhookEvent {
    event_type: Option<String>,
    resource: Option<WebhookResource>,
}

#[derive(Deserialize)]
struct WebhookResource {
    id: Option<String>,
    status: Option<String>,
    custom_id: Option<String>,
    amount: Option<WebhookAmount>,
    supplementary_data: Option<WebhookSupplementary>,
}

#[derive(Deserialize)]
struct WebhookAmount {
    currency_code: Option<String>,
    value: Option<String>,
}

#[derive(Deserialize)]
struct WebhookSupplementary {
    related_ids: Option<WebhookRelatedIds>,
}

#[derive(Deserialize)]
struct WebhookRelatedIds {
    order_id: Option<String>,
}

pub async fn api_paypal_webhook(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    raw_body: String,
) -> Response {
    let ip = extract_client_ip(&headers, peer);
    let rate = state
        .limiter
        .check(&format!("webhook:{ip}"), 60, Duration::from_secs(60))
        .await;
    if !rate.allowed {
        return rate_limited_response(&rate);
    }

    if raw_body.trim().is_empty() {
        let mut res = (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Empty webhook body" })),
        )
            .into_response();
        apply_rate_limit_headers(res.headers_mut(), &rate);
        return res;
    }

    let verified = match state
        .paypal
        .verify_webhook_signature(&state.config, &state.http, &headers, &raw_body)
        .await
    {
        Ok(v) => v,
        Err(err) => {
            let mut res =
                (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": err }))).into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            return res;
        }
    };

    if !verified {
        let mut res = (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid PayPal webhook signature" })),
        )
            .into_response();
        apply_rate_limit_headers(res.headers_mut(), &rate);
        return res;
    }

    let event: WebhookEvent = match serde_json::from_str(&raw_body) {
        Ok(e) => e,
        Err(_) => {
            let mut res = (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Malformed JSON event" })),
            )
                .into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            return res;
        }
    };

    let event_type = event.event_type.as_deref().unwrap_or("unknown");
    if event_type != "PAYMENT.CAPTURE.COMPLETED" {
        let mut res = (
            StatusCode::OK,
            Json(json!({ "received": true, "ignored": event_type })),
        )
            .into_response();
        apply_rate_limit_headers(res.headers_mut(), &rate);
        return res;
    }

    let Some(resource) = event.resource else {
        let mut res = (
            StatusCode::OK,
            Json(json!({ "received": true, "ignored": "missing_resource" })),
        )
            .into_response();
        apply_rate_limit_headers(res.headers_mut(), &rate);
        return res;
    };

    let capture_id = resource.id.as_deref().unwrap_or("");
    if capture_id.is_empty() || resource.status.as_deref() != Some("COMPLETED") {
        let mut res = (
            StatusCode::OK,
            Json(json!({ "received": true, "ignored": "incomplete_capture" })),
        )
            .into_response();
        apply_rate_limit_headers(res.headers_mut(), &rate);
        return res;
    }

    let amount = resource.amount.as_ref();
    if amount.and_then(|a| a.currency_code.as_deref()) != Some("USD") {
        let mut res = (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "error": "Unsupported currency" })),
        )
            .into_response();
        apply_rate_limit_headers(res.headers_mut(), &rate);
        return res;
    }

    let amount_usd_cents = match amount
        .and_then(|a| a.value.as_deref())
        .and_then(parse_usd_to_cents)
    {
        Some(c) if c >= MIN_PAYMENT_CENTS => c,
        _ => {
            let mut res = (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "error": "Invalid capture amount" })),
            )
                .into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            return res;
        }
    };

    let order_id = resource
        .supplementary_data
        .as_ref()
        .and_then(|s| s.related_ids.as_ref())
        .and_then(|r| r.order_id.as_deref())
        .unwrap_or("")
        .to_string();

    let mut username = resource
        .custom_id
        .as_deref()
        .map(normalize_username)
        .unwrap_or_default();

    if !is_valid_username(&username) && !order_id.is_empty() {
        if let Some(from_order) = state
            .paypal
            .get_order_custom_id(&state.config, &state.http, &order_id)
            .await
        {
            username = from_order;
        }
    }

    if !is_valid_username(&username) {
        let mut res = (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "error": "Unable to resolve valid username for capture" })),
        )
            .into_response();
        apply_rate_limit_headers(res.headers_mut(), &rate);
        return res;
    }

    match record_paypal_payment(
        &state.config,
        &state.http,
        &username,
        capture_id,
        &order_id,
        amount_usd_cents,
        "webhook",
    )
    .await
    {
        Ok(result) => {
            let mut res = (
                StatusCode::OK,
                Json(json!({ "received": true, "result": result })),
            )
                .into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            res
        }
        Err(err) => {
            let mut res =
                (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": err }))).into_response();
            apply_rate_limit_headers(res.headers_mut(), &rate);
            res
        }
    }
}
