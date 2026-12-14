# TopHandle (Rust / Axum)

A high-speed, zero-Node.js pay-to-rank public leaderboard for X (Twitter) usernames built with **Rust**, **Axum**, **Askama**, **Supabase (Postgres + Realtime)**, and **PayPal Checkout (Orders API v2)**.

## Features

- **Landing Page (`/`)**: Hero, live Top 10 leaderboard (Gold/Silver/Bronze for Top 3), and instant "Claim your spot" flow.
- **Pay Flow**: X username normalization (strips `@`, enforces 1–15 alphanumeric/underscore chars), USD amount input (min `$1.00`), live rank projection, and PayPal Checkout buttons.
- **Server-Verified PayPal Payments**:
  - `POST /api/paypal/create-order`: Creates a PayPal Order v2 in USD with `custom_id` set to the normalized handle.
  - `POST /api/paypal/capture-order`: Captures the approved order server-side and reads the verified USD amount and handle strictly from PayPal's capture response.
  - `POST /api/paypal/webhook`: Verifies PayPal webhook signatures (`PAYMENT.CAPTURE.COMPLETED`) via PayPal's `/v1/notifications/verify-webhook-signature` API.
  - **Idempotency**: Database-level unique constraint on `payments.paypal_capture_id` inside `public.record_paypal_payment` guarantees a payment is never counted twice, even when capture and webhook arrive concurrently.
- **Profile Pages (`/u/:username`)**: Shows current rank, total USD paid, exact amount needed to overtake the next rank, nearby standings, and a pre-filled "Pay to climb" checkout widget.
- **Realtime Updates & Overtake Toasts**: Subscribes to Supabase Realtime changes on `public.users` and triggers live overtake toast notifications across connected browsers.
- **Rate Limiting**: Thread-safe sliding-window per-IP rate limiting on all payment and webhook endpoints.

---

## 1. Environment Setup

Copy `.env.example` to `.env.local` (or `.env`; both are supported and gitignored):

```powershell
Copy-Item .env.example .env.local
```

> Note: Existing `NEXT_PUBLIC_SUPABASE_URL`, `NEXT_PUBLIC_SUPABASE_ANON_KEY`, and `NEXT_PUBLIC_PAYPAL_CLIENT_ID` keys are also automatically recognized as fallbacks.

---

## 2. Supabase Setup

1. Create a project in [Supabase](https://supabase.com/dashboard).
2. Open the **SQL Editor** and run [`supabase/migrations/001_init.sql`](supabase/migrations/001_init.sql).
   - Creates `public.users` and `public.payments` tables with constraints and indexes.
   - Creates `public.leaderboard` view and atomic `public.record_paypal_payment` RPC.
   - Configures Row Level Security (`users` publicly readable when `total_usd_cents > 0`; `payments` restricted to `service_role`).
   - Enables **Supabase Realtime** (`supabase_realtime` publication) on `public.users`.
3. Copy **Project URL**, **anon key**, and **service_role key** into `.env.local` or `.env`.

---

## 3. PayPal Setup (Sandbox + Webhook)

1. In the [PayPal Developer Dashboard](https://developer.paypal.com/dashboard/applications/sandbox), create or open a **Sandbox** app.
2. Copy **Client ID** and **Secret** into `.env.local` (`PAYPAL_ENV=sandbox`).
3. Add a webhook pointing to `https://<your-domain>/api/paypal/webhook` subscribed to **`Payment capture completed`** (`PAYMENT.CAPTURE.COMPLETED`), and save its **Webhook ID** as `PAYPAL_WEBHOOK_ID`.
4. For production, switch `PAYPAL_ENV=live` and use your Live app credentials and Live Webhook ID.

---

## 4. Run Commands

```bash
# Type-check & compile debug binary
cargo check

# Run in release mode (fastest, milliseconds per request)
cargo run --release

# Or build binary and run directly
cargo build --release
./target/release/tophandle
```

The server listens on `http://localhost:3000` by default (configurable via `PORT`).

---

## 5. Deploying to Fly.io

This repository includes [`Dockerfile`](Dockerfile), [`.dockerignore`](.dockerignore), and [`fly.toml`](fly.toml).

1. Install the [Fly CLI](https://fly.io/docs/flyctl/install/) and log in:
   ```powershell
   fly auth login
   ```
2. Create your Fly app (edit `app` in `fly.toml` if `tophandle` is taken, or let `fly launch` pick a unique name):
   ```powershell
   fly launch --no-deploy --copy-config
   ```
3. Set your secrets (keep `PAYPAL_ENV=sandbox` while testing, or `live` for production):
   ```powershell
   fly secrets set `
     SUPABASE_URL="https://your-project.supabase.co" `
     SUPABASE_ANON_KEY="your-anon-key" `
     SUPABASE_SERVICE_ROLE_KEY="your-service-role-key" `
     PAYPAL_ENV="live" `
     PAYPAL_CLIENT_ID="your-paypal-client-id" `
     PAYPAL_CLIENT_SECRET="your-paypal-client-secret" `
     PAYPAL_WEBHOOK_ID="your-paypal-webhook-id"
   ```
4. Deploy:
   ```powershell
   fly deploy
   ```
5. Point your PayPal webhook to `https://<your-app>.fly.dev/api/paypal/webhook` for `PAYMENT.CAPTURE.COMPLETED`.
