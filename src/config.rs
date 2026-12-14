use std::env;

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub supabase_url: String,
    pub supabase_anon_key: String,
    pub supabase_service_role_key: String,
    pub paypal_env: String,
    pub paypal_client_id: String,
    pub paypal_client_secret: String,
    pub paypal_webhook_id: String,
}

fn env_first(keys: &[&str]) -> String {
    for key in keys {
        if let Ok(val) = env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    String::new()
}

impl AppConfig {
    pub fn from_env() -> Self {
        let _ = dotenvy::from_filename(".env.local");
        let _ = dotenvy::dotenv();

        let host = env_first(&["HOST"]);
        let host = if host.is_empty() {
            "0.0.0.0".to_string()
        } else {
            host
        };

        let port = env_first(&["PORT"])
            .parse::<u16>()
            .unwrap_or(3000);

        let paypal_env = env_first(&["PAYPAL_ENV"]);
        let paypal_env = if paypal_env.is_empty() {
            "sandbox".to_string()
        } else {
            paypal_env.to_lowercase()
        };

        Self {
            host,
            port,
            supabase_url: env_first(&["SUPABASE_URL", "NEXT_PUBLIC_SUPABASE_URL"])
                .trim_end_matches('/')
                .to_string(),
            supabase_anon_key: env_first(&[
                "SUPABASE_ANON_KEY",
                "NEXT_PUBLIC_SUPABASE_ANON_KEY",
            ]),
            supabase_service_role_key: env_first(&["SUPABASE_SERVICE_ROLE_KEY"]),
            paypal_env,
            paypal_client_id: env_first(&[
                "PAYPAL_CLIENT_ID",
                "NEXT_PUBLIC_PAYPAL_CLIENT_ID",
            ]),
            paypal_client_secret: env_first(&["PAYPAL_CLIENT_SECRET"]),
            paypal_webhook_id: env_first(&["PAYPAL_WEBHOOK_ID"]),
        }
    }

    pub fn paypal_api_base(&self) -> &'static str {
        if self.paypal_env == "live" || self.paypal_env == "production" {
            "https://api-m.paypal.com"
        } else {
            "https://api-m.sandbox.paypal.com"
        }
    }

    pub fn has_supabase(&self) -> bool {
        !self.supabase_url.is_empty() && !self.supabase_anon_key.is_empty()
    }
}
