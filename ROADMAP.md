# ROADMAP.md — Hoja de Ruta por Fases

## Definición del Primer MVP Funcional

El **MVP (Fases 2 + 3 + núcleo de Fase 4)** permitirá demostrar una sesión real de soporte técnico de extremo a extremo sobre infraestructura privada:

1. Dos clientes registrados con `device_id` único y persistente (sin seriales sensibles de hardware).
2. Servidor `identity` + `signaling` + `relay` ciego desplegados vía Docker Compose en Linux.
3. Establecimiento de sesión cifrada E2E (QUIC + TLS 1.3) con intento directo P2P y fallback automático al Relay.
4. Aceptación interactiva de sesión entrante en el host remoto.
5. Visualización de pantalla en tiempo real (1 monitor) y control remoto básico de teclado y mouse.
6. Cierre limpio, reconexión básica y registro de auditoría mínimo de inicio/fin de sesión.

---

## Fases de Desarrollo

### FASE 1 — Arquitectura y planificación *(Completada)*
- [x] Auditoría del entorno y herramientas disponibles.
- [x] Arquitectura definitiva y justificación tecnológica (`ARCHITECTURE.md`).
- [x] Especificación del protocolo versionado (`docs/PROTOCOL.md`).
- [x] Modelo de seguridad y política de acceso desatendido (`SECURITY.md`).
- [x] Documentación base (`PROJECT_CONTEXT.md`, `ROADMAP.md`, `DEVELOPMENT.md`, `CHANGELOG.md`).

### FASE 2 — Base del proyecto *(Completada)*
- [x] Inicializar repositorio Git y workspace Cargo (`Cargo.toml`, `rustfmt.toml`, `clippy.toml`, `deny.toml`).
- [x] Crear crates base: `core`, `protocol`, `security`, `network`, `device`, `session` con manejo de errores tipado (`thiserror`).
- [x] Configurar `frontend/` (Vue 3 + TypeScript + Quasar 2 + Pinia) y `apps/desktop/` (Tauri 2).
- [x] Sistema centralizado de branding (`brand.config.ts` / `BrandConfig` / tokens CSS / tema claro y oscuro).
- [x] Pantallas base navegables (Inicio, Conexión remota, Mis dispositivos, Contactos, Sesiones recientes, Transferencia de archivos, Configuración, Seguridad, Sistema) conectadas al estado real del host Rust (sin simulaciones).

### FASE 3 — Comunicación *(Completada)*
- [x] Implementar mensajes tipados de Control/Signaling y framing binario versionado en `crates/protocol`.
- [x] Implementar tickets efímeros firmados Ed25519 y `ReplayGuard` en `crates/security`.
- [x] Desarrollar `servers/identity` (registro de dispositivos, tokens challenge-response y migración SQL PostgreSQL `001_init.sql`).
- [x] Desarrollar `servers/signaling` (WebSocket presencia, intercambio de candidatos, anti-replay y emisión de `relay_ticket`).
- [x] Desarrollar `servers/relay` (Relay ciego UDP con verificación de tickets, anti-replay y cuota por sesión).
- [x] Plantilla `docker-compose.dev.yml` (PostgreSQL + Redis opcional) y `Dockerfile.server` multi-stage.
- [ ] Transporte completo `quinn` QUIC + STUN + NAT hole punching en clientes (se completará junto con Fase 4).

### FASE 4 — Escritorio remoto *(Base multiplataforma completada)*
- [x] Definir traits `CaptureBackend`, `VideoEncoder`, `VideoDecoder` e `InputBackend`.
- [x] Framing de video/entrada sobre `xisdesk_protocol` y escalado de coordenadas.
- [x] Controlador adaptativo de calidad, bitrate, FPS y escala (`AdaptiveBitrateController`).
- [x] Estructura aislada `crates/platform-windows` (DXGI / WGC / `SendInput`).
- [x] Vista `RemoteSessionPage.vue` con barra de controles (monitor, calidad, FPS, escala, atajos, pantalla completa).
- [ ] Bindings nativos DXGI Desktop Duplication, Media Foundation H.264/OpenH264 y `SendInput` (requiere compilación y pruebas en Windows 10/11).

### FASE 5 — Funcionalidades complementarias *(Base completada)*
- [x] Transferencia bidireccional de archivos en chunks (`xisdesk-file-transfer`): progreso, reanudación, cancelación, sanitización contra path traversal y verificación SHA-256.
- [x] Portapapeles bidireccional (`xisdesk-clipboard`): texto e imagen PNG, toggle por sesión y deduplicación SHA-256.
- [x] Mensajes de chat de sesión y notificaciones tipadas (`ChatMessage`, `SessionNotification`).
- [x] Política de reconexión automática con backoff exponencial acotado (`ReconnectPolicy`).
- [ ] Integración de UI de explorador dual y panel de chat sobre sesiones activas (requiere transporte QUIC/P2P activo).

### FASE 6 — Administración empresarial *(Backend completado)*
- [x] `servers/api` (Axum + Tokio) con RBAC (`SuperAdmin`, `Admin`, `Technician`, `AuthorizedUser`).
- [x] Libreta de dispositivos (grupos, departamentos, etiquetas, búsqueda, filtros, estado online/offline).
- [x] Políticas de acceso desatendido con exigencia de MFA para administradores y validación contra dispositivos revocados.
- [x] Revocación inmediata de dispositivos, cierre forzado de sesiones y registro de auditoría (`GET /v1/audit`).
- [x] Migración PostgreSQL `servers/api/migrations/001_enterprise.sql`.
- [ ] Consola web administrativa (`apps/admin`) y persistencia `sqlx` conectada a PostgreSQL real.

### FASE 7 — Infraestructura de producción *(Completada)*
- [x] `infrastructure/compose/docker-compose.prod.yml` con redes aisladas (`edge` e `internal`), healthchecks y los 4 servicios Rust + PostgreSQL + Redis.
- [x] Terminación **TLS 1.3** y cabeceras de seguridad con Caddy (`infrastructure/config/Caddyfile`).
- [x] Plantilla `.env.prod.example` sin secretos reales.
- [x] Configuración base de monitoreo (`infrastructure/monitoring/prometheus.yml`).
- [x] Guía de despliegue, firewall y backups/restauración (`docs/DEPLOYMENT.md`).
- [ ] Fallback de Relay sobre TCP/TLS 443 para redes corporativas restrictivas (mejora futura).

### FASE 8 — Distribución Windows *(Base completada)*
- [x] Verificación criptográfica de actualizaciones (`UpdateManifest` + `verify_update_manifest` con Ed25519 y SHA-256 en `crates/security`).
- [x] Workflow de CI/CD en GitHub Actions (`.github/workflows/ci.yml`: Rust Linux, Frontend build y check Windows MSVC).
- [x] Guía de instalador NSIS, servicio Windows de privilegios mínimos, firma Authenticode y auto-actualización (`docs/WINDOWS_DISTRIBUTION.md`).
- [ ] Compilación y firma real del instalador NSIS con certificado EV/OV en Windows 10/11.
