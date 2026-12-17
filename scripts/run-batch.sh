#!/usr/bin/env bash
# Run every job of one experiment on a rented server, then keep the jobs and delete the server.
#
# Usage, as root on a server that scripts/server-setup.sh got ready:
#   scripts/run-batch.sh experiments/<experiment folder>
#
# It starts itself again as a systemd unit, so the batch keeps going when the SSH session ends
# or Ctrl+C is pressed. It also sets a deadline timer that ends the batch if it hangs. Each job
# runs, then gets its one resume, and then halter-end-batch uploads every job to Harbor Hub and
# deletes the server. Follow it with: journalctl -u halter-batch -f

set -euo pipefail

if [ "$#" -ne 1 ] || [ ! -d "$1" ]; then
  echo "Usage: $0 experiments/<experiment folder>" >&2
  exit 1
fi

repo="$(cd "$(dirname "$0")/.." && pwd)"
settings=/root/.config/halter/server.env
end_batch="$repo/python/.venv/bin/halter-end-batch"
jobs="$repo/jobs"
# Longer than any batch should take, so it only fires when one hangs.
deadline=40h

if [ "${HALTER_BATCH_UNIT:-}" != 1 ]; then
  experiment="$(realpath "$1")"
  if ! systemctl is-active --quiet halter-deadline.timer; then
    systemd-run --collect --unit halter-deadline --on-active="$deadline" --setenv=HOME=/root \
      --property=EnvironmentFile="$settings" "$end_batch" "$jobs"
  fi
  systemd-run --collect --unit halter-batch --setenv=HOME=/root --setenv=HALTER_BATCH_UNIT=1 \
    --property=EnvironmentFile="$settings" "$repo/scripts/run-batch.sh" "$experiment"
  echo "Batch started. Follow it with: journalctl -u halter-batch -f"
  exit 0
fi

export PATH="/root/.local/bin:$PATH"
cd "$repo/python"

# Each job's run line, then its resume line, in the order halter-plan-jobs prints them.
mapfile -t commands < <(uv run halter-plan-jobs "$1" | sed -n 's/^  \(run\|resume\): *//p')
if [ "${#commands[@]}" -eq 0 ]; then
  echo "halter-plan-jobs printed no job for $1" >&2
  exit 1
fi

# A job that fails as a whole is named and the batch goes on, since the jobs that did run are
# still worth keeping and the server is billed by the hour.
for command in "${commands[@]}"; do
  echo "== $command"
  # Split on spaces: halter-plan-jobs writes paths without spaces.
  read -ra words <<<"$command"
  uv run "${words[@]}" || echo "== failed with status $?: $command"
done

"$end_batch" "$jobs"
