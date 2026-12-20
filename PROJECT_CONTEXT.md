# PROJECT_CONTEXT.md — Contexto Maestro del Proyecto

> **Estado del proyecto:** FASE 7 — Infraestructura de producción (completada).
> **Última actualización:** 2026-12-19

## 1. Resumen Ejecutivo

Plataforma empresarial privada de acceso y asistencia remota inspirada funcionalmente en AnyDesk, con identidad visual, arquitectura y código propios. Orientada exclusivamente a operaciones internas de soporte técnico y administración de equipos Windows 10/11 (x64) desde una infraestructura privada en servidores Linux.

**Marca inicial (configurable):** `XisDesk` (centralizada; se parametrizará vía `branding.toml` / `branding.json` en Fase 2 para que ningún nombre, logotipo, color o tipografía quede disperso en el código).

## 2. Auditoría del Entorno (Fase 1)

Entorno de desarrollo inspeccionado en `/home/antigravity`:

| Componente | Estado / Versión | Notas |
| --- | --- | --- |
| SO | Ubuntu 24.04.5 LTS (`x86_64`, kernel 6.18.65) | Adecuado para desarrollo de servidores Linux y lógica Rust multiplataforma |
| Recursos | 4 vCPU, 15 GiB RAM, 85 GiB disco libre | Suficiente para compilar workspace Rust + contenedores Docker |
| Rust / Cargo / Rustup | `rustc 1.100.0`, `cargo 1.100.0`, `rustup 1.29.3` | Incluye `rustfmt` y `clippy` |
| Targets Rust instalados | `x86_64-unknown-linux-gnu` | Falta target Windows (`x86_64-pc-windows-msvc` vía CI/Windows o `cargo-xwin`) |
| Node.js / npm / pnpm | `node v22.23.5`, `npm 12.2.2`, `pnpm 12.21.0` | Listo para Vue 3 + TypeScript + Quasar 2 |
| Git | `2.56.1` | Repositorio aún no inicializado en `/home/antigravity/remote-platform` |
| Docker / Compose | `Docker 29.10.0`, `Compose v5.8.0` | Listo para PostgreSQL, Redis y despliegue de servicios |
| Compilador C / pkg-config | `gcc 13.3.0`, `pkg-config 1.8.1`, `cmake` | OpenSSL dev `3.0.13` presente |
| Librerías GUI Linux | `webkit2gtk-4.1`: ausente, `gtk+-3.0`: ausente | Necesarias en Linux si se compila Tauri 2 localmente |
| Herramientas Rust extra | `cargo-tauri`, `cargo-audit`, `cargo-deny`, `sqlx-cli`: ausentes | Instalar en Fase 2 / CI |
| Otros | `psql`, `mingw-w64`, `nasm`: ausentes | `nasm` solo si se compila codificación SW con ensamblador |

### Implicación clave del entorno
Este entorno es **Linux x86_64**. Por lo tanto:
- Todos los servidores (`api`, `identity`, `signaling`, `relay`), crates puros (`core`, `protocol`, `security`, `network`, `device`, `session`, `file-transfer`) y frontend pueden desarrollarse, compilarse y probarse nativamente aquí.
- Los módulos específicos de Windows (`platform-windows`, captura DXGI / Windows Graphics Capture, inyección `SendInput`, servicio de Windows, instalador WiX/NSIS) deben aislarse detrás de *traits* (`CaptureBackend`, `InputBackend`, `ClipboardBackend`, `SystemControlBackend`, `SecretStore`) con implementación nativa en `#[cfg(windows)]` y compilación/pruebas de integración reales en runners Windows (CI o máquina Windows dedicada).

## 3. Decisiones Arquitectónicas Principales

| ID | Decisión | Justificación |
| --- | --- | --- |
| ADR-001 | Monorepo con Cargo Workspace + pnpm workspace | Comparte tipos de protocolo, errores y criptografía entre cliente y servidores sin duplicación |
| ADR-002 | Rust + Tauri 2 + Vue 3 + TypeScript + Quasar 2 | Rendimiento nativo, bajo consumo de memoria, seguridad de tipos y UI empresarial mantenible |
| ADR-003 | Transporte P2P y Relay sobre **QUIC (`quinn`) + TLS 1.3 (`rustls`)** | Multiplexación nativa de streams (evita head-of-line blocking), cifrado TLS 1.3 obligatorio, 0/1-RTT, migración de conexión y UDP ideal para NAT traversal |
| ADR-004 | Relay **ciego (zero-knowledge del payload)** | El servidor Relay reenvía paquetes/datagramas cifrados E2E entre pares; no posee claves de sesión |
| ADR-005 | Autenticación E2E de pares con `rustls` / X25519 + Ed25519 | Sin criptografía propia; usa primitivas auditadas (`ring` / `aws-lc-rs`, `argon2`, `ed25519-dalek`, `zeroize`) |
| ADR-006 | Backend modular con Axum + Tokio + PostgreSQL + Redis (opcional) | Separación lógica en servicios independientes (`identity`, `signaling`, `relay`, `api`) desplegables en Docker Compose |
| ADR-007 | Estrategia de video por etapas: **captura DXGI + OpenH264 / H.264 HW (Media Foundation)** con opción futura AV1/VP8 | OpenH264 (fallback software) y Media Foundation (HW en Windows: Intel/NVIDIA/AMD) maximizan compatibilidad y baja latencia |
| ADR-008 | Identificador de dispositivo aleatorio persistente (`device_id` de 9–12 dígitos para UX + `UUIDv7` interno + clave pública Ed25519) | No depende de seriales de hardware sensibles; vincula identidad criptográfica a cada instalación |
| ADR-009 | Branding y temas centralizados | Ningún color, nombre de producto o texto de marca hardcodeado fuera de la configuración central |
| ADR-010 | Abstracción de SO mediante traits en crates separados | Permite desarrollar/testear lógica y protocolo en Linux mientras el backend nativo Windows implementa APIs documentadas |

## 4. Módulos Planificados

- **Crates compartidos:** `core`, `protocol`, `security`, `network`, `device`, `session`
- **Crates de funcionalidades de cliente:** `capture`, `input`, `clipboard`, `file-transfer`, `platform-windows`
- **Apps de escritorio:** `apps/desktop` (Tauri 2 + Rust host), `frontend` (Vue 3 + TS + Quasar 2)
- **Servidores backend:** `servers/identity`, `servers/signaling`, `servers/relay`, `servers/api`
- **Infraestructura y docs:** `infrastructure/` (Docker, Compose, configs, monitoreo), `docs/`

*(La estructura completa está detallada en [ARCHITECTURE.md](./ARCHITECTURE.md).)*

## 5. Estado Actual por Fases

- [x] **Fase 1:** Auditoría del entorno, arquitectura definitiva, especificación de protocolo, modelo de seguridad, roadmap y documentación base.
- [x] **Fase 2:** Base del proyecto (Cargo Workspace, 6 crates base, Tauri 2 host, Vue 3 + TypeScript + Quasar 2, branding centralizado XisDesk).
- [x] **Fase 3:** Comunicación (mensajes tipados, tickets firmados Ed25519, anti-replay, `servers/identity`, `servers/signaling` WebSocket, `servers/relay` ciego UDP y Docker Compose dev).
- [x] **Fase 4:** Escritorio remoto (traits `CaptureBackend`, `VideoEncoder`, `VideoDecoder`, `InputBackend`, controlador adaptativo, `platform-windows` aislado y vista `RemoteSessionPage.vue`; bindings nativos DXGI/WGC/`SendInput` pendientes de compilación en Windows 10/11 con Windows SDK).
- [x] **Fase 5:** Funcionalidades complementarias (`file-transfer` con SHA-256 y sanitización de rutas, `clipboard` con opt-in y deduplicación, chat/notificaciones y `ReconnectPolicy` exponencial).
- [x] **Fase 6:** Administración empresarial (`servers/api` con RBAC, libreta de dispositivos, políticas de acceso desatendido con MFA, revocación, cierre forzado, auditoría y migración SQL).
- [x] **Fase 7:** Infraestructura de producción (`docker-compose.prod.yml`, Caddy TLS 1.3, aislamiento de redes, Prometheus y guía de despliegue/backups).
- [x] **Fase 8:** Distribución Windows (verificación criptográfica Ed25519 + SHA-256 de actualizaciones, CI GitHub Actions Linux+Windows y guía de instalador NSIS / servicio de privilegios mínimos / firma Authenticode).

## 6. Próximos Hitos de Integración (en Windows 11 / Producción)

1. Compilar `apps/desktop` con `cargo tauri build` en Windows 11 y generar el instalador NSIS.
2. Implementar bindings nativos `DXGI Desktop Duplication`, `Media Foundation H.264 / OpenH264` y `SendInput` dentro de `crates/platform-windows`.
3. Conectar persistencia `sqlx` real en `servers/identity` y `servers/api` contra PostgreSQL.
4. Integrar transporte `quinn` QUIC + STUN + NAT hole punching de extremo a extremo entre dos clientes reales.
5. Construir la consola web administrativa (`apps/admin`) y firmar binarios con certificado Authenticode.
