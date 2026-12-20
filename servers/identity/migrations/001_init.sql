-- Esquema inicial de PostgreSQL para el servidor de identidad de XisDesk.
-- En desarrollo local sin DB, `xisdesk-identity` usa `InMemoryDeviceStore`.

CREATE TABLE IF NOT EXISTS devices (
    internal_id      UUID PRIMARY KEY,
    device_id        CHAR(9) NOT NULL UNIQUE,
    display_name     TEXT NOT NULL,
    public_key_hex   CHAR(64) NOT NULL UNIQUE,
    os_name          TEXT NOT NULL,
    client_version   TEXT NOT NULL,
    revoked          BOOLEAN NOT NULL DEFAULT FALSE,
    registered_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_seen_at     TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_devices_device_id ON devices (device_id);
CREATE INDEX IF NOT EXISTS idx_devices_revoked ON devices (revoked);
