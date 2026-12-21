# A GitHub Actions runner for one job, on Ubuntu 22.04 by default: the same
# release as the `ubuntu-22.04` hosted runner, so an AppImage built here
# starts on the same distributions as one built by GitHub. Built a second time
# with --build-arg BASE=ubuntu:24.04 for the WebGPU AppImage, which needs
# 24.04 as its hosted runner does. See README.md.
ARG BASE=ubuntu:22.04
FROM ${BASE}

ARG RUNNER_VERSION=2.339.1
ARG RUNNER_SHA256=54f810059f43463d2caf9d57fec2fc04fab8f57fd207c6d77be57ff7f07ba11f
ARG SCCACHE_VERSION=0.22.0
ARG SCCACHE_SHA256=4b3f16ecc0fb2062961848ec79443fe1a925be80b9d1f9a6985a4fbd839e357c
ARG RUSTUP_VERSION=1.28.2
ARG RUSTUP_SHA256=20a06e644b0d9bd2fbdbfd52d42540bdde820ea7df86e92e533c073da0cdd43c

ENV DEBIAN_FRONTEND=noninteractive

# What the hosted image has that the workflows use without installing, and
# the packages they do install (installed again by the job, quickly, since
# they are already here).
RUN apt-get update -q && apt-get install -y --no-install-recommends \
      ca-certificates curl wget git jq zstd unzip zip xz-utils file sudo \
      gnupg lsb-release python3 build-essential pkg-config cmake ninja-build \
      clang libclang-dev \
      libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
      libssl-dev libasound2-dev libspeechd-dev libxdo-dev patchelf \
      squashfs-tools espeak-ng xvfb xauth \
    && rm -rf /var/lib/apt/lists/*

# The runner refuses to run as root. Passwordless sudo, as on the hosted
# runner, for the workflows' apt-get steps.
RUN useradd -m -u 1001 -s /bin/bash runner \
    && echo 'runner ALL=(ALL) NOPASSWD:ALL' > /etc/sudoers.d/runner

RUN mkdir /actions-runner && cd /actions-runner \
    && curl -fsSLo runner.tgz "https://github.com/actions/runner/releases/download/v${RUNNER_VERSION}/actions-runner-linux-x64-${RUNNER_VERSION}.tar.gz" \
    && echo "${RUNNER_SHA256}  runner.tgz" | sha256sum -c - \
    && tar xzf runner.tgz && rm runner.tgz \
    && ./bin/installdependencies.sh \
    && chown -R runner:runner /actions-runner

RUN curl -fsSLo /tmp/sccache.tgz "https://github.com/mozilla/sccache/releases/download/v${SCCACHE_VERSION}/sccache-v${SCCACHE_VERSION}-x86_64-unknown-linux-musl.tar.gz" \
    && echo "${SCCACHE_SHA256}  /tmp/sccache.tgz" | sha256sum -c - \
    && tar xzf /tmp/sccache.tgz -C /tmp \
    && install -m 755 /tmp/sccache-v${SCCACHE_VERSION}-x86_64-unknown-linux-musl/sccache /usr/local/bin/sccache \
    && rm -rf /tmp/sccache*

RUN curl -fsSLo /usr/local/bin/rustup-init "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/x86_64-unknown-linux-gnu/rustup-init" \
    && echo "${RUSTUP_SHA256}  /usr/local/bin/rustup-init" | sha256sum -c - \
    && chmod 755 /usr/local/bin/rustup-init

# Everything that should outlive a job lives on the /cache volume: Rust
# toolchains and the crate registry, compiled objects (sccache), Gradle's
# caches, and the tools setup-java and setup-node download.
ENV CARGO_HOME=/cache/cargo \
    RUSTUP_HOME=/cache/rustup \
    GRADLE_USER_HOME=/cache/gradle \
    RUNNER_TOOL_CACHE=/cache/toolcache \
    AGENT_TOOLSDIRECTORY=/cache/toolcache \
    SCCACHE_DIR=/cache/sccache \
    SCCACHE_CACHE_SIZE=60G \
    RUSTC_WRAPPER=sccache \
    CMAKE_C_COMPILER_LAUNCHER=sccache \
    CMAKE_CXX_COMPILER_LAUNCHER=sccache \
    CARGO_INCREMENTAL=0 \
    ANDROID_HOME=/opt/android-sdk \
    ANDROID_SDK_ROOT=/opt/android-sdk \
    PATH=/cache/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

# Owned by the runner user, so new named volumes mounted here are too.
RUN mkdir -p /cache /lock && chown runner:runner /cache /lock

COPY entrypoint.sh /entrypoint.sh
# At most BUILD_SLOTS (2) jobs build at once on this computer, across all runners.
COPY job-started.sh /job-started.sh
ENV ACTIONS_RUNNER_HOOK_JOB_STARTED=/job-started.sh
USER runner
WORKDIR /actions-runner
ENTRYPOINT ["/entrypoint.sh"]
