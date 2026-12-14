use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const MIN_PAYMENT_CENTS: i64 = 100;
pub const MAX_PAYMENT_CENTS: i64 = 10_000_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserRecord {
    pub id: String,
    pub username: String,
    pub total_usd_cents: i64,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RankedUser {
    pub id: String,
    pub username: String,
    pub initials: String,
    pub total_usd_cents: i64,
    pub created_at: String,
    pub rank: usize,
    pub total_formatted: String,
}

#[derive(Clone, Debug)]
pub struct ProfileStanding {
    pub user: Option<RankedUser>,
    pub above_user: Option<RankedUser>,
    pub below_user: Option<RankedUser>,
    pub gap_to_next_rank_cents: Option<i64>,
    pub recommended_pay_cents: i64,
}

pub fn normalize_username(input: &str) -> String {
    input
        .trim()
        .trim_start_matches('@')
        .to_ascii_lowercase()
}

pub fn is_valid_username(input: &str) -> bool {
    let clean = normalize_username(input);
    !clean.is_empty()
        && clean.len() <= 15
        && clean
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Parses a decimal USD string (e.g. "12.50" or "5") into integer cents without floats.
pub fn parse_usd_to_cents(input: &str) -> Option<i64> {
    let raw = input.trim();
    if raw.is_empty() {
        return None;
    }

    let mut parts = raw.split('.');
    let whole_str = parts.next()?;
    let frac_str = parts.next();
    if parts.next().is_some() {
        return None;
    }

    if whole_str.is_empty() || !whole_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let whole = whole_str.parse::<i64>().ok()?;
    let frac = match frac_str {
        None => 0_i64,
        Some(f) if f.is_empty() || f.len() > 2 || !f.bytes().all(|b| b.is_ascii_digit()) => {
            return None;
        }
        Some(f) if f.len() == 1 => f.parse::<i64>().ok()? * 10,
        Some(f) => f.parse::<i64>().ok()?,
    };

    whole.checked_mul(100)?.checked_add(frac)
}

pub fn format_cents_for_paypal(cents: i64) -> String {
    let whole = cents / 100;
    let rem = (cents % 100).abs();
    format!("{whole}.{rem:02}")
}

fn add_thousands_commas(whole: i64) -> String {
    let s = whole.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub fn format_usd_display(cents: i64, force_decimals: bool) -> String {
    let negative = cents < 0;
    let abs = cents.abs();
    let whole = abs / 100;
    let rem = abs % 100;
    let whole_fmt = add_thousands_commas(whole);
    let prefix = if negative { "-$" } else { "$" };

    if force_decimals || rem != 0 {
        format!("{prefix}{whole_fmt}.{rem:02}")
    } else {
        format!("{prefix}{whole_fmt}")
    }
}

fn parse_ts(ts: &str) -> i64 {
    DateTime::parse_from_rfc3339(ts)
        .map(|dt| dt.with_timezone(&Utc).timestamp_millis())
        .unwrap_or(0)
}

pub fn rank_users(records: Vec<UserRecord>) -> Vec<RankedUser> {
    let mut filtered: Vec<UserRecord> = records
        .into_iter()
        .filter(|u| u.total_usd_cents > 0)
        .collect();

    filtered.sort_by(|a, b| {
        b.total_usd_cents
            .cmp(&a.total_usd_cents)
            .then_with(|| parse_ts(&a.created_at).cmp(&parse_ts(&b.created_at)))
            .then_with(|| a.username.cmp(&b.username))
    });

    filtered
        .into_iter()
        .enumerate()
        .map(|(idx, u)| {
            let formatted = format_usd_display(u.total_usd_cents, false);
            let initials: String = u.username.chars().take(2).collect::<String>().to_uppercase();
            RankedUser {
                id: u.id,
                username: u.username,
                initials,
                total_usd_cents: u.total_usd_cents,
                created_at: u.created_at,
                rank: idx + 1,
                total_formatted: formatted,
            }
        })
        .collect()
}

pub fn compute_standing(ranked: &[RankedUser], raw_username: &str) -> ProfileStanding {
    let username = normalize_username(raw_username);
    let idx = ranked.iter().position(|u| u.username == username);

    match idx {
        None => ProfileStanding {
            user: None,
            above_user: ranked.last().cloned(),
            below_user: None,
            gap_to_next_rank_cents: None,
            recommended_pay_cents: MIN_PAYMENT_CENTS,
        },
        Some(i) => {
            let user = ranked[i].clone();
            let above_user = if i > 0 { Some(ranked[i - 1].clone()) } else { None };
            let below_user = if i + 1 < ranked.len() {
                Some(ranked[i + 1].clone())
            } else {
                None
            };

            let (gap, recommended) = if let Some(ref above) = above_user {
                let diff = above.total_usd_cents - user.total_usd_cents;
                let joined_earlier = parse_ts(&user.created_at) < parse_ts(&above.created_at);
                let exact = if joined_earlier {
                    diff.max(1)
                } else {
                    diff + 1
                };
                (Some(exact), exact.max(MIN_PAYMENT_CENTS))
            } else {
                (None, MIN_PAYMENT_CENTS)
            };

            ProfileStanding {
                user: Some(user),
                above_user,
                below_user,
                gap_to_next_rank_cents: gap,
                recommended_pay_cents: recommended,
            }
        }
    }
}
