#!/usr/bin/env bash
# Get a fresh rented Ubuntu 24.04 server ready to run Harbor's Docker sandboxes for experiments.
#
# Usage, as root, from a clone of this repo on the server: scripts/server-setup.sh
#
# It installs Docker, tmux, uv and Rust, checks that the kernel can seal a sandbox's network,
# installs the Python package, and saves what halter-end-batch needs to delete this server when a
# batch ends. It asks for the cloud key without showing it. Then it signs in to Harbor Hub and, if
# given a user name, Docker Hub. scripts/run-batch.sh asks for the model keys a batch's profiles
# read.

set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
  echo "Run this as root." >&2
  exit 1
fi

repo="$(cd "$(dirname "$0")/.." && pwd)"
settings_folder=/root/.config/halter
settings="$settings_folder/server.env"

apt-get update -q
# Harbor builds its network-sealing helper image with buildx, which docker.io leaves out.
# musl-tools builds the static Halter that runs inside any task's image.
apt-get install -y -q docker.io docker-compose-v2 docker-buildx tmux curl build-essential musl-tools
systemctl enable --now docker

# Each sandbox gets its own Docker networks. Docker's default pools hold only about 30, a job
# with sealed sandboxes or networks left by a crash uses them up, and every trial after that fails
# to start. Pools of /24 networks from 10.200.0.0/14 hold 1,024. Other daemon settings are kept.
daemon_settings=/etc/docker/daemon.json
pooled_settings="$(python3 - "$daemon_settings" <<'EOF'
import json, os, sys
path = sys.argv[1]
settings = json.load(open(path)) if os.path.exists(path) else {}
pools = [{"base": "10.200.0.0/14", "size": 24}]
if settings.get("default-address-pools") != pools:
    settings["default-address-pools"] = pools
    print(json.dumps(settings, indent=2))
EOF
)"
if [ -n "$pooled_settings" ]; then
  # Restarting Docker stops every container, so a batch's running sandboxes would fail.
  if [ -n "$(docker ps --quiet)" ]; then
    echo "Docker needs new network pools, which restarts it, and containers are running." >&2
    echo "Run this again once the batch has ended." >&2
    exit 1
  fi
  printf '%s\n' "$pooled_settings" >"$daemon_settings.new"
  if [ -e "$daemon_settings" ]; then
    chmod --reference="$daemon_settings" "$daemon_settings.new"
  fi
  mv "$daemon_settings.new" "$daemon_settings"
  systemctl restart docker
fi

# Harbor seals a DeepSWE sandbox with nftables rules that need this module, and refuses to run
# a sealed task where it is missing. Some cloud images keep it in the extra modules package.
if ! modprobe nft_fib_inet; then
  apt-get install -y -q "linux-modules-extra-$(uname -r)" || true
  if ! modprobe nft_fib_inet; then
    echo "The kernel has no nft_fib_inet module, so Harbor can't seal a sandbox's network." >&2
    exit 1
  fi
fi

if ! command -v uv >/dev/null; then
  curl -LsSf https://astral.sh/uv/install.sh | sh
fi
if ! command -v rustup >/dev/null && [ ! -x /root/.cargo/bin/rustup ]; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
fi
export PATH="/root/.local/bin:/root/.cargo/bin:$PATH"
(cd "$repo/python" && uv sync --locked)

if [ ! -s "$settings" ]; then
  mkdir -p "$settings_folder"
  chmod 700 "$settings_folder"
  read -rp "Cloud this server runs on, vultr, scaleway, betterstack or linode: " cloud
  read -rp "This server's name (Vultr and Linode: its label) in the cloud's console: " name
  # Sandboxes run commands a model wrote on this machine, so the key kept here gets few
  # rights: on Vultr a user whose only policy lists, reads and deletes
  # instances, and on Scaleway an application with only Elastic Metal rights. Better Stack has
  # no token for servers alone, so its key is a team token, which reaches only one team. On
  # Linode it is a personal access token with only the Linodes read and write scope, which reaches
  # every Linode of its user, so the user should own no Linode but this one.
  case "$cloud" in
    vultr)
      read -rsp "API key of the Vultr user that only lists, reads and deletes instances (not shown): " key
      echo
      settings_lines="VULTR_API_KEY=$key"
      ;;
    scaleway)
      read -rp "Scaleway zone of this server, such as fr-par-2: " zone
      read -rsp "Secret key of the Elastic Metal-only Scaleway application (not shown): " key
      echo
      settings_lines="SCW_DEFAULT_ZONE=$zone
SCW_SECRET_KEY=$key"
      ;;
    betterstack)
      read -rp "Better Stack zone of this server, such as us-west-2a: " zone
      read -rsp "Better Stack team API token (not shown): " key
      echo
      settings_lines="BETTERSTACK_ZONE=$zone
BETTERSTACK_API_TOKEN=$key"
      ;;
    linode)
      read -rsp "Linode personal access token with only Linodes read/write (not shown): " key
      echo
      settings_lines="LINODE_TOKEN=$key"
      ;;
    *)
      echo "Unknown cloud: $cloud" >&2
      exit 1
      ;;
  esac
  (
    umask 077
    printf 'HALTER_CLOUD=%s\nHALTER_SERVER_NAME=%s\n%s\n' "$cloud" "$name" "$settings_lines" >"$settings"
  )
fi

(cd "$repo/python" && uv run harbor auth login --no-browser)
# Harbor Hub refuses every upload until the account has claimed a username, and without uploads
# halter-end-batch keeps the server. This asks Harbor the same question its upload does.
until (cd "$repo/python" && uv run python -c '
import asyncio
from harbor.api.client import create_client
from harbor.auth.organization_selection import resolve_owner_organization
async def owner():
    async with create_client(require_auth=True) as client:
        await resolve_owner_organization(client, None)
asyncio.run(owner())' >/dev/null 2>&1); do
  read -rp "Claim a Harbor username at https://hub.harborframework.com/onboarding/username, then press Enter: " _
done
# Signed-in pulls get twice the anonymous limit, and Terminal-Bench alone has 89 images.
read -rp "Docker Hub user name (leave empty to pull without signing in): " docker_user
if [ -n "$docker_user" ]; then
  docker login --username "$docker_user"
fi

echo "Server ready. Settings for halter-end-batch are in $settings."
