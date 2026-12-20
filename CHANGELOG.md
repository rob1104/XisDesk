# CHANGELOG.md

Todos los cambios notables de este proyecto se documentarán en este archivo siguiendo el formato [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y [Versionado Semántico](https://semver.org/lang/es/).

## [Unreleased]

### Added
- Clientes reales en `xisdesk-network`: `IdentityClient` (HTTP/TLS via `reqwest`), `SignalingClient` (WebSocket via `tokio-tungstenite`) y `RelayClient` (UDP blind relay).
- Prueba de integración real extremo a extremo `servers/signaling/tests/e2e_session.rs` (`Identity` + `Signaling` + `Relay` ciego UDP intercambiando payloads en ambas direcciones).
- Comando IPC `register_device_online` en `apps/desktop/src-tauri` y botón real **Registrar** en `frontend/src/pages/HomePage.vue`.
- Backends nativos Win32 (`#[cfg(windows)]` con `windows` 0.58) en `crates/platform-windows`: `win_input.rs` (`SendInput` real para mouse, rueda, teclado y atajos) y `win_capture.rs` (`EnumDisplayMonitors` + captura BGRA8 `BitBlt` inicial).
- Codificador JPEG en Rust puro (`crates/capture/src/jpeg_codec.rs`) ajustado a `<= 60 KB` para transmisión directa por `servers/relay` UDP sin dependencias C++.
- Bucle completo Host/Controlador en `apps/desktop/src-tauri/src/session_runner.rs` (captura + JPEG + `SendInput` en Host; recepción de frames + eventos de mouse/rueda/atajos en Controlador).
- Interfaz rediseñada estilo **AnyDesk + RustDesk** con identidad propia **XisDesk** (`MainLayout.vue` con barra superior compacta y diálogos de cuenta/servidor; `HomePage.vue` con barra de dirección remota, hero de puesto de trabajo, pestañas **Dispositivos** / **Favoritos** / **Sesiones recientes**, grupos, renombrado y vista cuadrícula/lista).
- Hashing seguro **Argon2id** (`hash_password` / `verify_password`) en `xisdesk-security`.
- Cuentas de usuario y dispositivos guardados con nombre personalizado y grupos en `servers/identity/src/accounts.rs` (`POST /v1/accounts/register`, `POST /v1/accounts/login`, `GET/PUT/DELETE /v1/accounts/me/devices`), persistidos en `xisdesk_accounts.json`.
- Contraseña de acceso desatendido (**Argon2id**) en `SecurityPage.vue` y verificación automática en el host Tauri 2 (`IncomingSession`).
- Sesión en vivo ampliada (`session_runner.rs`, `RemoteSessionPage.vue`, `FileTransferPage.vue`): selector de **múltiples monitores**, **calidad de conexión/FPS** en caliente, **relación de aspecto** (`Ajustar`, `1:1`, `Estirar`, `16:9`), **portapapeles de texto bidireccional** con toggle por sesión, y **transferencia de archivos** en chunks con progreso y verificación **SHA-256** (`Descargas/XisDesk`).
- Despliegue automatizado LAN para Ubuntu 24.04/26.04 (`infrastructure/compose/docker-compose.lan.yml` y `infrastructure/scripts/deploy-ubuntu.sh`), más persistencia de clave Ed25519 en `xisdesk-signaling` (`XISDESK_SIGNALING_KEYPAIR_FILE`) y permisos `/data` en `Dockerfile.server`.

## [0.8.0-phase8] — 2026-12-19

### Added
- `UpdateManifest` y `verify_update_manifest` (Ed25519 + SHA-256) en `xisdesk-security`.
- Workflow CI/CD `.github/workflows/ci.yml` (checks en Linux, build del frontend Vue 3/Quasar y check nativo en `windows-latest`).
- Guía de distribución Windows `docs/WINDOWS_DISTRIBUTION.md` (NSIS, servicio de privilegios mínimos, Authenticode y actualizaciones verificadas).
- Excepción `!.env.prod.example` en `.gitignore` para versionar la plantilla de entorno de producción.

## [0.7.0-phase7] — 2026-12-19

### Added
- `infrastructure/compose/docker-compose.prod.yml`: stack completo de producción (`caddy`, `postgres`, `redis`, `identity`, `signaling`, `relay`, `api`) con redes aisladas y healthchecks.
- `infrastructure/config/Caddyfile` con terminación **TLS 1.3** y cabeceras de seguridad HTTP.
- `infrastructure/config/.env.prod.example`.
- `infrastructure/monitoring/prometheus.yml`.
- `docs/DEPLOYMENT.md` con guía de despliegue, firewall y backups/restauración PostgreSQL.

## [0.6.0-phase6] — 2026-12-19

### Added
- Servidor `servers/api` (Axum + Tokio): matriz RBAC (`SuperAdmin`, `Admin`, `Technician`, `AuthorizedUser`), endpoints de libreta de dispositivos con filtros, políticas de acceso desatendido (con MFA para admins), revocación de dispositivos, cierre forzado de sesiones y log de auditoría.
- Migración PostgreSQL `servers/api/migrations/001_enterprise.sql`.

## [0.5.0-phase5] — 2026-12-19

### Added
- Crate `xisdesk-file-transfer`: mensajes en chunks (`Offer`, `ResumeRequest`, `Chunk`, `Cancel`, `Complete`), sanitización contra path traversal, `TransferReceiver` con validación SHA-256 y cálculo de progreso.
- Crate `xisdesk-clipboard`: `ClipboardContent` (texto/PNG), trait `ClipboardBackend`, `ClipboardSyncGuard` (opt-in por sesión, límite de tamaño y deduplicación SHA-256) y framing para `ChannelId::Clipboard`.
- Tipos `ChatMessage` y `SessionNotification` en `xisdesk-protocol`.
- `ReconnectPolicy` con backoff exponencial acotado en `xisdesk-session`.

## [0.4.0-phase4] — 2026-12-19

### Added
- Crate `xisdesk-capture`: traits `CaptureBackend`, `VideoEncoder`, `VideoDecoder`, `AdaptiveBitrateController` y framing binario para `ChannelId::Video`.
- Crate `xisdesk-input`: trait `InputBackend`, `InputEvent`, `SpecialCombo`, escalado de coordenadas y framing binario para `ChannelId::Input`.
- Crate `xisdesk-platform-windows`: aislamiento limpio de `WindowsDxgiCapture` y `WindowsSendInput` que reporta `UnsupportedPlatform` fuera de Windows para permitir builds/tests en Linux.
- Actualización de `frontend/src/pages/RemoteSessionPage.vue` con controles de sesión (monitor, calidad, FPS, escala, atajos especiales y pantalla completa).

## [0.3.0-phase3] — 2026-12-19

### Added
- Mensajes tipados `SignalingMessage`, `ControlMessage`, `PeerRole` y `CandidateInfo` en `crates/protocol/src/messages.rs`.
- Tickets efímeros firmados con Ed25519 (`SignedTicket`), `ReplayGuard` (ventana temporal + nonces únicos), `generate_nonce_hex` y helpers hex en `crates/security`.
- Servidor `servers/identity` (Axum + Tokio): `GET /health`, `POST /v1/devices/register`, `GET /v1/devices/{device_id}`, `POST /v1/tokens/issue` (challenge-response Ed25519 + anti-replay) y migración PostgreSQL `001_init.sql`.
- Servidor `servers/signaling` (Axum WebSocket): presencia en línea, `SessionRequest` → `IncomingSession` → `SessionAccept`/`SessionReject` → `SessionReady` con tickets efímeros de relay.
- Servidor `servers/relay` (Relay ciego UDP): verificación de tickets firmados, bloqueo de replay, cuotas por sesión y reenvío de datagramas opacos cifrados E2E.
- Infraestructura base: `infrastructure/compose/docker-compose.dev.yml` (PostgreSQL 16 + Redis 7 opcional) y `infrastructure/docker/Dockerfile.server` multi-stage.

## [0.2.0-phase2] — 2026-12-19

### Added
- Cargo Workspace raíz (`Cargo.toml`, `rustfmt.toml`, `clippy.toml`, `deny.toml`) con lints estrictos (`unsafe_code = "deny"`, `unwrap_used = "deny"`, `expect_used = "deny"`, `panic = "deny"`).
- 6 crates base con errores tipados (`thiserror`) y 13 pruebas unitarias pasando:
  - `xisdesk-core` (`BrandConfig`, `AppConfig`, `SystemInfo`, `CoreError`).
  - `xisdesk-protocol` (framing binario v1.0 de 12 bytes, `ChannelId`, encode/decode y validaciones).
  - `xisdesk-security` (`DeviceKeypair` Ed25519 y `sha256_hex` usando bibliotecas auditadas).
  - `xisdesk-network` (`TransportKind`, `NetworkCandidate`, `TransportConfig` con ALPN `xisdesk/1`).
  - `xisdesk-device` (`DeviceIdentity` aleatorio persistente de 9 dígitos sin hardware sensible y normalizador).
  - `xisdesk-session` (máquina de estados de sesión y validación de transiciones).
- Host de escritorio Tauri 2 en `apps/desktop/src-tauri` con comandos IPC reales (`get_brand_config`, `get_device_info`, `get_system_info`, `get_service_endpoints`, `validate_remote_id`).
- Frontend Vue 3 + TypeScript + Vite + Quasar 2 + Pinia + Vue Router en `frontend/` con branding centralizado `XisDesk`, tema claro/oscuro/sistema y las 9 pantallas principales navegables sin datos simulados.
- Plantilla de configuración por entorno en `infrastructure/config/.env.example`.

## [0.1.0-phase1] — 2026-12-19

### Added
- Auditoría completa del entorno de desarrollo Linux (`rustc 1.100.0`, `cargo 1.100.0`, `node v22.23.5`, `pnpm 12.21.0`, `Docker 29.10.0`).
- Base documental de la Fase 1:
  - `PROJECT_CONTEXT.md` (contexto maestro, ADRs, auditoría y estado).
  - `ARCHITECTURE.md` (arquitectura desacoplada, comparativa tecnológica, estructura de directorios y riesgos).
  - `docs/PROTOCOL.md` (especificación borrador v1.0 del protocolo binario sobre QUIC + plano de control).
  - `SECURITY.md` (modelo de amenazas, E2EE, Relay ciego, acceso desatendido, RBAC y auditoría).
  - `ROADMAP.md` (plan de 8 fases y definición del MVP).
  - `DEVELOPMENT.md` (requisitos, puertas de calidad y convenciones).
  - `CHANGELOG.md`.
