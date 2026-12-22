#!/usr/bin/env bash
# Runs at the start of every job (ACTIONS_RUNNER_HOOK_JOB_STARTED). All the
# runners on this computer share the /lock volume, which holds BUILD_SLOTS
# locks (default 2): at most that many jobs build at once, and the next one
# waits here. The wait counts towards the job's timeout-minutes.
set -euo pipefail
slots="${BUILD_SLOTS:-2}"
announced=false
while true; do
  for ((i = 0; i < slots; i++)); do
    exec 9>"/lock/job.$i"
    if flock -n 9; then
      # Keeps the lock until the container exits. The empty tracking id
      # stops the runner from ending this process when the hook finishes.
      RUNNER_TRACKING_ID="" setsid sleep infinity </dev/null >/dev/null 2>&1 &
      exit 0
    fi
    exec 9>&-
  done
  if [[ "$announced" == false ]]; then
    echo "$slots builds are already running on this computer; waiting for one to finish."
    announced=true
  fi
  sleep 5
done
