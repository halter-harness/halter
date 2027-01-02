#!/usr/bin/env bash
# Run every job of one or more experiments on a rented server, then keep the jobs and delete the
# server.
#
# Usage, as root on a server that scripts/server-setup.sh got ready:
#   scripts/run-batch.sh --hours N experiments/<experiment folder> [more experiment folders]
#
# N is the most hours the batch may run once its builds and downloads are done. A deadline timer
# then stops it and runs halter-end-batch, so a batch that hangs or keeps failing is not billed
# for long, unless the batch's own halter-end-batch has started by then. Give a little more than
# the batch should take. Starting a batch again replaces the deadline an earlier start set.
#
# The experiments run one after another, in the order given. It first asks for each model key
# their profiles read that this server doesn't hold yet, and lists each key's models at its host,
# so a key the host refuses, or a host it can't reach, stops the batch before anything is built. For
# a comparison, a run graded twice or a measurement with arms it then builds each Halter commit the
# plan names as a static binary and downloads the datasets it runs. The jobs are planned here, so a
# plan that can't run is refused before anything
# starts. Then the batch starts itself again as a systemd unit, so it keeps going when
# the SSH session ends or Ctrl+C is pressed, and a deadline timer ends the batch if it hangs.
# Each job runs, then gets its one resume, which also runs again the trials a crashed run cut
# off. A crashed resume's cut-off trials are left for a person, and the watch counts them. The
# tries of a run graded twice are then graded again by halter-second-grades, and the findings of
# inspectors, when their plan names a judge, are judged by halter-inspector-results after each half
# of their tasks. Every 10 minutes a watch counts the running job, and when two checks in a row find its setup broken
# it stops the batch and ends it. A run on the held-out split is a confirm: the
# batch also asks for the judge's Anthropic key, kept apart from the arms' keys, and once the
# confirm's jobs end, halter-judge-passes reads their passing tries. Its verdicts go to the
# experiment's folder and, as analysis.md, into each of the confirm's job folders, since that is a
# job file Harbor Hub uploads and the server's own copy goes when the server does. Then
# halter-end-batch uploads every job to Harbor Hub and deletes the server.
# Follow it with: journalctl -u halter-batch -f
# See the watch's checks with: journalctl -u halter-watch -n 40 --no-pager

set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
settings=/root/.config/halter/server.env
model_settings=/root/.config/halter/model.env
judge_settings=/root/.config/halter/judge.env
judge_work="$repo/judge-work"
end_batch="$repo/python/.venv/bin/halter-end-batch"
jobs="$repo/jobs"
commands_file="$repo/job-files/batch-commands.txt"
# Held by whichever of the batch, the watch and the deadline ends the batch, for as long as its
# halter-end-batch runs, so the others leave that upload alone. The lock goes with the process,
# so one that dies part way leaves the deadline free to end the batch.
ending_lock="$repo/job-files/batch-ending.lock"
# Names the job the batch runs now, for the watch.
current_job="$repo/job-files/current-job"
# Written by a watch check that found a problem, so the next check can tell it is a second one.
watch_problem="$repo/job-files/watch-problem"
builds="$repo/builds"
datasets="$repo/datasets"
usage="Usage: $0 --hours N experiments/<experiment folder> [more experiment folders]"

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

# Every key the experiments read, listed at its host with one free call, so a key the host
# refuses stops the batch here and not in its first trials.
check_keys() {
  local files=()
  if [ -s "$model_settings" ]; then
    files+=(--settings "$model_settings")
  fi
  if [ -s "$judge_settings" ]; then
    files+=(--judge-settings "$judge_settings")
  fi
  if ! (cd "$repo/python" && uv run python -m halter_harness.key_check "${files[@]}" "$@"); then
    echo "A key was not taken. Delete its line from $model_settings, or from $judge_settings for" >&2
    echo "the judge's, then start the batch again to be asked for a new one." >&2
    exit 1
  fi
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
  check_keys "$@"
  for experiment in "$@"; do
    fetch_inputs "${needs_of[$experiment]}"
    planned="$(cd "$repo/python" && uv run halter-plan-jobs "$experiment" "${fetched_options[@]}")"
    run_lines="$(sed -n 's/^  \(run\|resume\|grade\): *//p' <<<"$planned")"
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

# At the deadline, or when the watch gives up, the batch may still be writing job files. It and
# every trial's sandbox are stopped first, so nothing changes between halter-end-batch's key
# search and its uploads. A batch another has begun to end is left alone, since stopping it
# would cut an upload part way. The single quotes leave $0 and $@ for the inner shells. The cloud
# key is read only for halter-end-batch.
stop_then_end='status=0; flock --nonblock --conflict-exit-code 75 "$HALTER_ENDING_LOCK" /bin/sh -c '"'"'systemctl stop halter-batch; docker ps --quiet | xargs --no-run-if-empty docker kill >/dev/null; set -a; . "$HALTER_SETTINGS"; set +a; exec "$0" "$@"'"'"' "$0" "$@" || status=$?; if [ "$status" -eq 75 ]; then echo "The batch is already ending"; exit 0; fi; exit "$status"'
# The watch counts the running job, and ends the batch only on its second problem in a row. It
# leaves alone a batch that is not running, since then the batch has ended or someone stopped it
# to act by hand. A check that fails ends with its own status, so systemd shows the unit failed.
watch_then_end='if ! systemctl is-active --quiet halter-batch; then exit 0; fi; status=0; "$HALTER_PYTHON" -m halter_harness.batch_watch "$HALTER_CURRENT_JOB" "$HALTER_WATCH_PROBLEM" || status=$?; if [ "$status" -ne 3 ]; then exit "$status"; fi; '"$stop_then_end"

# Each start sets its own deadline, N hours from now, in place of any an earlier start left.
start_batch() {
  local hours="$1"
  if systemctl is-active --quiet halter-batch.service; then
    echo "A batch is running already. Stop it with: systemctl stop halter-batch" >&2
    exit 1
  fi
  if systemctl is-active --quiet halter-deadline.service; then
    echo "The last deadline's halter-end-batch is running now, so no batch can start" >&2
    exit 1
  fi
  if systemctl is-active --quiet halter-watch.service; then
    echo "The watch is checking or ending the last batch now, so no batch can start" >&2
    exit 1
  fi
  systemctl stop halter-deadline.timer halter-watch.timer 2>/dev/null || true
  mkdir -p "$(dirname "$ending_lock")"
  rm -f "$current_job" "$watch_problem"
  # The scripts' own $ words are for /bin/sh, so systemd is told not to expand them.
  local ending=(--expand-environment=no --setenv=HALTER_ENDING_LOCK="$ending_lock"
    --setenv=HALTER_SETTINGS="$settings")
  systemd-run --collect --unit halter-deadline --setenv=HOME=/root --on-active="${hours}h" \
    "${ending[@]}" /bin/sh -c "$stop_then_end" "$end_batch" "${key_search[@]}" "$jobs"
  systemd-run --collect --unit halter-watch --setenv=HOME=/root --on-active=10m \
    --on-unit-active=10m "${ending[@]}" \
    --setenv=HALTER_PYTHON="$repo/python/.venv/bin/python" \
    --setenv=HALTER_CURRENT_JOB="$current_job" --setenv=HALTER_WATCH_PROBLEM="$watch_problem" \
    /bin/sh -c "$watch_then_end" "$end_batch" "${key_search[@]}" "$jobs"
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
  local commands index command words job status started died
  mapfile -t commands <"$commands_file"
  for index in "${!commands[@]}"; do
    command="${commands[$index]}"
    # Split on spaces: halter-plan-jobs writes paths without spaces.
    read -ra words <<<"$command"
    if [ "${words[0]}" = halter-judge-passes ]; then
      rm -f "$current_job"
      run_judge "${words[@]}"
      continue
    fi
    # Only this server holds the images and tasks the tries are graded with. A grading that fails
    # is named and the batch goes on, since it can run again from the jobs on Harbor Hub. So it
    # does when the inspectors of a half can't all be judged.
    case "${words[0]}" in
      halter-second-grades | halter-inspector-results)
        rm -f "$current_job"
        echo "== ${words[*]}"
        uv run "${words[@]}" </dev/null || echo "== ${words[0]} did not finish its work"
        continue
        ;;
    esac
    # A run line names its job only by its job file, and the resume line after it names the
    # same job's folder.
    job="$(sed -n 's/.*--job-path \([^ ]*\).*/\1/p' <<<"$command")"
    if [ -z "$job" ]; then
      job="$(sed -n 's/.*--job-path \([^ ]*\).*/\1/p' <<<"${commands[index + 1]:-}")"
    fi
    printf '%s\n' "$job" >"$current_job"
    if [ "${words[1]}" = job ]; then
      uv run python -m halter_harness.unstarted_trials "$job" </dev/null || true
    fi
    echo "== ${words[*]}"
    # A job that fails as a whole is named and the batch goes on, since the jobs that did run
    # are still worth keeping and the server is billed by the hour.
    status=0
    started="$(date +%s)"
    uv run "${words[@]}" </dev/null || status=$?
    if [ "$status" -ne 0 ]; then
      died="$(date +%s)"
      echo "== failed with status $status: $command"
      # A run that dies part way can leave its sandboxes running and cuts off the trials it was
      # running. The sandboxes go first, since nothing else runs beside the batch, so the job's
      # resume, next and alone, runs those trials again once they are cleared.
      if [ "${words[1]}" = run ]; then
        docker ps --quiet | xargs --no-run-if-empty docker kill >/dev/null || true
        uv run python -m halter_harness.cut_off_trials "$job" --started "$started" \
          --died "$died" </dev/null || true
      fi
    fi
  done
  rm -f "$current_job"
  status=0
  (
    set -a
    . "$settings"
    exec flock --nonblock --conflict-exit-code 75 "$ending_lock" \
      "$end_batch" "${key_search[@]}" "$jobs"
  ) || status=$?
  if [ "$status" -eq 75 ]; then
    echo "== the watch or the deadline is ending the batch"
    return
  fi
  return "$status"
}

if [ "${HALTER_BATCH_UNIT:-}" = 1 ]; then
  set_key_search
  run_batch
  exit
fi
if [ "${1:-}" != --hours ] || ! [[ "${2:-}" =~ ^[1-9][0-9]*$ ]]; then
  echo "$usage" >&2
  echo "N is the batch's limit in whole hours, such as --hours 12" >&2
  exit 1
fi
hours="$2"
shift 2
experiments=()
for folder in "$@"; do
  if [ ! -d "$folder" ]; then
    echo "$usage" >&2
    exit 1
  fi
  experiments+=("$(realpath "$folder")")
done
if [ "${#experiments[@]}" -eq 0 ]; then
  echo "$usage" >&2
  exit 1
fi
plan_batch "${experiments[@]}"
set_key_search
start_batch "$hours"
