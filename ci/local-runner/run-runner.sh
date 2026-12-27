#!/usr/bin/env bash
# Keeps one ephemeral runner waiting for jobs from one repository: start a
# container, let it take a job and exit, start the next. Run by
# voxctrl-runner@.service; see README.md.
#
#   run-runner.sh JRufer/VoxCtrl          Ubuntu 22.04, label main-local
#   run-runner.sh JRufer/VoxCtrl noble    Ubuntu 24.04, label main-local-noble
#   run-runner.sh JRufer/VoxCtrl.2        a second 22.04 runner for the same
#                                         repository, so two of its jobs can
#                                         build at once
#
# Settings, from the environment (the units read ~/.config/voxctrl-runner.env):
#   RUNNER_CPUS, RUNNER_MEMORY  limits for each container (default 10, 20g)
#   BUILD_SLOTS                 builds at once on this computer (default 2)
#   RUNNER_HOST                 start of each runner's name (default: hostname),
#                               and its host-<name> label: the workflows ask
#                               for host-main, so only that computer builds
#   FALLBACK_FOR                another computer's RUNNER_HOST. While that
#                               computer has a runner online with the same
#                               label, this one stands down, and an idle one
#                               of ours is removed when it comes back: jobs
#                               go to it, and come here only while it is off,
#                               or once one has waited FALLBACK_AFTER seconds
#                               (default 300) for it.
#   FALLBACK_FOR_NOBLE          the same for the Ubuntu 24.04 runner only, in
#                               place of FALLBACK_FOR when it is set (empty:
#                               this computer comes first for that label).
set -euo pipefail

repo="$1"
flavour="${2:-}"
instance=""
if [[ "$repo" =~ ^(.+)\.([0-9]+)$ ]]; then
  repo="${BASH_REMATCH[1]}"
  instance="-${BASH_REMATCH[2]}"
fi
# Names the container and its cache volume. Each runner has its own cache:
# two sccache servers must not share one directory.
slug="$(basename "${repo,,}")"
image="${RUNNER_IMAGE:-voxctrl-runner:latest}"
label="main-local"
if [[ "$flavour" == "noble" ]]; then
  image="${RUNNER_IMAGE_NOBLE:-voxctrl-runner:noble}"
  label="main-local-noble"
  slug="$slug-noble"
fi
slug="$slug$instance"
cpus="${RUNNER_CPUS:-10}"
memory="${RUNNER_MEMORY:-20g}"
slots="${BUILD_SLOTS:-2}"
host="${RUNNER_HOST:-$(hostname -s)}"
host="${host,,}"
primary="${FALLBACK_FOR:-}"
if [[ "$flavour" == "noble" && -n "${FALLBACK_FOR_NOBLE+set}" ]]; then
  primary="$FALLBACK_FOR_NOBLE"
fi
primary="${primary,,}"
patience="${FALLBACK_AFTER:-300}"
container="runner-$slug"

extra=()
# The Android build reads the SDK already on this computer, read-only.
if [[ "$slug" == voxctrl-keys* && -d "${ANDROID_SDK_HOST:-$HOME/Android/Sdk}" ]]; then
  extra+=(-v "${ANDROID_SDK_HOST:-$HOME/Android/Sdk}:/opt/android-sdk:ro")
fi

# Whether the primary computer has a runner online with this label.
primary_online() {
  [[ -n "$primary" ]] || return 1
  local n
  n="$(gh api "repos/$repo/actions/runners?per_page=100" --jq \
    "[.runners[] | select(.status == \"online\" and (.name | ascii_downcase | startswith(\"$primary-\")) and any(.labels[]; .name == \"$label\"))] | length" \
    2>/dev/null)" || return 1
  [[ "$n" -gt 0 ]]
}

# Whether a job for this label has been queued longer than FALLBACK_AFTER:
# the primary is up but busy, so this computer helps out.
job_waiting_too_long() {
  local cutoff run
  cutoff="$(date -u -d "-$patience seconds" +%Y-%m-%dT%H:%M:%SZ)"
  for run in $(gh api "repos/$repo/actions/runs?status=queued&per_page=20" --jq '.workflow_runs[].id' 2>/dev/null) \
             $(gh api "repos/$repo/actions/runs?status=in_progress&per_page=20" --jq '.workflow_runs[].id' 2>/dev/null); do
    if [[ "$(gh api "repos/$repo/actions/runs/$run/jobs?per_page=100" --jq \
      "[.jobs[] | select(.status == \"queued\" and .created_at < \"$cutoff\" and (.labels | index(\"$label\")))] | length" \
      2>/dev/null || echo 0)" -gt 0 ]]; then
      return 0
    fi
  done
  return 1
}

# Whether this computer should stay out of the way. The primary has no runner
# for some seconds between two jobs, so it counts as gone only if a second
# look finds none either.
stand_aside() {
  [[ -n "$primary" ]] || return 1
  primary_online || { pause 30; primary_online; } || return 1
  ! job_waiting_too_long
}

# While our runner waits for a job, remove it if the primary comes back.
# A runner that has started a job is left to finish it.
stand_down_when_primary_returns() {
  local name="$1"
  while sleep 60; do
    stand_aside || continue
    local runner
    runner="$(gh api "repos/$repo/actions/runners?per_page=100" --jq \
      ".runners[] | select(.name == \"$name\") | \"\(.id) \(.busy)\"" 2>/dev/null)" || continue
    [[ -n "$runner" ]] || continue
    if [[ "${runner#* }" == "false" ]]; then
      # GitHub refuses to delete a runner that has just taken a job; then the
      # container must be left alone too.
      gh api -X DELETE "repos/$repo/actions/runners/${runner%% *}" >/dev/null 2>&1 || continue
      echo "$primary is back; removed idle runner $name"
      docker stop -t 10 "$container" >/dev/null 2>&1 || true
      return
    fi
  done
}

# Stopping the service stops the container too, taking its job with it.
# The units set KillMode=mixed: systemd would otherwise signal this `docker
# stop` as well, and the container would live on, still online at GitHub, so
# the other computer would never take over.
trap 'docker stop -t 30 "$container" >/dev/null 2>&1 || true; exit 0' TERM INT

# A plain `sleep` holds the trap back until it ends; `wait` does not.
pause() {
  sleep "$1" &
  wait $!
}

# An idle container left behind by a script that was killed would block the
# name. One with a job is left to finish; the loop below retries until then.
if ! docker top "$container" 2>/dev/null | grep -q Runner.Worker; then
  docker rm -f "$container" >/dev/null 2>&1 || true
fi

while true; do
  if stand_aside; then
    pause 60
    continue
  fi
  # Needs `gh` logged in with the repo scope, as an admin of the repository.
  if ! token="$(gh api -X POST "repos/$repo/actions/runners/registration-token" --jq .token)"; then
    echo "could not get a registration token for $repo; retrying in 60 s" >&2
    pause 60
    continue
  fi
  name="$host-$slug-$(date +%s)"
  # No --privileged, no Docker socket, no home folder: only the cache
  # volume (and, for Keys, the SDK read-only).
  RUNNER_TOKEN="$token" docker run --rm \
    --name "$container" \
    --cpus "$cpus" --memory "$memory" --pids-limit 8192 \
    --label com.centurylinklabs.watchtower.enable=false \
    -e REPO_URL="https://github.com/$repo" \
    -e RUNNER_TOKEN \
    -e RUNNER_NAME="$name" \
    -e RUNNER_LABELS="$label,host-$host" \
    -e BUILD_SLOTS="$slots" \
    -v "runner-cache-$slug:/cache" \
    -v "runner-lock:/lock" \
    "${extra[@]}" \
    "$image" &
  pid=$!
  watcher=""
  if [[ -n "$primary" ]]; then
    stand_down_when_primary_returns "$name" &
    watcher=$!
  fi
  wait "$pid" || pause 10
  if [[ -n "$watcher" ]]; then
    kill "$watcher" 2>/dev/null || true
    wait "$watcher" 2>/dev/null || true
  fi
done
