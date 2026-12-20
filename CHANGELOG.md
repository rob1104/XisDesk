# CHANGELOG.md

Todos los cambios notables de este proyecto se documentarán en este archivo siguiendo el formato [Keep a Changelog](https://keepachangelog.com/es-ES/1.1.0/) y [Versionado Semántico](https://semver.org/lang/es/).

## [Unreleased]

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
