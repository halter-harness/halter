#!/usr/bin/env bash
# Get a fresh rented Ubuntu 24.04 server ready to run Harbor's Docker sandboxes for experiments.
#
# Usage, as root, from a clone of this repo on the server: scripts/server-setup.sh
#
# It installs Docker, tmux and uv, checks that the kernel can seal a sandbox's network, installs
# the Python package, and saves what halter-end-batch needs to delete this server when a batch
# ends. It asks for the Scaleway secret key without showing it. Then it signs in to Harbor Hub
# and, if given a user name, Docker Hub.

set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
  echo "Run this as root." >&2
  exit 1
fi

repo="$(cd "$(dirname "$0")/.." && pwd)"
settings_folder=/root/.config/halter
settings="$settings_folder/server.env"

apt-get update -q
apt-get install -y -q docker.io docker-compose-v2 tmux curl
systemctl enable --now docker

# Harbor seals a DeepSWE sandbox with nftables rules that need this module, and refuses to run
# a sealed task where it is missing.
if ! modprobe nft_fib_inet; then
  echo "The kernel has no nft_fib_inet module, so Harbor can't seal a sandbox's network." >&2
  exit 1
fi

if ! command -v uv >/dev/null; then
  curl -LsSf https://astral.sh/uv/install.sh | sh
fi
export PATH="/root/.local/bin:$PATH"
(cd "$repo/python" && uv sync --locked)

if [ ! -s "$settings" ]; then
  mkdir -p "$settings_folder"
  chmod 700 "$settings_folder"
  read -rp "Scaleway zone of this server, such as fr-par-2: " zone
  read -rp "This server's name in the Scaleway console: " name
  # Sandboxes run commands a model wrote on this machine, so the key kept here belongs to an
  # application whose only rights are Elastic Metal in this project.
  read -rsp "Secret key of the Elastic Metal-only Scaleway application (not shown): " secret_key
  echo
  (
    umask 077
    printf 'SCW_DEFAULT_ZONE=%s\nHALTER_SERVER_NAME=%s\nSCW_SECRET_KEY=%s\n' \
      "$zone" "$name" "$secret_key" >"$settings"
  )
fi

(cd "$repo/python" && uv run harbor auth login --no-browser)
# Signed-in pulls get twice the anonymous limit, and Terminal-Bench alone has 89 images.
read -rp "Docker Hub user name (leave empty to pull without signing in): " docker_user
if [ -n "$docker_user" ]; then
  docker login --username "$docker_user"
fi

echo "Server ready. Settings for halter-end-batch are in $settings."
