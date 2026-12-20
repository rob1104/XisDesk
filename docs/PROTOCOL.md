# PROTOCOL.md — Especificación del Protocolo de Comunicación (v1.0-draft)

> **Estado:** Borrador arquitectónico (Fase 1). La implementación formal vivirá en `crates/protocol` y se validará con pruebas unitarias y de interoperabilidad en Fase 3.

## 1. Principios de Diseño

1. **Separación de planos:** Control/señalización (HTTPS/WSS con TLS 1.3) separado del transporte de datos (QUIC con TLS 1.3 E2E).
2. **Versionado explícito:** Todo mensaje de control y handshake negocia `protocol_major` y `protocol_minor`.
3. **Relay ciego:** El servidor Relay enruta tramas opacas cifradas E2E y nunca accede a las claves de sesión.
4. **Multiplexación sin head-of-line blocking:** Uso de streams y datagramas QUIC según la criticidad y tolerancia a pérdida de cada canal.
5. **Protección contra replay:** Nonces monotónicos, timestamps con ventana máxima y tokens de sesión de corta duración ligados a `session_id` y claves efímeras.

## 2. Capas de Comunicación

### 2.1 Plano de Control e Identidad (HTTPS / WSS)
- **Transporte:** TLS 1.3 obligatorio (`rustls`), validación estricta de certificados (o certificate pinning opcional para entornos privados).
- **Formato:** JSON (REST para `identity` y `api`; WebSocket para `signaling`).
- **Autenticación:** Access token JWT/PASETO de corta duración (5–15 min) + Refresh token rotado.

### 2.2 Plano de Datos P2P / Relay (QUIC + TLS 1.3 E2E)
- **Transporte:** QUIC (`quinn`) sobre UDP.
- **ALPN:** `xisdesk/1` (configurable según versión mayor).
- **Identidad de pares:** Certificados/claves públicas **Ed25519** intercambiados y verificados contra el registro firmado por `signaling`/`identity`.

## 3. Formato de Frame del Protocolo Binario

Cada mensaje en un stream QUIC lleva un encabezado fijo de 12 bytes (Big-Endian) seguido del payload serializado (ej. `postcard` / `protobuf`):

```text
 0                   1                   2                   3
 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1 2 3 4 5 6 7 8 9 0 1
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|   Magic (0x44 0x43)           |  Major Ver    |  Minor Ver    |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|  Channel ID   |  Msg Type     |  Flags        |  Reserved     |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                        Payload Length                         |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
|                    Payload (Length bytes) ...                 |
+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+-+
```

- **Magic:** `0x4443` (identificador de protocolo).
- **Major / Minor Ver:** inicialmente `1 / 0`. Cambios incompatibles incrementan `Major`.
- **Flags:** `COMPRESSED (0x01)` (ej. `zstd` para payloads grandes como portapapeles/archivos/metadatos), `PRIORITY (0x02)`.
- **Payload Length:** límite máximo configurable por canal para evitar ataques de agotamiento de memoria.

## 4. Canales QUIC Multiplexados

| Channel ID | Tipo QUIC | Dirección | Confiabilidad | Uso |
| --- | --- | --- | --- | --- |
| `0x01` Control | Stream bidireccional | Ambos | Confiable, ordenado | Handshake, capacidades, permisos, heartbeat, cierre |
| `0x02` Video | Stream unidireccional / Datagramas | Host → Controlador | Baja latencia (keyframe confiable) | Frames de video codificados (H.264), metadata de monitor/resolución |
| `0x03` Input | Stream unidireccional | Controlador → Host | Confiable, baja latencia | Eventos de teclado, mouse, rueda, shortcuts especiales |
| `0x04` Clipboard | Stream bidireccional | Ambos | Confiable | Sincronización de texto e imágenes (opt-in por sesión) |
| `0x05` FileTransfer | Stream bidireccional (uno por transferencia) | Ambos | Confiable | Listado, chunks, reanudación, hash de integridad |
| `0x06` Chat | Stream bidireccional | Ambos | Confiable | Mensajes de texto y notificaciones de sesión |
| `0x07` Admin | Stream bidireccional | Controlador → Host | Confiable | Reinicio, bloqueo, info CPU/RAM, procesos (requiere permiso explícito) |

## 5. Flujo de Establecimiento de Sesión (Señalización → P2P / Relay)

```mermaid
sequenceDiagram
    participant C as Cliente Controlador
    participant I as Identity Server
    participant S as Signaling Server
    participant H as Cliente Host
    participant R as Relay Ciego

    C->>I: Auth (usuario + contraseña + MFA) / token
    I-->>C: Access Token (corta duración) + clave pública
    C->>S: WSS Connect + Auth
    H->>S: WSS Connect + Presence (online, device_id, pubkey)
    C->>S: SessionRequest (target_device_id, auth_mode, protocol_ver)
    S->>H: IncomingSession (session_id, controller_pubkey, nonce)
    alt Acceso desatendido autorizado
        H->>H: Verificar política + firma + permiso
    else Acceso interactivo
        H->>H: Usuario acepta conexión
    end
    H->>S: SessionAccept (session_id, candidates, nonce_h)
    S-->>C: SessionReady (candidates, relay_ticket)
    par Intento directo P2P
        C->>H: QUIC Hole Punching + TLS 1.3 (ALPN xisdesk/1)
    and Fallback si falla P2P
        C->>R: Connect with relay_ticket
        H->>R: Connect with relay_ticket
        C<-->H: QUIC E2E tunelizado vía Relay ciego
    end
    C->>H: Control::Handshake (capacidades, monitores, permisos efectivos)
    H-->>C: Control::HandshakeAck
```

## 6. Máquina de Estados de Sesión

`Idle` → `Authenticating` → `Signaling` → `Authorizing` → `NegotiatingTransport (P2P / Relay)` → `Handshaking` → `Active` ↔ `Reconnecting` → `Closing` → `Closed`

- **Reconexión automática:** ante pérdida temporal de paquetes o cambio de red, se intenta `Reconnecting` con *exponential backoff* + *jitter* y un token de reanudación de corta duración antes de cerrar la sesión.
- **Heartbeat:** cada 5 s en el stream de Control; timeout por defecto 15 s (configurable).

## 7. Control de Integridad y Anti-Replay

- Cada `SessionRequest` incluye `session_id` (UUIDv4/v7) + `timestamp` + `nonce` criptográfico de 32 bytes.
- El servidor `signaling` rechaza tickets expirados (TTL recomendado: 60 s) o `nonce` reutilizados (almacenados temporalmente en Redis/memoria).
- El canal de archivos valida cada transferencia mediante hash **BLAKE3** (o **SHA-256**) verificado antes de mover el archivo temporal a su destino final.
