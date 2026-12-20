# SECURITY.md — Arquitectura y Política de Seguridad

## 1. Principios de Seguridad

1. **Sin criptografía propia:** solo bibliotecas mantenidas y auditadas (`rustls`, `ring`/`aws-lc-rs`, `argon2`, `ed25519-dalek`, `zeroize`).
2. **Defensa en profundidad:** autenticación, autorización, señalización y transporte de datos operan como dominios separados.
3. **Cifrado de extremo a extremo (E2E):** el contenido de escritorio, entrada, portapapeles, chat y archivos se cifra entre cliente controlador y host.
4. **Relay ciego:** el servidor Relay no tiene claves de sesión ni capacidad de descifrar tráfico.
5. **Mínimo privilegio y transparencia:** sin persistencia encubierta, sin evasión de UAC/controles de Windows y con indicador visible de sesión activa.

## 2. Modelo de Amenazas (Resumen)

| Amenaza | Vector | Mitigación |
| --- | --- | --- |
| Intercepción en tránsito (MITM) | Red pública o comprometida | TLS 1.3 obligatorio en plano de control + TLS 1.3 E2E (con verificación de clave pública) en QUIC |
| Compromiso del servidor Relay | Servidor atacado o malicioso | Relay ciego sin claves de sesión; solo reenvía paquetes autenticados y cifrados |
| Ataques de replay | Captura de tickets o solicitudes | Nonces únicos, TTL corto (60 s en tickets de señalización), verificación de timestamp |
| Fuerza bruta / credential stuffing | Endpoints de auth y contraseña desatendida | Argon2id, rate limiting por IP/usuario/dispositivo, bloqueo exponencial, MFA obligatorio para admins |
| Escalada de privilegios / acceso no autorizado | Técnico intentando acción administrativa | RBAC estricto validado en servidor y reforzado por el cliente host antes de ejecutar |
| Robo de credenciales en disco | Acceso al perfil del usuario | Uso del almacenamiento seguro del SO (`Windows Credential Manager` / DPAPI); nunca texto plano |
| Actualizaciones maliciosas | Supply-chain / DNS hijack | Manifiestos y binarios firmados criptográficamente (Ed25519 / firma Authenticode en Windows) |
| Vulnerabilidades en dependencias | Crates o npm desactualizados | `cargo audit`, `cargo deny`, `npm/pnpm audit` y lockfiles fijados en CI |

## 3. Gestión de Identidad y Claves

- **Dispositivos:** cada instalación genera un par de claves **Ed25519** y un `device_id` aleatorio no derivado de información sensible del hardware (ni MAC, ni serial de placa/disco).
- **Usuarios y roles:** roles `Superadministrador`, `Administrador`, `Técnico` y `Usuario autorizado`, con permisos granulares por usuario, grupo y dispositivo.
- **MFA:** soporte TOTP (RFC 6238) / WebAuthn recomendado para `Administrador` y `Superadministrador`.
- **Tokens:**
  - *Access token:* vida corta (5–15 min).
  - *Refresh token:* rotado en cada uso y revocable desde la API administrativa.
  - *Relay ticket:* firmado por `signaling`, válido 60 s y ligado a un único `session_id`.

## 4. Acceso Desatendido

Condiciones obligatorias para permitir acceso desatendido:
1. El dispositivo está registrado y aprobado en la infraestructura empresarial.
2. Existe una política activa que autoriza al usuario/grupo controlador.
3. Las credenciales locales están protegidas con almacenamiento seguro del SO y derivadas con **Argon2id**.
4. El acceso es revocable inmediatamente desde la consola administrativa (con cierre forzado de sesiones activas).
5. Toda conexión genera un registro de auditoría inmutable (quién, a qué equipo, inicio, fin, duración y acciones administrativas).
6. El equipo remoto muestra un indicador visible de sesión activa y notificación de conexión.

## 5. Servicio de Windows

- Operar con privilegios mínimos necesarios.
- Utilizar únicamente APIs documentadas de Windows.
- Prohibido ocultar procesos, evadir Defender/UAC o instalar drivers no firmados.

## 6. Auditoría y Logging

- Logs estructurados (`tracing` en JSON en producción).
- **Nunca** registrar contraseñas, tokens, claves privadas ni contenido del portapapeles/archivos.
- Eventos de seguridad obligatorios: login exitoso/fallido, cambios de MFA, registro/revocación de dispositivos, inicio/fin de sesión remota, transferencia de archivos (nombre, tamaño, hash, resultado) y comandos administrativos (reinicio, cierre, bloqueo, gestión de procesos).
