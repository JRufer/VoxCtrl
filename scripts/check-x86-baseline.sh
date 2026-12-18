#!/usr/bin/env bash
# Fail when a shipped x86-64 binary holds AVX-512 instructions.
#
# Release builds pin ggml to AVX2 + FMA + F16C (.cargo/config.toml). When a
# build script ignores that pin, ggml compiles for the CI runner's CPU, and a
# runner with AVX-512 produces a binary that dies with SIGILL on most AMD and
# Intel desktop CPUs: whisper.cpp in v0.8.0/0.8.1, the Cohere sidecar in
# 1.0.43. A binary built against the baseline has no zmm registers at all.
#
# Usage: scripts/check-x86-baseline.sh BINARY...
set -euo pipefail

status=0
for bin in "$@"; do
  if [ ! -f "$bin" ]; then
    echo "error: $bin not found" >&2
    status=1
    continue
  fi
  count=$(objdump -d --no-show-raw-insn "$bin" | grep -c '%zmm' || true)
  if [ "$count" -gt 0 ]; then
    echo "error: $bin has $count AVX-512 (zmm) instructions; it would crash with SIGILL on CPUs without AVX-512" >&2
    status=1
  else
    echo "ok: $bin has no AVX-512 instructions"
  fi
done
exit $status
