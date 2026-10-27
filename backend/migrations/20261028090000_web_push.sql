-- Abonnements Web Push : un par navigateur ou application installée.
-- L'adresse (endpoint) est fournie par le service push du navigateur ; les
-- clés p256dh et auth (base64url) servent au chiffrement des messages.
CREATE TABLE web_push_subscriptions (
    id              UUID PRIMARY KEY,
    user_id         UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    endpoint        TEXT NOT NULL UNIQUE,
    p256dh          TEXT NOT NULL,
    auth            TEXT NOT NULL,
    user_agent      TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_success_at TIMESTAMPTZ,
    last_error      TEXT,
    last_error_at   TIMESTAMPTZ
);
CREATE INDEX web_push_subscriptions_user_idx ON web_push_subscriptions (user_id);
