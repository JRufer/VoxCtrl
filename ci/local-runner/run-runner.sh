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
# Two builds may run at once (job-started.sh), so each gets at most this.
cpus="${RUNNER_CPUS:-10}"
memory="${RUNNER_MEMORY:-20g}"

extra=()
# The Android build reads the SDK already on this computer, read-only.
if [[ "$slug" == voxctrl-keys* && -d "${ANDROID_SDK_HOST:-$HOME/Android/Sdk}" ]]; then
  extra+=(-v "${ANDROID_SDK_HOST:-$HOME/Android/Sdk}:/opt/android-sdk:ro")
fi

# Stopping the service stops the container too, taking its job with it.
trap 'docker stop -t 30 "runner-$slug" >/dev/null 2>&1; exit 0' TERM INT

while true; do
  # Needs `gh` logged in with the repo scope, as an admin of the repository.
  if ! token="$(gh api -X POST "repos/$repo/actions/runners/registration-token" --jq .token)"; then
    echo "could not get a registration token for $repo; retrying in 60 s" >&2
    sleep 60
    continue
  fi
  # No --privileged, no Docker socket, no home folder: only the cache
  # volume (and, for Keys, the SDK read-only).
  RUNNER_TOKEN="$token" docker run --rm \
    --name "runner-$slug" \
    --cpus "$cpus" --memory "$memory" --pids-limit 8192 \
    -e REPO_URL="https://github.com/$repo" \
    -e RUNNER_TOKEN \
    -e RUNNER_NAME="main-$slug-$(date +%s)" \
    -e RUNNER_LABELS="$label" \
    -v "runner-cache-$slug:/cache" \
    -v "runner-lock:/lock" \
    "${extra[@]}" \
    "$image" &
  wait $! || sleep 10
done
