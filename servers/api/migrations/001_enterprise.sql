-- Esquema empresarial PostgreSQL para `servers/api` de XisDesk.

CREATE TABLE IF NOT EXISTS users (
    id              UUID PRIMARY KEY,
    email           TEXT NOT NULL UNIQUE,
    display_name    TEXT NOT NULL,
    role            TEXT NOT NULL CHECK (role IN ('super_admin', 'admin', 'technician', 'authorized_user')),
    mfa_enabled     BOOLEAN NOT NULL DEFAULT FALSE,
    active          BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS device_groups (
    id              UUID PRIMARY KEY,
    name            TEXT NOT NULL UNIQUE,
    department      TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS managed_devices (
    device_id               CHAR(9) PRIMARY KEY,
    name                    TEXT NOT NULL,
    responsible_user        TEXT NOT NULL,
    department              TEXT NOT NULL,
    group_name              TEXT NOT NULL,
    os_name                 TEXT NOT NULL,
    client_version          TEXT NOT NULL,
    tags                    TEXT[] NOT NULL DEFAULT '{}',
    description             TEXT NOT NULL DEFAULT '',
    unattended_authorized   BOOLEAN NOT NULL DEFAULT FALSE,
    revoked                 BOOLEAN NOT NULL DEFAULT FALSE,
    last_seen_at            TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS unattended_policies (
    device_id               CHAR(9) PRIMARY KEY REFERENCES managed_devices (device_id) ON DELETE CASCADE,
    enabled                 BOOLEAN NOT NULL DEFAULT FALSE,
    require_mfa_for_admins  BOOLEAN NOT NULL DEFAULT TRUE,
    authorized_roles        TEXT[] NOT NULL DEFAULT '{}',
    updated_by              TEXT NOT NULL,
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS audit_events (
    id                  UUID PRIMARY KEY,
    actor_user          TEXT NOT NULL,
    actor_role          TEXT NOT NULL,
    target_device_id    CHAR(9),
    action              TEXT NOT NULL,
    details             JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_audit_events_created_at ON audit_events (created_at DESC);
CREATE INDEX IF NOT EXISTS idx_audit_events_target_device ON audit_events (target_device_id);
