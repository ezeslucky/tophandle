mod config;
mod domain;
mod paypal;
mod rate_limit;
mod routes;
mod supabase;

use crate::config::AppConfig;
use crate::paypal::PayPalClient;
use crate::rate_limit::RateLimiter;
use crate::routes::{
    api_leaderboard, api_paypal_capture_order, api_paypal_create_order, api_paypal_webhook,
    favicon_svg, health_check, home_page, profile_page, AppState,
};
use axum::routing::{get, post};
use axum::Router;
use reqwest::Client;
use std::net::SocketAddr;
use std::time::Duration;
use tower_http::compression::CompressionLayer;
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = AppConfig::from_env();
    let bind_addr = format!("{}:{}", config.host, config.port);

    let http = Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .expect("Failed to initialize HTTP client");

    let state = AppState {
        config: config.clone(),
        http,
        paypal: PayPalClient::new(),
        limiter: RateLimiter::new(),
    };

    let app = Router::new()
        .route("/", get(home_page))
        .route("/health", get(health_check))
        .route("/favicon.ico", get(favicon_svg))
        .route("/u/:username", get(profile_page))
        .route("/api/leaderboard", get(api_leaderboard))
        .route("/api/paypal/create-order", post(api_paypal_create_order))
        .route("/api/paypal/capture-order", post(api_paypal_capture_order))
        .route("/api/paypal/webhook", post(api_paypal_webhook))
        .nest_service("/static", ServeDir::new("static"))
        .layer(CompressionLayer::new())
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&bind_addr)
        .await
        .expect("Failed to bind TCP listener");

    tracing::info!(
        "TopHandle (Rust/Axum) listening on http://localhost:{} (paypal_env={}, supabase={})",
        config.port,
        config.paypal_env,
        if config.has_supabase() { "configured" } else { "missing" }
    );

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .expect("Server error");
}
