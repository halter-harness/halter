#!/usr/bin/env bash
# Prepares a fresh Ubuntu 24.04 machine for the test. Usage: setup.sh <folder for everything>
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; work="$1"; mkdir -p "$work"; cd "$work"
if ! command -v docker >/dev/null; then
  # A new server is still updating itself, which holds the lock.
  echo 'DPkg::Lock::Timeout "600";' > /etc/apt/apt.conf.d/99-wait
  systemctl stop unattended-upgrades apt-daily.timer apt-daily-upgrade.timer 2>/dev/null || true
  until apt-get update -q; do sleep 5; done
  apt-get install -y -q python3-venv curl
  curl -fsSL --retry 3 https://get.docker.com | sh
fi
python3 -m venv venv
venv/bin/pip install -q agentenv-framework==0.9.1719
if [ -f "$here/benchmark.tgz" ]; then
  mkdir -p benchmark && tar xzf "$here/benchmark.tgz" -C benchmark
else
venv/bin/python - <<'P'
from huggingface_hub import snapshot_download
import os, time
for turn in range(8):
    try:
        path = snapshot_download("earakely-scale/cua-driver-bench", repo_type="dataset", revision="573d8903c3f21a56ef943b0ee6bd2befce0cd6a6", local_dir="benchmark", max_workers=4)
        break
    except Exception as failure:
        print("the download stopped, trying again:", str(failure)[:200]); time.sleep(40)
else:
    raise SystemExit("the benchmark could not be downloaded")
P
fi
rm -rf bundle; python3 "$here/build-bundle.py" benchmark bundle "$here/../code-tool"
echo "setup done"
