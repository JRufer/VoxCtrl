#!/usr/bin/env bash
# Registers an ephemeral runner, runs exactly one job, and exits. The
# container is then removed (docker run --rm), so nothing a job leaves behind
# reaches the next one except what is on /cache.
set -euo pipefail

: "${REPO_URL:?}" "${RUNNER_TOKEN:?}" "${RUNNER_NAME:?}"
labels="${RUNNER_LABELS:-main-local}"

# First run on a fresh cache volume: rustup itself. Toolchains are added by
# the workflows (dtolnay/rust-toolchain, rustup target add) and kept.
if [[ ! -x "$CARGO_HOME/bin/rustup" ]]; then
  rustup-init -y --no-modify-path --profile minimal --default-toolchain stable
fi
mkdir -p "$SCCACHE_DIR" "$GRADLE_USER_HOME" "$RUNNER_TOOL_CACHE"

./config.sh --unattended --ephemeral --disableupdate \
  --url "$REPO_URL" --token "$RUNNER_TOKEN" \
  --name "$RUNNER_NAME" --labels "$labels" --work /tmp/_work
unset RUNNER_TOKEN

exec ./run.sh
