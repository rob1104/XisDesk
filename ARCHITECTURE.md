# ARCHITECTURE.md — Arquitectura del Sistema

## 1. Visión General

La plataforma sigue una arquitectura **desacoplada y orientada a sesiones seguras**, separando claramente:

1. **Plano de Control e Identidad (HTTPS / TLS 1.3 + REST/JSON + WebSocket WSS):** autenticación de usuarios, MFA, registro de dispositivos, RBAC, auditoría y señalización/coordinación P2P.
2. **Plano de Datos E2E (QUIC / TLS 1.3 sobre UDP):** video en tiempo real, eventos de teclado/mouse, portapapeles, transferencia de archivos y chat. Este plano viaja **directo P2P** cuando NAT traversal lo permite, o a través del **Relay ciego** en caso contrario.

```mermaid
flowchart LR
    subgraph ClienteA["Cliente Controlador (Windows / Tauri 2)"]
        UIA["Vue 3 + Quasar 2 UI"]
        HOSTA["Rust Core + Session"]
    end

    subgraph ClienteB["Cliente Host (Windows / Tauri 2 + Servicio)"]
        HOSTB["Rust Core + Capture/Input"]
        WIN["Windows APIs (DXGI, SendInput, CredMan)"]
    end

    subgraph Infra["Infraestructura Privada (Linux / Docker)"]
        API["API Administrativa (Axum)"]
        ID["Identity & Auth (Axum)"]
        SIG["Signaling & Presence (Axum WS)"]
        REL["Relay Ciego (QUIC / UDP)"]
        DB[("PostgreSQL")]
        RED[("Redis (opcional)")]
    end

    HOSTA -- "HTTPS TLS 1.3" --> ID
    HOSTA -- "WSS TLS 1.3" --> SIG
    HOSTB -- "HTTPS TLS 1.3" --> ID
    HOSTB -- "WSS TLS 1.3" --> SIG
    HOSTA -. "REST API" .-> API
    API --> DB
    ID --> DB
    SIG --> RED
    HOSTA <== "QUIC + TLS 1.3 E2E (Directo P2P)" ==> HOSTB
    HOSTA -. "QUIC E2E vía Relay (Fallback)" .-> REL
    REL -. "Forward cifrado" .-> HOSTB
```

## 2. Justificación Tecnológica y Comparativa

| Área | Elección | Alternativas Evaluadas | Justificación |
| --- | --- | --- | --- |
| Lenguaje núcleo | **Rust** | C++, Go | Seguridad de memoria sin GC, baja latencia, excelente soporte async (`tokio`) y ecosistema QUIC maduro |
| Desktop shell | **Tauri 2** | Electron, Slint | Menor consumo RAM/disco que Electron, backend Rust nativo, soporte maduro de Vue 3 + TypeScript |
| UI Frontend | **Vue 3 + TypeScript + Quasar 2** | React + MUI, Svelte | Requisito del proyecto; Quasar 2 ofrece componentes empresariales (tablas, diálogos, temas) y gran velocidad de desarrollo |
| Transporte P2P/Media | **QUIC (`quinn`) + TLS 1.3 (`rustls`)** | WebRTC, TCP+TLS | Multiplexación real de streams + datagramas no confiables (ideal para video/mouse), menos complejidad de stack que WebRTC completo y control total sobre el protocolo |
| NAT Traversal | **STUN (RFC 5389) + UDP Hole Punching + Relay propio** | TURN estándar (`coturn`) | Control total en infraestructura privada; Relay ciego compatible con paquetes cifrados E2E y despliegue sencillo |
| Serialización | **Protobuf / `postcard` + `serde`** | Solo JSON, bincode | `serde` con formato binario compacto (`postcard` o `prost`) para planos de datos de alta frecuencia; JSON para API REST/control |
| Backend | **Axum + Tokio** | Actix-web, Rocket | Integración nativa con `tower`, `tracing`, `tokio` y excelente rendimiento/mantenibilidad |
| Persistencia | **PostgreSQL (`sqlx`)** | SQLite, MySQL | Consultas SQL verificadas en compilación, JSONB para auditoría, robusto para entornos empresariales |
| Presencia / Caché | **Redis (opcional)** | Memoria local | Permite escalar `signaling` horizontalmente; modo single-node puede operar en memoria |
| Captura Windows | **DXGI Desktop Duplication** (fallback: **Windows Graphics Capture**) | GDI BitBlt | DXGI ofrece captura acelerada por GPU con mínimos FPS perdidos; WGC cubre escenarios específicos (ventanas/monitores modernos) |
| Entrada Windows | **`SendInput` (API oficial)** | Drivers kernel | No requiere drivers kernel firmados; documentada y compatible con políticas de Windows |
| Codificación video | **Media Foundation HW (H.264)** + **OpenH264 SW** | libvpx (VP8/VP9), AV1 | H.264 cuenta con aceleración HW universal en GPUs Windows; OpenH264 garantiza fallback portable |
| Criptografía | **`rustls`, `ring`/`aws-lc-rs`, `argon2`, `ed25519-dalek`, `zeroize`** | Cripto propia, OpenSSL directo | Primitivas auditadas, sin código criptográfico artesanal y portabilidad Linux/Windows |

> **Nota sobre `SendInput` y UAC / pantalla de bloqueo:** En Windows, las aplicaciones en espacio de usuario no pueden inyectar entrada sobre ventanas con privilegios elevados (UIPI) ni en el *Secure Desktop* (UAC / Winlogon). Para soporte empresarial desatendido se requerirá un **servicio de Windows** con arquitectura de privilegios mínimos que lance un proceso *helper* en la sesión interactiva cuando sea necesario y autorizado (Fase 8).

## 3. Estructura de Directorios

```text
remote-platform/
├── Cargo.toml                  # Workspace raíz
├── Cargo.lock
├── rustfmt.toml
├── clippy.toml
├── deny.toml                   # Auditoría de licencias y advisories
├── PROJECT_CONTEXT.md
├── ROADMAP.md
├── ARCHITECTURE.md
├── SECURITY.md
├── DEVELOPMENT.md
├── CHANGELOG.md
├── docs/
│   ├── PROTOCOL.md             # Especificación versionada del protocolo
│   └── adr/                    # Architecture Decision Records
├── apps/
│   ├── desktop/                # App Tauri 2 (host Rust, comandos IPC, tray, updater)
│   └── admin/                  # Consola web administrativa (Fase 6)
├── crates/
│   ├── core/                   # Tipos de dominio, errores tipados, config, branding
│   ├── protocol/               # Mensajes versionados, framing, codec, máquina de estados
│   ├── security/               # TLS/mTLS, Ed25519/X25519, tokens, Argon2id, Credential Store
│   ├── network/                # Transporte Quinn/QUIC, STUN, hole punching, cliente Relay
│   ├── device/                 # Identidad de dispositivo, registro, metadatos SO (sin HW sensible)
│   ├── session/                # Orquestación de sesión, reconexión, métricas, auditoría local
│   ├── capture/                # Trait CaptureBackend + codificación/decodificación de video
│   ├── input/                  # Trait InputBackend + mapeo teclado/mouse/shortcuts
│   ├── clipboard/              # Trait ClipboardBackend + sincronización texto/imagen
│   ├── file-transfer/          # Transferencia en chunks, reanudación, hash SHA-256/BLAKE3
│   └── platform-windows/       # Implementaciones Windows (#[cfg(windows)]): DXGI, WGC, SendInput, Servicio
├── servers/
│   ├── identity/               # Registro, login, MFA, emisión/rotación de tokens, dispositivos
│   ├── signaling/              # WebSocket presencia, intercambio ICE/candidates, coordinación P2P
│   ├── relay/                  # Relay ciego QUIC/UDP con cuotas, rate limiting y tokens de un solo uso
│   └── api/                    # API administrativa: usuarios, roles, grupos, políticas, auditoría
├── frontend/                   # Vue 3 + TypeScript + Quasar 2 (compartido/app desktop)
│   └── src/
│       ├── branding/           # Configuración centralizada de marca, colores, logo, temas
│       ├── components/
│       ├── layouts/
│       ├── pages/              # Inicio, Conexión, Dispositivos, Contactos, Recientes, Archivos, Config, Seguridad, Sistema
│       ├── services/           # Bridge Tauri IPC tipado
│       └── stores/             # Pinia stores
└── infrastructure/
    ├── docker/                 # Dockerfiles multi-stage por servidor
    ├── compose/                # docker-compose.dev.yml / docker-compose.prod.yml
    ├── config/                 # Plantillas de configuración por entorno (.env.example)
    ├── monitoring/             # Prometheus / Grafana / Loki (Fase 7)
    └── installer/              # Configuración NSIS/WiX y firma Windows (Fase 8)
```

## 4. Riesgos Técnicos y Mitigaciones

| Riesgo | Impacto | Probabilidad | Mitigación |
| --- | --- | --- | --- |
| NAT simétrico o firewalls corporativos que bloquean UDP | Alto | Alta | Fallback automático a Relay ciego; evaluar soporte de Relay sobre **TCP/TLS 443** como respaldo adicional en Fase 7 |
| Codificación/decodificación de video con baja latencia en hardware heterogéneo | Alto | Media | Empezar con H.264 (Media Foundation HW + OpenH264 SW) y control adaptativo de bitrate/FPS/resolución |
| Desarrollo principal en Linux para cliente Windows | Medio | Alta | Aislamiento estricto por traits (`CaptureBackend`, `InputBackend`, etc.) + CI en runners Windows desde Fase 4 |
| UIPI / Secure Desktop (UAC, pantalla de bloqueo) en Windows | Alto | Alta | Servicio de Windows documentado y de privilegios mínimos en Fase 8, sin evasión de controles |
| Desincronización de versiones cliente-servidor | Medio | Media | Negociación explícita de `protocol_version` (major/minor) al iniciar sesión y matriz de compatibilidad |
| Sobrecarga o abuso del servidor Relay | Medio | Media | Tokens efímeros firmados por `signaling`, cuotas de ancho de banda por sesión y rate limiting |
| Dependencias de video/C++ en builds Rust | Medio | Media | Mantener codecs como *features* opcionales de Cargo para compilar rápido y facilitar auditoría |
