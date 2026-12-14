-- TopHandle Initial Database Schema & Atomic Payment RPC
-- Run this in your Supabase SQL Editor or via `supabase db push`.

CREATE EXTENSION IF NOT EXISTS pgcrypto;

-- 1. Users table: stores each X handle and cumulative USD paid (in cents)
CREATE TABLE IF NOT EXISTS public.users (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  username text NOT NULL UNIQUE,
  total_usd_cents bigint NOT NULL DEFAULT 0 CHECK (total_usd_cents >= 0),
  created_at timestamptz NOT NULL DEFAULT now(),
  CONSTRAINT users_username_lowercase CHECK (username = lower(username)),
  CONSTRAINT users_username_format CHECK (username ~ '^[a-z0-9_]{1,15}$')
);

-- 2. Payments table: immutable ledger of verified PayPal captures
CREATE TABLE IF NOT EXISTS public.payments (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  username text NOT NULL REFERENCES public.users(username) ON UPDATE CASCADE,
  paypal_capture_id text NOT NULL UNIQUE,
  paypal_order_id text,
  amount_usd_cents integer NOT NULL CHECK (amount_usd_cents >= 100),
  source text NOT NULL DEFAULT 'capture' CHECK (source IN ('capture', 'webhook')),
  created_at timestamptz NOT NULL DEFAULT now(),
  CONSTRAINT payments_username_lowercase CHECK (username = lower(username)),
  CONSTRAINT payments_username_format CHECK (username ~ '^[a-z0-9_]{1,15}$')
);

-- 3. Indexes for fast leaderboard ranking and user lookup
CREATE INDEX IF NOT EXISTS idx_users_leaderboard
  ON public.users (total_usd_cents DESC, created_at ASC);

CREATE INDEX IF NOT EXISTS idx_payments_username_created
  ON public.payments (username, created_at DESC);

-- 4. Ranked leaderboard view (ordered by total paid DESC, earlier join wins ties)
CREATE OR REPLACE VIEW public.leaderboard
WITH (security_invoker = true) AS
SELECT
  id,
  username,
  total_usd_cents,
  created_at,
  ROW_NUMBER() OVER (ORDER BY total_usd_cents DESC, created_at ASC)::integer AS rank
FROM public.users
WHERE total_usd_cents > 0;

-- 5. Atomic & idempotent payment recording function (service_role only)
CREATE OR REPLACE FUNCTION public.record_paypal_payment(
  p_username text,
  p_capture_id text,
  p_order_id text,
  p_amount_usd_cents integer,
  p_source text DEFAULT 'capture'
)
RETURNS jsonb
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
  v_username text;
  v_payment_id uuid;
  v_total_cents bigint;
  v_rank integer;
BEGIN
  v_username := lower(regexp_replace(trim(coalesce(p_username, '')), '^@+', ''));

  IF v_username !~ '^[a-z0-9_]{1,15}$' THEN
    RAISE EXCEPTION 'Invalid X username: %', p_username;
  END IF;

  IF coalesce(trim(p_capture_id), '') = '' THEN
    RAISE EXCEPTION 'paypal_capture_id is required';
  END IF;

  IF p_amount_usd_cents IS NULL OR p_amount_usd_cents < 100 THEN
    RAISE EXCEPTION 'Minimum payment is 100 cents ($1.00 USD)';
  END IF;

  IF p_source NOT IN ('capture', 'webhook') THEN
    RAISE EXCEPTION 'Invalid payment source: %', p_source;
  END IF;

  -- Ensure user row exists before inserting payment
  INSERT INTO public.users (username, total_usd_cents)
  VALUES (v_username, 0)
  ON CONFLICT (username) DO NOTHING;

  -- Idempotency gate: unique paypal_capture_id ensures a capture is never counted twice
  INSERT INTO public.payments (
    username,
    paypal_capture_id,
    paypal_order_id,
    amount_usd_cents,
    source
  )
  VALUES (
    v_username,
    trim(p_capture_id),
    nullif(trim(coalesce(p_order_id, '')), ''),
    p_amount_usd_cents,
    p_source
  )
  ON CONFLICT (paypal_capture_id) DO NOTHING
  RETURNING id INTO v_payment_id;

  -- Only increment total_usd_cents if this capture was newly inserted
  IF v_payment_id IS NOT NULL THEN
    UPDATE public.users
    SET total_usd_cents = total_usd_cents + p_amount_usd_cents
    WHERE username = v_username;
  END IF;

  SELECT total_usd_cents, rank
  INTO v_total_cents, v_rank
  FROM (
    SELECT
      username,
      total_usd_cents,
      ROW_NUMBER() OVER (ORDER BY total_usd_cents DESC, created_at ASC)::integer AS rank
    FROM public.users
    WHERE total_usd_cents > 0
  ) ranked
  WHERE ranked.username = v_username;

  RETURN jsonb_build_object(
    'already_recorded', v_payment_id IS NULL,
    'username', v_username,
    'total_usd_cents', coalesce(v_total_cents, 0),
    'rank', v_rank
  );
END;
$$;

REVOKE ALL ON FUNCTION public.record_paypal_payment(text, text, text, integer, text) FROM PUBLIC, anon, authenticated;
GRANT EXECUTE ON FUNCTION public.record_paypal_payment(text, text, text, integer, text) TO service_role;

-- 6. Row Level Security
ALTER TABLE public.users ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.payments ENABLE ROW LEVEL SECURITY;

DROP POLICY IF EXISTS "users_public_read" ON public.users;
CREATE POLICY "users_public_read"
  ON public.users
  FOR SELECT
  TO anon, authenticated
  USING (total_usd_cents > 0);

-- Payments remain accessible only to service_role (no public policy)

-- 7. Realtime configuration for live leaderboard & overtake toasts
ALTER TABLE public.users REPLICA IDENTITY FULL;

DO $$
BEGIN
  IF NOT EXISTS (
    SELECT 1
    FROM pg_publication_tables
    WHERE pubname = 'supabase_realtime'
      AND schemaname = 'public'
      AND tablename = 'users'
  ) THEN
    ALTER PUBLICATION supabase_realtime ADD TABLE public.users;
  END IF;
END
$$;
