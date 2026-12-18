#!/usr/bin/env bash
# Run every job of one or more experiments on a rented server, then keep the jobs and delete the
# server.
#
# Usage, as root on a server that scripts/server-setup.sh got ready:
#   scripts/run-batch.sh experiments/<experiment folder> [more experiment folders]
#
# The experiments run one after another, in the order given. For a comparison it first builds each Halter commit the plan names as a static binary, downloads
# the datasets of its split file, asks for each model key its profiles read that this server
# doesn't hold yet, and starts Phoenix, which files every trial as it ends. The jobs
# are planned here, so a plan that can't run is refused before anything starts. Phoenix listens
# only on this machine: see it with `ssh -L 6006:localhost:6006 root@<server>`, then open
# http://localhost:6006. Harbor stops a job when Phoenix fails part way, and the job's resume runs
# the trials it cancelled. A resume runs without Phoenix, which keeps only the first attempt of a
# trial run again. Then the batch starts itself again as a systemd unit, so it keeps going when
# the SSH session ends or Ctrl+C is pressed, and a deadline timer ends the batch if it hangs.
# Each job runs, then gets its one resume. A comparison on the held-out split is a confirm: the
# batch also asks for the judge's Anthropic key, kept apart from the arms' keys, and once the
# confirm's jobs end, halter-judge-passes reads their passing tries. Its verdicts go to the
# experiment's folder and, as analysis.md, into each of the confirm's job folders, since that is a
# job file Harbor Hub uploads and the server's own copy goes when the server does. Then
# halter-end-batch uploads every job to Harbor Hub and deletes the server.
# Follow it with: journalctl -u halter-batch -f

set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
settings=/root/.config/halter/server.env
model_settings=/root/.config/halter/model.env
judge_settings=/root/.config/halter/judge.env
judge_work="$repo/judge-work"
end_batch="$repo/python/.venv/bin/halter-end-batch"
jobs="$repo/jobs"
commands_file="$repo/job-files/batch-commands.txt"
builds="$repo/builds"
datasets="$repo/datasets"
phoenix_image=arizephoenix/phoenix:version-23.0.0
# Hours each experiment adds to the deadline: longer than one experiment should take, so the
# timer only fires when a batch hangs.
deadline_hours_per_experiment=40

export PATH="/root/.local/bin:/root/.cargo/bin:$PATH"

# A static build of one commit, made in a copy of the repo at that commit. The binary is moved
# into place only when whole, so a build cut short is made again on the next run.
build_halter() {
  local commit="$1" machine target
  machine="$(uname -m)"
  target="$builds/$commit/halter-linux-$machine"
  if [ -x "$target" ]; then
    return
  fi
  (
    tree="$(mktemp -d)"
    trap 'cd /; git -C "$repo" worktree remove --force "$tree"; rm -rf "$tree"' EXIT
    git -C "$repo" worktree add --quiet --detach "$tree" "$commit"
    cd "$tree"
    # The copy's own rust-toolchain.toml picks the compiler, so the target goes on that one.
    rustup target add "$machine-unknown-linux-musl"
    # The TLS library compiles C code, which has to link against musl too.
    env "CC_${machine}_unknown_linux_musl=musl-gcc" \
      cargo build --release --locked -p halter-harness --target "$machine-unknown-linux-musl"
    mkdir -p "$builds/$commit"
    cp "target/$machine-unknown-linux-musl/release/halter" "$target.partial"
    mv "$target.partial" "$target"
  )
}

# One dataset's task folders, kept under its name and version and moved into place only when
# Harbor has downloaded all of it.
download_dataset() {
  local name="$1" version="$2" folder="$datasets/$1@$2"
  if [ -d "$folder" ]; then
    return
  fi
  rm -rf "$folder.partial"
  (cd "$repo/python" && uv run harbor download "$name@$version" -o "$folder.partial")
  mv "$folder.partial" "$folder"
}

# A key, asked for without showing it when the settings file it belongs in doesn't hold it yet,
# and kept there for later batches: model.env for an arm's key, judge.env for the judge's. Neither
# may be the cloud's key, since only halter-end-batch may read that.
ask_for_key() {
  local variable="$1" keep_in="$2" value
  if [ -s "$settings" ] && grep -q "^$variable=" "$settings"; then
    echo "$variable is read by an arm or the judge, and holds this server's cloud key" >&2
    exit 1
  fi
  if [ -s "$keep_in" ] && grep -q "^$variable=" "$keep_in"; then
    return
  fi
  read -rsp "$variable, kept on this server for these runs only (not shown): " value </dev/tty
  echo
  if [ -z "$value" ]; then
    echo "No value given for $variable" >&2
    exit 1
  fi
  (
    umask 077
    printf '%s=%s\n' "$variable" "$value" >>"$keep_in"
  )
}

# The builds and task folders one experiment's needs name, made or downloaded, as
# halter-plan-jobs options in fetched_options. Its keys were asked for before.
fetch_inputs() {
  local needs="$1" kind first second third
  fetched_options=()
  while read -r kind first second third; do
    case "$kind" in
      key | judge) ;;
      build)
        build_halter "$first"
        ;;
      dataset)
        download_dataset "$second" "$third"
        fetched_options+=(--tasks "$first" "$datasets/$second@$third/${second#*/}")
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

# The judge's line for a confirm: every job folder of the experiment, the verdicts file in its
# folder, and the seed its plan gives. The keys of both settings files are searched for in the
# jobs before any trial is sent to the judge.
judge_line() {
  local experiment="$1" seed="$2" run_lines="$3" words=(halter-judge-passes)
  mapfile -t -O 1 words < <(sed -n 's/.*--job-path \([^ ]*\).*/\1/p' <<<"$run_lines" | sort -u)
  words+=(--out "$experiment/verdicts.json" --work "$judge_work/$(basename "$experiment")")
  if [ -s "$model_settings" ]; then
    words+=(--secret-settings "$model_settings")
  fi
  words+=(--secret-settings "$judge_settings" --seed "$seed")
  echo "${words[*]}"
}

# Each job's run line, then its resume line, as halter-plan-jobs prints them, for every
# experiment in turn, with a confirm's judge line after its jobs. Every experiment's keys are
# asked for first, so nobody is left waiting on a question once the builds have started.
plan_batch() {
  local experiment planned run_lines kind first seed
  local -A needs_of
  mkdir -p "$(dirname "$commands_file")"
  : >"$commands_file"
  for experiment in "$@"; do
    needs_of[$experiment]="$(cd "$repo/python" && uv run python -m halter_harness.batch_inputs "$experiment")"
    while read -r kind first _; do
      case "$kind" in
        key) ask_for_key "$first" "$model_settings" ;;
        judge)
          if [ -e "$experiment/verdicts.json" ]; then
            echo "$experiment/verdicts.json exists: this confirm has been judged before" >&2
            exit 1
          fi
          ask_for_key ANTHROPIC_API_KEY "$judge_settings"
          ;;
      esac
    done <<<"${needs_of[$experiment]}"
  done
  for experiment in "$@"; do
    fetch_inputs "${needs_of[$experiment]}"
    planned="$(cd "$repo/python" && uv run halter-plan-jobs "$experiment" "${fetched_options[@]}")"
    run_lines="$(sed -n 's/^  \(run\|resume\): *//p' <<<"$planned")"
    if [ -z "$run_lines" ]; then
      continue
    fi
    printf '%s\n' "$run_lines" >>"$commands_file"
    seed="$(sed -n 's/^judge //p' <<<"${needs_of[$experiment]}")"
    if [ -n "$seed" ]; then
      judge_line "$experiment" "$seed" "$run_lines" >>"$commands_file"
    fi
  done
  if [ ! -s "$commands_file" ]; then
    echo "halter-plan-jobs printed no job" >&2
    exit 1
  fi
  # A job gets one resume. Running a batch again, or naming an experiment twice, would give its
  # jobs a second one.
  if [ -n "$(sed -n 's/.*--job-path \([^ ]*\).*/\1/p' "$commands_file" | sort | uniq -d)" ]; then
    echo "An experiment is named twice in this batch" >&2
    exit 1
  fi
  local job
  for job in $(sed -n 's/.*--job-path \([^ ]*\).*/\1/p' "$commands_file"); do
    if [ -e "$job" ]; then
      echo "$job already exists: this batch has run before" >&2
      exit 1
    fi
  done
}

# Whether Phoenix takes API calls within a minute, starting its container again if it stopped.
# An API path is asked, not the home page, since a Phoenix that wants a login still serves the
# home page but refuses the dataset upload the plugin makes as each job starts.
phoenix_answers() {
  docker start halter-phoenix >/dev/null 2>&1 || true
  local second
  for second in $(seq 60); do
    if curl --silent --fail --output /dev/null http://127.0.0.1:6006/v1/datasets; then
      return 0
    fi
    sleep 1
  done
  return 1
}

start_phoenix() {
  if ! grep -q -- '--plugin arize-phoenix' "$commands_file"; then
    return
  fi
  # Phoenix in Docker wants a login unless told not to. It listens only on this server, and the
  # plugin has no way to log in, so logins are switched off.
  if [ -z "$(docker ps --all --quiet --filter name=^halter-phoenix$)" ]; then
    docker run --detach --name halter-phoenix --restart unless-stopped \
      --env PHOENIX_ENABLE_AUTH=false --publish 127.0.0.1:6006:6006 "$phoenix_image"
  fi
  if ! phoenix_answers; then
    echo "Phoenix did not take API calls on 127.0.0.1:6006 within a minute." >&2
    echo "If halter-phoenix is left from an older batch, remove it: docker rm -f halter-phoenix" >&2
    exit 1
  fi
}

# halter-end-batch keeps the server, and uploads nothing, while any job file holds a model key or
# the judge's. Set once the keys are asked for, so a key given for this batch is searched for too.
set_key_search() {
  key_search=()
  if [ -s "$model_settings" ]; then
    key_search=(--secret-settings "$model_settings")
  fi
  if [ -s "$judge_settings" ]; then
    key_search+=(--secret-settings "$judge_settings")
  fi
}

# At the deadline the batch may still be writing job files. It and every trial's sandbox are
# stopped first, so nothing changes between halter-end-batch's key search and its uploads. The
# single quotes leave $0 and $@ for the inner shell.
stop_then_end='systemctl stop halter-batch; docker ps --quiet | xargs --no-run-if-empty docker kill >/dev/null; exec "$0" "$@"'

start_batch() {
  if ! systemctl is-active --quiet halter-deadline.timer; then
    systemd-run --collect --unit halter-deadline --setenv=HOME=/root \
      --on-active="$((deadline_hours_per_experiment * $#))h" \
      --property=EnvironmentFile="$settings" /bin/sh -c "$stop_then_end" \
      "$end_batch" "${key_search[@]}" "$jobs"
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

# A copy of the verdicts in each job folder the judge read, written whole or not at all, for the
# upload to carry. The words before the first option are the job folders.
file_verdicts() {
  local verdicts="$1" word
  shift
  for word in "$@"; do
    if [[ "$word" == --* ]]; then
      return
    fi
    {
      printf '# Judge verdicts\n\nhalter-judge-passes wrote this from the passing tries of every '
      printf "job of the experiment. The JSON is the experiment's verdicts.json.\n\n"
      printf '```json\n'
      cat "$verdicts"
      printf '```\n'
    } >"$word/analysis.md.partial" || return 1
    mv "$word/analysis.md.partial" "$word/analysis.md" || return 1
  done
}

# The judge reads the Anthropic key from its own settings file, which no arm is handed. It runs
# whatever happened to the jobs, since a failed job keeps the trials that did end. A judge that
# fails, or stops on an unearned try in its draw, still lets the batch end: the jobs are uploaded,
# the server is deleted, and the judge can run again on the jobs downloaded from Harbor Hub.
run_judge() {
  local verdicts status=0
  verdicts="$(sed -n 's/.* --out \([^ ]*\) .*/\1/p' <<<"$*")"
  echo "== $*"
  # The key is read as data, the way halter-end-batch's key search reads it, never run as shell
  # code, so the judge is handed exactly the value the search looks for.
  (
    ANTHROPIC_API_KEY="$(sed -n 's/^ANTHROPIC_API_KEY=//p' "$judge_settings")"
    export ANTHROPIC_API_KEY
    exec uv run "$@"
  ) </dev/null || status=$?
  # A copy that can't be written is named and the batch goes on, since the jobs are still worth
  # uploading. The judge can run again on the jobs downloaded from Harbor Hub.
  if [ -s "$verdicts" ] && ! file_verdicts "$verdicts" "${@:2}"; then
    echo "== the verdicts were not copied into every job folder, so the upload may not hold them"
  fi
  if [ "$status" -ne 0 ]; then
    echo "== the judge ended with status $status, so the confirm is not fully judged"
  fi
}

run_batch() {
  cd "$repo/python"
  local command words job
  # Each command reads nothing, so it cannot take lines meant for this loop.
  while read -r command; do
    # Split on spaces: halter-plan-jobs writes paths without spaces.
    read -ra words <<<"$command"
    if [ "${words[0]}" = halter-judge-passes ]; then
      run_judge "${words[@]}"
      continue
    fi
    if [ "${words[1]}" = job ]; then
      job="$(sed -n 's/.*--job-path \([^ ]*\).*/\1/p' <<<"$command")"
      uv run python -m halter_harness.unstarted_trials "$job" </dev/null || true
    fi
    if [[ " $command " == *" --plugin arize-phoenix "* ]] && ! phoenix_answers; then
      # The plugin calls Phoenix when a job starts and fails the job if it can't.
      read -ra words <<<"${command/ --plugin arize-phoenix/}"
      echo "== Phoenix does not take API calls, so this job runs without it"
    fi
    echo "== ${words[*]}"
    # A job that fails as a whole is named and the batch goes on, since the jobs that did run
    # are still worth keeping and the server is billed by the hour.
    uv run --group phoenix "${words[@]}" </dev/null || echo "== failed with status $?: $command"
  done <"$commands_file"
  (
    set -a
    . "$settings"
    exec "$end_batch" "${key_search[@]}" "$jobs"
  )
}

if [ "${HALTER_BATCH_UNIT:-}" = 1 ]; then
  set_key_search
  run_batch
  exit
fi
experiments=()
for folder in "$@"; do
  if [ ! -d "$folder" ]; then
    echo "Usage: $0 experiments/<experiment folder> [more experiment folders]" >&2
    exit 1
  fi
  experiments+=("$(realpath "$folder")")
done
if [ "${#experiments[@]}" -eq 0 ]; then
  echo "Usage: $0 experiments/<experiment folder> [more experiment folders]" >&2
  exit 1
fi
plan_batch "${experiments[@]}"
set_key_search
start_phoenix
start_batch "${experiments[@]}"
