#!/usr/bin/env bash
# Runs at the start of every job (ACTIONS_RUNNER_HOOK_JOB_STARTED). Both
# repositories' runners share the /lock volume, so only one job builds at a
# time on this computer; the other waits here. The wait counts towards the
# job's timeout-minutes.
set -euo pipefail
exec 9>/lock/job.lock
if ! flock -n 9; then
  echo "Another build is running on this computer; waiting for it to finish."
  flock 9
fi
# Keeps the lock until the container exits. The empty tracking id stops the
# runner from ending this process when the hook finishes.
RUNNER_TRACKING_ID="" setsid sleep infinity </dev/null >/dev/null 2>&1 &
