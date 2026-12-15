#!/usr/bin/env bash
set -euo pipefail

# DuckAPI 1-Line Installer
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/l8PYGIT/duckapi/main/install.sh | bash
# Optional env overrides:
#   PORT=8080 BIND_ADDR=127.0.0.1 ADMIN_PASSWORD=... GATEWAY_API_KEY=... REPO_URL=...

REPO_URL="${REPO_URL:-https://github.com/l8PYGIT/duckapi.git}"
BRANCH="${BRANCH:-main}"
INSTALL_DIR="${INSTALL_DIR:-$HOME/.local/share/duckapi}"
CONTAINER_NAME="${CONTAINER_NAME:-duckapi}"
IMAGE_NAME="${IMAGE_NAME:-duckapi:latest}"
VOLUME_NAME="${VOLUME_NAME:-duckapi_data}"
PORT="${PORT:-8080}"
BIND_ADDR="${BIND_ADDR:-127.0.0.1}"

info()  { printf "\033[1;32m[duckapi]\033[0m %s\n" "$*"; }
warn()  { printf "\033[1;33m[duckapi]\033[0m %s\n" "$*"; }
error() { printf "\033[1;31m[duckapi]\033[0m %s\n" "$*" >&2; exit 1; }

require_cmd() {
  command -v "$1" >/dev/null 2>&1 || error "Missing required command: $1"
}

gen_password() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex 16
  else
    LC_ALL=C tr -dc 'a-zA-Z0-9' </dev/urandom | head -c 24
  fi
}

require_cmd git
require_cmd docker

if ! docker info >/dev/null 2>&1; then
  error "Docker daemon is not running or current user cannot access Docker. Start Docker (or use RustOps Git deploy) and retry."
fi

GENERATED_PASS=0
if [ -z "${ADMIN_PASSWORD:-}" ]; then
  ADMIN_PASSWORD="$(gen_password)"
  GENERATED_PASS=1
fi

info "Fetching DuckAPI source (${BRANCH}) into ${INSTALL_DIR}..."
mkdir -p "$(dirname "$INSTALL_DIR")"
if [ -d "${INSTALL_DIR}/.git" ]; then
  git -C "$INSTALL_DIR" fetch --depth 1 origin "$BRANCH"
  git -C "$INSTALL_DIR" checkout -q FETCH_HEAD
else
  rm -rf "$INSTALL_DIR"
  git clone --depth 1 --branch "$BRANCH" "$REPO_URL" "$INSTALL_DIR"
fi

info "Building Docker image (${IMAGE_NAME}) with BuildKit caching..."
DOCKER_BUILDKIT=1 docker build -t "$IMAGE_NAME" "$INSTALL_DIR"

info "Ensuring persistent SQLite volume (${VOLUME_NAME})..."
docker volume create "$VOLUME_NAME" >/dev/null

if docker ps -a --format '{{.Names}}' | grep -qx "$CONTAINER_NAME"; then
  info "Replacing existing container (${CONTAINER_NAME})..."
  docker rm -f "$CONTAINER_NAME" >/dev/null
fi

ENV_ARGS=(
  -e "ADMIN_PASSWORD=${ADMIN_PASSWORD}"
  -e "DATABASE_PATH=/data/gateway.db"
  -e "PORT=8080"
)
if [ -n "${GATEWAY_API_KEY:-}" ]; then
  ENV_ARGS+=(-e "GATEWAY_API_KEY=${GATEWAY_API_KEY}")
fi

info "Starting ${CONTAINER_NAME} on ${BIND_ADDR}:${PORT}..."
docker run -d \
  --name "$CONTAINER_NAME" \
  --restart unless-stopped \
  -p "${BIND_ADDR}:${PORT}:8080" \
  -v "${VOLUME_NAME}:/data" \
  "${ENV_ARGS[@]}" \
  "$IMAGE_NAME" >/dev/null

info "Waiting for /health..."
HEALTH_OK=0
for _ in $(seq 1 20); do
  if command -v curl >/dev/null 2>&1 && curl -fsS "http://127.0.0.1:${PORT}/health" >/dev/null 2>&1; then
    HEALTH_OK=1
    break
  fi
  sleep 0.5
done

echo ""
if [ "$HEALTH_OK" -eq 1 ]; then
  info "DuckAPI is running and healthy!"
else
  warn "Container started; verify logs with: docker logs -f ${CONTAINER_NAME}"
fi

echo "  Web Panel : http://${BIND_ADDR}:${PORT}/"
echo "  OpenAI API: http://${BIND_ADDR}:${PORT}/v1"
if [ "$GENERATED_PASS" -eq 1 ]; then
  echo "  Admin Pass: ${ADMIN_PASSWORD}  (save this password!)"
fi
echo ""
echo "  Logs      : docker logs -f ${CONTAINER_NAME}"
echo "  Stop      : docker stop ${CONTAINER_NAME}"
