# DEPLOYMENT.md — Guía de Despliegue en Producción (Linux + Docker)

## 1. Requisitos del Servidor

- Linux x86_64 (Ubuntu 24.04 LTS o Debian 12 recomendado).
- Docker Engine + Docker Compose v2+.
- Dominio propio con registros DNS apuntando al servidor:
  - `identity.<dominio>`
  - `signaling.<dominio>`
  - `api.<dominio>`
  - `relay.<dominio>`

## 2. Puertos de Firewall

| Puerto | Protocolo | Uso |
| --- | --- | --- |
| `80` | TCP | Redirección HTTP → HTTPS / validación ACME (Caddy) |
| `443` | TCP | HTTPS / WSS con **TLS 1.3** (`identity`, `signaling`, `api`) |
| `4433` | UDP | `xisdesk-relay` (Relay ciego de datagramas cifrados E2E) |

> Los puertos `5432` (PostgreSQL), `6379` (Redis), `8443`, `8444` y `8445` permanecen **aislados dentro de la red interna de Docker** y no deben exponerse a Internet.

## 3. Despliegue Inicial

```bash
cp infrastructure/config/.env.prod.example .env.prod
# Editar .env.prod con dominio y contraseñas fuertes aleatorias
docker compose -f infrastructure/compose/docker-compose.prod.yml --env-file .env.prod up -d --build
```

Para obtener la clave pública de `signaling` (requerida por `relay`):

```bash
docker logs xisdesk-signaling | head -n 5
```

Copiar el valor de `issuer_pubkey` en `XISDESK_SIGNALING_PUBKEY_HEX` dentro de `.env.prod` y reiniciar el relay:

```bash
docker compose -f infrastructure/compose/docker-compose.prod.yml --env-file .env.prod up -d relay
```

## 4. Backups y Restauración de PostgreSQL

### Backup diario recomendado
```bash
docker exec xisdesk-postgres pg_dump -U xisdesk -d xisdesk -Fc > backup_$(date +%F).dump
```

### Restauración
```bash
cat backup_YYYY-MM-DD.dump | docker exec -i xisdesk-postgres pg_restore -U xisdesk -d xisdesk --clean --if-exists
```

## 5. Monitoreo y Logs

- Logs estructurados con `tracing`: `docker compose -f infrastructure/compose/docker-compose.prod.yml logs -f`.
- Configuración base de scrape en [prometheus.yml](../infrastructure/monitoring/prometheus.yml).
- Verificar salud de endpoints:
  - `https://identity.<dominio>/health`
  - `https://signaling.<dominio>/health`
  - `https://api.<dominio>/health`
