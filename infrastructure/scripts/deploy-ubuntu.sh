#!/usr/bin/env bash
set -euo pipefail

# Despliegue automatizado de los servidores XisDesk en Ubuntu 24.04 / 26.04 (LAN / Red privada)
# Uso:
#   chmod +x infrastructure/scripts/deploy-ubuntu.sh
#   ./infrastructure/scripts/deploy-ubuntu.sh [IP_DEL_SERVIDOR]
#
# Ejemplo:
#   ./infrastructure/scripts/deploy-ubuntu.sh 192.168.1.201

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
COMPOSE_FILE="${REPO_DIR}/infrastructure/compose/docker-compose.lan.yml"
ENV_FILE="${REPO_DIR}/.env.lan"

SERVER_IP="${1:-$(hostname -I | awk '{print $1}')}"

echo "==> Desplegando XisDesk Server en ${SERVER_IP}"

# 1. Instalar Docker si no está presente
if ! command -v docker >/dev/null 2>&1; then
  echo "==> Instalando Docker..."
  sudo apt-get update -y
  sudo apt-get install -y ca-certificates curl
  curl -fsSL https://get.docker.com | sudo sh
  sudo usermod -aG docker "$USER" || true
fi

if ! docker compose version >/dev/null 2>&1; then
  echo "==> Instalando plugin docker-compose..."
  sudo apt-get update -y
  sudo apt-get install -y docker-compose-plugin
fi

# Determinar si requiere sudo para ejecutar docker
DOCKER_CMD="docker"
if ! docker info >/dev/null 2>&1; then
  DOCKER_CMD="sudo docker"
fi

# 2. Crear .env.lan inicial
cat > "${ENV_FILE}" <<EOF
XISDESK_SERVER_IP=${SERVER_IP}
XISDESK_SIGNALING_PUBKEY_HEX=0000000000000000000000000000000000000000000000000000000000000000
RUST_LOG=info
EOF

# 3. Asegurar carpeta de actualizaciones y levantar identity, signaling y api primero
mkdir -p "${REPO_DIR}/updates"
echo "==> Compilando y levantando identity, signaling y api..."
${DOCKER_CMD} compose -f "${COMPOSE_FILE}" --env-file "${ENV_FILE}" up -d --build identity signaling api

# 4. Esperar a que signaling responda y obtener su clave pública persistente
echo "==> Obteniendo clave pública Ed25519 de xisdesk-signaling..."
PUBKEY=""
for _ in $(seq 1 30); do
  if HEALTH="$(curl -fsS http://127.0.0.1:8444/health 2>/dev/null || true)"; then
    PUBKEY="$(printf '%s' "${HEALTH}" | python3 -c "import sys, json; print(json.load(sys.stdin).get('issuer_pubkey_hex', ''))" 2>/dev/null || true)"
    if [ -n "${PUBKEY}" ] && [ "${#PUBKEY}" -eq 64 ]; then
      break
    fi
  fi
  sleep 1
done

if [ -z "${PUBKEY}" ]; then
  echo "ERROR: No se pudo obtener issuer_pubkey_hex desde http://127.0.0.1:8444/health"
  ${DOCKER_CMD} logs xisdesk-signaling || true
  exit 1
fi

echo "==> Clave pública obtenida: ${PUBKEY}"

# 5. Actualizar .env.lan con la clave real y levantar relay
cat > "${ENV_FILE}" <<EOF
XISDESK_SERVER_IP=${SERVER_IP}
XISDESK_SIGNALING_PUBKEY_HEX=${PUBKEY}
RUST_LOG=info
EOF

echo "==> Compilando y levantando xisdesk-relay..."
${DOCKER_CMD} compose -f "${COMPOSE_FILE}" --env-file "${ENV_FILE}" up -d --build relay

# 6. Configurar firewall UFW si está activo
if command -v ufw >/dev/null 2>&1 && sudo ufw status | grep -q "Status: active"; then
  echo "==> Abriendo puertos en UFW..."
  sudo ufw allow 8443/tcp comment 'XisDesk Identity'
  sudo ufw allow 8444/tcp comment 'XisDesk Signaling'
  sudo ufw allow 8445/tcp comment 'XisDesk API'
  sudo ufw allow 4433/udp comment 'XisDesk Blind Relay'
fi

echo ""
echo "=========================================================="
echo "  XisDesk Server desplegado correctamente"
echo "=========================================================="
echo "  IP del servidor : ${SERVER_IP}"
echo "  Identity        : http://${SERVER_IP}:8443/health"
echo "  Signaling       : ws://${SERVER_IP}:8444/ws"
echo "  Relay (UDP)     : ${SERVER_IP}:4433"
echo "  API             : http://${SERVER_IP}:8445/health"
echo "=========================================================="
echo "En tu app XisDesk (Windows 11), pon '${SERVER_IP}' en Conectar servidor."
