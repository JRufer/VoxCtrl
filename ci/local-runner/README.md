# Local build runner

GitHub Actions jobs for VoxCtrl and VoxCtrl Keys can run on a computer of
your own instead of GitHub's machines. With warm caches they are much
faster there. GitHub's hosted runners have 4 cores and start every job from
a cold cache.

## What runs here, and what never does

A job goes to this runner only when **all** of these are true:

- the repository variable `LOCAL_RUNNER` is `on`
- the run is a push to one of the repository's own branches, one started by
  hand, or a pull request whose branch is in the repository itself
- the job is one the workflows route here

Jobs ask for the label `host-main` too, which only the desktop `main` has, so
no other computer's runners take them.

Everything else stays on GitHub: pull requests from forks, Windows, the jobs
that need Docker (the server image, the AUR packages, the Qwen3-TTS check),
Keys' signed release (the job holds the signing key), and Keys' emulator
checks. VoxCtrl's Linux release builds run here, but the job that signs and
publishes them, with the update-signing key, runs on GitHub.

| Repository | Jobs routed here |
|---|---|
| VoxCtrl | CI: `cargo check (ubuntu-22.04)`, `cargo test`, `Frontend type check`. Phonon check. Release, on every branch: `Build linux-vulkan`, and `Build linux-vulkan-webgpu` on the Ubuntu 24.04 runner |
| voxctrl-keys | CI: `Test and build` |

Turn it off with `LOCAL_RUNNER` set to anything else, or deleted (repository
Settings → Secrets and variables → Actions → Variables). Do that whenever
this computer will be off. A job routed here waits in the queue until a
runner takes it, for up to a day, and GitHub has no fallback to its own
machines.

## Safety

The repositories are public, so these are the guards:

- **Approval for outside contributors.** Settings → Actions → General →
  "Require approval for all outside collaborators". A fork's pull request can
  change the workflows, so check what it changes before you approve it.
- **A new container for every job.** `run-runner.sh` registers an
  *ephemeral* runner. It takes one job, exits, and its container is
  removed. The container gets no Docker socket, no `--privileged` and no
  folder from your home. It gets only its cache volume, plus the Android
  SDK read-only for Keys. CPU and memory are capped per container
  (`RUNNER_CPUS`, default 10, and `RUNNER_MEMORY`, default 20g).
- **Two builds at a time.** All the runners share the locks in
  `job-started.sh`, on the `runner-lock` volume: at most `BUILD_SLOTS`
  (default 2) jobs build at once, so two capped builds fit beside your own
  work. A job that finds both slots taken waits, and that wait counts towards
  its timeout.
- **The Ubuntu release the job expects.** The default image is 22.04, the
  same as the hosted `ubuntu-22.04` runner, so an AppImage built here starts
  on the same distributions. A second image on 24.04 (label
  `main-local-noble`) builds the WebGPU AppImage, which needs 24.04 on
  GitHub too.

What persists between jobs is the `runner-cache-<repo>` volume (and
`runner-cache-<repo>-noble` for the 24.04 runner): Rust
toolchains and crates, sccache's compiled objects (up to 60 GB), Gradle's
caches, and the JDK and Node that setup-java and setup-node fetch. Delete it
to start clean: `docker volume rm runner-cache-voxctrl`.

## Install

You need Docker usable without sudo, and `gh` logged in as an admin of the
repositories with the `repo` scope. `run-runner.sh` uses `gh` to get a
registration token for each job.

```sh
docker build -t voxctrl-runner:latest ci/local-runner
docker build -t voxctrl-runner:noble --build-arg BASE=ubuntu:24.04 ci/local-runner
mkdir -p ~/.local/share/voxctrl-runner ~/.config/systemd/user
cp ci/local-runner/run-runner.sh ~/.local/share/voxctrl-runner/
cp ci/local-runner/voxctrl-runner@.service ci/local-runner/voxctrl-runner-noble@.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now voxctrl-runner@VoxCtrl voxctrl-runner@VoxCtrl.2 \
  voxctrl-runner@voxctrl-keys voxctrl-runner-noble@VoxCtrl
loginctl enable-linger "$USER"   # keep them running when you're logged out
```

Then set `LOCAL_RUNNER` to `on` in both repositories. The runners appear
under Settings → Actions → Runners as `main-voxctrl-…` and
`main-voxctrl-keys-…`, with the label `main-local`, and
`main-voxctrl-noble-…` with `main-local-noble`. Each also has
`host-<RUNNER_HOST>`, here `host-main`. VoxCtrl has two 22.04
runners (`voxctrl-runner@VoxCtrl` and `@VoxCtrl.2`, each with its own cache
volume) so its CI jobs and develop's linux-vulkan build can run side by side
within the two build slots. Each one is replaced
after every job.

## One computer builds

All local builds run on the desktop, `main`. Its `~/.config/voxctrl-runner.env`,
which the units read:

```sh
RUNNER_HOST=main
BUILD_SLOTS=2
RUNNER_CPUS=10
RUNNER_MEMORY=20g
```

The workflows ask for `host-main` by name. To build on another computer
instead, change that label in both repositories' workflows. To let any
computer with runners take jobs, remove it.

`run-runner.sh` can still make one computer a fallback for another
(`FALLBACK_FOR`, described at its top). That only matters for jobs that don't
name a host.

The containers carry `com.centurylinklabs.watchtower.enable=false`, so
Watchtower leaves them alone.

Logs: `journalctl --user -u voxctrl-runner@VoxCtrl -f`. To update the
runner, raise `RUNNER_VERSION` and its checksum in the Dockerfile, then
rebuild the image. Ephemeral runners are started with `--disableupdate`, so
the version stays where you set it.
