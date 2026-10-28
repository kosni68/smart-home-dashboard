-- Double authentification par code à usage unique (TOTP, RFC 6238).
-- Le secret est chiffré dans la table secrets (clé « totp:<id utilisateur> ») ;
-- le dernier pas de temps accepté empêche de rejouer un même code.
ALTER TABLE users
    ADD COLUMN totp_enabled BOOLEAN NOT NULL DEFAULT false,
    ADD COLUMN totp_last_step BIGINT;

-- Codes de secours à usage unique : seul leur condensat SHA-256 est stocké.
CREATE TABLE recovery_codes (
    id        BIGSERIAL PRIMARY KEY,
    user_id   UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    code_hash TEXT NOT NULL,
    used_at   TIMESTAMPTZ
);
CREATE INDEX recovery_codes_user_idx ON recovery_codes (user_id);
