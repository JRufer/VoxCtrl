# Local build runner

GitHub Actions jobs for VoxCtrl and VoxCtrl Keys can run on a computer of
your own instead of GitHub's machines. With warm caches they are much
faster there. GitHub's hosted runners have 4 cores and start every job from
a cold cache.

## What runs here, and what never does

A job goes to this runner only when **all** of these are true:

- the repository variable `LOCAL_RUNNER` is `on`
- the run is a push to one of the repository's own branches, or a pull
  request whose branch is in the repository itself
- the job is one the workflows route here

Everything else stays on GitHub: pull requests from forks, master's and
main's release builds (what users download is never built on a personal
machine), Windows, the Ubuntu 24.04 WebGPU AppImage, the server image, Keys'
signed release, and the emulator checks.

| Repository | Jobs routed here |
|---|---|
| VoxCtrl | CI: `cargo check (ubuntu-22.04)`, `cargo test`. Release on develop: `Build linux-vulkan` |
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
  SDK read-only for Keys. CPU and memory are capped (`RUNNER_CPUS`, default
  12, and `RUNNER_MEMORY`, default 32g).
- **One build at a time.** Both repositories' runners share a lock
  (`job-started.sh`, on the `runner-lock` volume). A job that finds another
  building waits for it to finish, and that wait counts towards the job's
  timeout.
- **Ubuntu 22.04 inside.** That's the same release as the hosted
  `ubuntu-22.04` runner, so an AppImage built here starts on the same
  distributions.

What persists between jobs is the `runner-cache-<repo>` volume: Rust
toolchains and crates, sccache's compiled objects (up to 60 GB), Gradle's
caches, and the JDK and Node that setup-java and setup-node fetch. Delete it
to start clean: `docker volume rm runner-cache-voxctrl`.

## Install

You need Docker usable without sudo, and `gh` logged in as an admin of the
repositories with the `repo` scope. `run-runner.sh` uses `gh` to get a
registration token for each job.

```sh
docker build -t voxctrl-runner:latest ci/local-runner
mkdir -p ~/.local/share/voxctrl-runner ~/.config/systemd/user
cp ci/local-runner/run-runner.sh ~/.local/share/voxctrl-runner/
cp ci/local-runner/voxctrl-runner@.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now voxctrl-runner@VoxCtrl voxctrl-runner@voxctrl-keys
loginctl enable-linger "$USER"   # keep them running when you're logged out
```

Then set `LOCAL_RUNNER` to `on` in both repositories. The runners appear
under Settings → Actions → Runners as `main-voxctrl-…` and
`main-voxctrl-keys-…`, with the label `main-local`. Each one is replaced
after every job.

Logs: `journalctl --user -u voxctrl-runner@VoxCtrl -f`. To update the
runner, raise `RUNNER_VERSION` and its checksum in the Dockerfile, then
rebuild the image. Ephemeral runners are started with `--disableupdate`, so
the version stays where you set it.
