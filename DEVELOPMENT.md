# DEVELOPMENT.md — Guía de Desarrollo y Calidad

## 1. Requisitos del Entorno

### Base (Servidores, Crates Rust y Frontend)
- Rust toolchain estable (actualmente verificado: `1.100.0`) con `rustfmt` y `clippy`.
- Node.js 22+ y `pnpm` (verificado: `node v22.23.5`, `pnpm 12.21.0`).
- Docker + Docker Compose para PostgreSQL, Redis y pruebas de integración.

### Compilación Desktop Tauri 2 en Linux (opcional)
```bash
sudo apt-get update && sudo apt-get install -y \
  libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf
```

### Herramientas de Calidad Rust recomendadas
```bash
cargo install cargo-audit cargo-deny tauri-cli sqlx-cli
```

### Compilación Desktop en Windows 10/11 (x64)
- MSVC Build Tools (`x86_64-pc-windows-msvc`).
- Windows 10/11 SDK (DXGI, Windows Graphics Capture, Media Foundation).
- WebView2 Runtime (incluido en Windows 11).

## 2. Puertas de Calidad Obligatorias (por cada fase)

Antes de dar por cerrada una fase:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo audit
cargo deny check
```

Para el frontend (a partir de Fase 2):

```bash
pnpm --dir frontend typecheck
pnpm --dir frontend lint
pnpm --dir frontend build
```

## 3. Convenciones de Código

- **Sin `unwrap()` / `expect()` en código de producción** salvo invariantes probadas y documentadas.
- **Errores tipados** con `thiserror` en crates/librerías y `anyhow` solo en binarios de entrada si aplica.
- **Logs estructurados** con `tracing` (nunca `println!` en servidores ni credenciales en logs).
- **Configuración por entorno:** variables en `.env.example`; nunca subir secretos ni `.env` reales al repositorio.
- **Commits y cambios:** documentar hitos relevantes en `CHANGELOG.md` y mantener actualizado `PROJECT_CONTEXT.md` y `ROADMAP.md`.
- **Prohibido código ficticio:** no agregar botones simulados ni datos mockeados para aparentar módulos completados.
