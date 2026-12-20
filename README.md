<p align="center">
  <img src="./frontend/src/assets/xislogo.png" alt="XisDesk Logo" width="128" />
</p>

# XisDesk

Plataforma empresarial de acceso y asistencia remota enfocada en Windows 10/11 (x64) con infraestructura privada sobre Linux.

Construida principalmente en **Rust**, **Tauri 2**, **Vue 3**, **TypeScript**, **Quasar 2**, **QUIC (`quinn`)**, **TLS 1.3** y **Axum + PostgreSQL**.

> **Estado actual:** **Fases 1 a 8 (base arquitectónica, crates Rust, backend modular, frontend Vue 3/Quasar, Docker prod, CI/CD y distribución Windows) completadas.**

## Documentación principal

- [PROJECT_CONTEXT.md](./PROJECT_CONTEXT.md) — contexto maestro, decisiones arquitectónicas (ADRs) y estado actual.
- [ARCHITECTURE.md](./ARCHITECTURE.md) — arquitectura desacoplada, comparativa tecnológica, estructura de directorios y riesgos.
- [docs/PROTOCOL.md](./docs/PROTOCOL.md) — especificación borrador v1.0 del protocolo binario sobre QUIC y plano de control.
- [SECURITY.md](./SECURITY.md) — modelo de amenazas, E2EE, Relay ciego, acceso desatendido, RBAC y auditoría.
- [ROADMAP.md](./ROADMAP.md) — hoja de ruta de 8 fases y definición del MVP.
- [DEVELOPMENT.md](./DEVELOPMENT.md) — requisitos del entorno, puertas de calidad y convenciones.
- [CHANGELOG.md](./CHANGELOG.md) — historial de cambios.

## Arquitectura resumida

- **Plano de control:** HTTPS / WSS (TLS 1.3) para autenticación, MFA, presencia, RBAC y señalización P2P.
- **Plano de datos E2E:** QUIC (`quinn`) + TLS 1.3 sobre UDP con conexión directa P2P y fallback a **Relay ciego**.
- **Cliente de escritorio:** Rust + Tauri 2 + Vue 3 + Quasar 2 (Windows 10/11 x64).
- **Servidores:** Axum + Tokio + PostgreSQL (+ Redis opcional) en Docker / Linux.
