# WINDOWS_DISTRIBUTION.md — Distribución, Servicio y Actualizaciones (Windows 10/11 x64)

## 1. Requisitos de Compilación en Windows 10/11

- Windows 10 (22H2+) o Windows 11 (x64).
- Rust toolchain `x86_64-pc-windows-msvc` (`rustup`).
- Visual Studio 2022 Build Tools (carga de trabajo *Desktop development with C++* + Windows 10/11 SDK).
- Node.js 22+ y `pnpm`.
- Tauri CLI: `cargo install tauri-cli`.

## 2. Generación del Instalador NSIS

```powershell
cd C:\Users\rober\Documents\Desarrollo\XisDesk
pnpm --dir frontend install
cargo tauri build --manifest-path apps/desktop/src-tauri/Cargo.toml
```

El instalador se genera en:
`apps/desktop/src-tauri/target/release/bundle/nsis/`

Incluye desinstalación limpia registrada en *Configuración → Aplicaciones* y soporte para **WebView2**.

## 3. Servicio de Windows (Privilegios Mínimos)

Para acceso desatendido empresarial (p. ej. tras reinicio o en pantalla de bloqueo):

- Registrar mediante APIs oficiales de Windows Service Control Manager (`sc.exe` o `windows-service`).
- **Inicio automático configurable** durante la instalación (opcional).
- **Privilegios mínimos:** no ocultar procesos, no desactivar Defender/UAC, y mostrar siempre un indicador visible cuando exista una sesión remota activa.
- Toda conexión desatendida requiere registro previo, política activa y auditoría en `servers/api`.

## 4. Firma Digital (Authenticode)

Antes de distribuir a equipos corporativos:

1. Firmar `xisdesk.exe` y el instalador NSIS con un certificado **EV / OV Code Signing** (`signtool.exe sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256`).
2. Verificar la firma con `signtool.exe verify /pa /v`.

## 5. Actualizaciones Verificadas Criptográficamente

El cliente valida cada actualización antes de ejecutarla usando `verify_update_manifest` en `crates/security`:

1. Descarga el manifiesto JSON firmado (`version`, `channel`, `platform`, `download_url`, `sha256_hex`, `signature_hex`).
2. Verifica la **firma Ed25519** contra la clave pública oficial de releases embebida en el cliente.
3. Calcula el **SHA-256** del ejecutable descargado y rechaza cualquier discrepancia.
4. Utiliza **Versionado Semántico** (`MAJOR.MINOR.PATCH`).
