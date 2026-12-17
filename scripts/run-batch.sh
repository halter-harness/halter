#!/usr/bin/env bash
# Run every job of one experiment on a rented server, then keep the jobs and delete the server.
#
# Usage, as root on a server that scripts/server-setup.sh got ready:
#   scripts/run-batch.sh experiments/<experiment folder> [more halter-plan-jobs options]
#
# For a comparison it first builds each Halter commit the plan names as a static binary, downloads
# the datasets of its split file, and starts Phoenix, which files every trial as it ends. The jobs
# are planned here, so a plan that can't run is refused before anything starts. Phoenix listens
# only on this machine: see it with `ssh -L 6006:localhost:6006 root@<server>`, then open
# http://localhost:6006. Then the batch starts itself again as a
# systemd unit, so it keeps going when the SSH session ends or Ctrl+C is pressed, and a deadline
# timer ends the batch if it hangs. Each job runs, then gets its one resume, and then
# halter-end-batch uploads every job to Harbor Hub and deletes the server.
# Follow it with: journalctl -u halter-batch -f

set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
settings=/root/.config/halter/server.env
model_settings=/root/.config/halter/model.env
end_batch="$repo/python/.venv/bin/halter-end-batch"
jobs="$repo/jobs"
commands_file="$repo/job-files/batch-commands.txt"
builds="$repo/builds"
datasets="$repo/datasets"
phoenix_image=arizephoenix/phoenix:version-23.0.0
# Longer than any batch should take, so it only fires when one hangs.
deadline=40h

export PATH="/root/.local/bin:/root/.cargo/bin:$PATH"

# A static build of one commit, made in a copy of the repo at that commit.
build_halter() {
  local commit="$1" machine tree
  machine="$(uname -m)"
  if [ -x "$builds/$commit/halter-linux-$machine" ]; then
    return
  fi
  tree="$(mktemp -d)"
  git -C "$repo" worktree add --quiet --detach "$tree" "$commit"
  (
    cd "$tree"
    # The copy's own rust-toolchain.toml picks the compiler, so the target goes on that one.
    rustup target add "$machine-unknown-linux-musl"
    # The TLS library compiles C code, which has to link against musl too.
    env "CC_${machine}_unknown_linux_musl=musl-gcc" \
      cargo build --release --locked -p halter-harness --target "$machine-unknown-linux-musl"
  )
  mkdir -p "$builds/$commit"
  cp "$tree/target/$machine-unknown-linux-musl/release/halter" "$builds/$commit/halter-linux-$machine"
  git -C "$repo" worktree remove --force "$tree"
}

# The builds and task folders a comparison needs, as halter-plan-jobs options in fetched_options.
fetch_inputs() {
  local needs kind first second third
  fetched_options=()
  needs="$(cd "$repo/python" && uv run python -m halter_harness.batch_inputs "$1")"
  while read -r kind first second third; do
    case "$kind" in
      build)
        build_halter "$first"
        ;;
      dataset)
        if [ ! -d "$datasets/$first" ]; then
          (cd "$repo/python" && uv run harbor download "$second@$third" -o "$datasets/$first")
        fi
        fetched_options+=(--tasks "$first" "$datasets/$first/${second#*/}")
        ;;
      "") ;;
      *)
        echo "Unknown need: $kind" >&2
        exit 1
        ;;
    esac
  done <<<"$needs"
  if grep -q '^build ' <<<"$needs"; then
    fetched_options+=(--builds "$builds")
  fi
}

# Each job's run line, then its resume line, as halter-plan-jobs prints them.
plan_batch() {
  local planned
  fetch_inputs "$1"
  planned="$(cd "$repo/python" && uv run halter-plan-jobs "$@" "${fetched_options[@]}")"
  mkdir -p "$(dirname "$commands_file")"
  sed -n 's/^  \(run\|resume\): *//p' <<<"$planned" >"$commands_file"
  if [ ! -s "$commands_file" ]; then
    echo "halter-plan-jobs printed no job" >&2
    exit 1
  fi
  # A job gets one resume. Running a batch again would give its jobs a second one.
  local job
  for job in $(sed -n 's/.*--job-path \([^ ]*\).*/\1/p' "$commands_file"); do
    if [ -e "$job" ]; then
      echo "$job already exists: this batch has run before" >&2
      exit 1
    fi
  done
}

start_phoenix() {
  if ! grep -q -- '--plugin arize-phoenix' "$commands_file"; then
    return
  fi
  if [ -z "$(docker ps --quiet --filter name=^halter-phoenix$)" ]; then
    docker run --detach --name halter-phoenix --restart unless-stopped \
      --publish 127.0.0.1:6006:6006 "$phoenix_image"
  fi
}

start_batch() {
  if ! systemctl is-active --quiet halter-deadline.timer; then
    systemd-run --collect --unit halter-deadline --on-active="$deadline" --setenv=HOME=/root \
      --property=EnvironmentFile="$settings" "$end_batch" "$jobs"
  fi
  # The cloud key stays out of the batch's own environment: only halter-end-batch reads it. The
  # model key is the one the batch needs, for the agents it hands it to.
  local model_key=()
  if [ -s "$model_settings" ]; then
    model_key=(--property=EnvironmentFile="$model_settings")
  fi
  systemd-run --collect --unit halter-batch --setenv=HOME=/root --setenv=HALTER_BATCH_UNIT=1 \
    "${model_key[@]}" "$repo/scripts/run-batch.sh"
  echo "Batch started. Follow it with: journalctl -u halter-batch -f"
}

run_batch() {
  cd "$repo/python"
  local command words job
  # Each command reads nothing, so it cannot take lines meant for this loop.
  while read -r command; do
    # Split on spaces: halter-plan-jobs writes paths without spaces.
    read -ra words <<<"$command"
    if [ "${words[1]}" = job ]; then
      job="$(sed -n 's/.*--job-path \([^ ]*\).*/\1/p' <<<"$command")"
      uv run python -m halter_harness.unstarted_trials "$job" </dev/null || true
    fi
    echo "== $command"
    # A job that fails as a whole is named and the batch goes on, since the jobs that did run
    # are still worth keeping and the server is billed by the hour.
    uv run --group phoenix "${words[@]}" </dev/null || echo "== failed with status $?: $command"
  done <"$commands_file"
  (
    set -a
    . "$settings"
    exec "$end_batch" "$jobs"
  )
}

if [ "${HALTER_BATCH_UNIT:-}" = 1 ]; then
  run_batch
  exit
fi
if [ "$#" -lt 1 ] || [ ! -d "$1" ]; then
  echo "Usage: $0 experiments/<experiment folder> [more halter-plan-jobs options]" >&2
  exit 1
fi
plan_batch "$(realpath "$1")" "${@:2}"
start_phoenix
start_batch
