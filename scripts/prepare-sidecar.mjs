#!/usr/bin/env node
// Stage the freshly-built `voxctrl-llm-sidecar` binary as a Tauri sidecar so
// it gets bundled *inside* the AppImage / deb / installer next to the main app.
//
// Tauri's `externalBin` mechanism expects each sidecar to be named with the
// host target triple suffix (e.g. `voxctrl-llm-sidecar-x86_64-unknown-linux-gnu`).
// At bundle time Tauri strips the triple and drops the sidecar alongside the
// main `voxctrl` binary. Without this the sidecar is missing from packaged
// builds and the app silently falls back to a stale dev binary (or none at all).
//
// Run from beforeBuildCommand/beforeDevCommand *after* the sidecar binary has
// been compiled. The crate's build.rs writes a placeholder so plain cargo
// builds still compile; this script replaces that placeholder with the real
// binary before Tauri bundles.

import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, copyFileSync, chmodSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');

// Resolve the host target triple from rustc (e.g. "x86_64-unknown-linux-gnu").
function hostTriple() {
  const out = execFileSync('rustc', ['-vV'], { encoding: 'utf8' });
  const match = out.match(/^host:\s*(\S+)$/m);
  if (!match) {
    throw new Error('Could not determine host triple from `rustc -vV`');
  }
  return match[1];
}

const triple = hostTriple();
const isWindows = process.platform === 'win32';
const exeSuffix = isWindows ? '.exe' : '';

import { statSync } from 'node:fs';

export function selectBinary(candidates, existsSyncFn, statSyncFn) {
  const existingCandidates = candidates.filter((p) => existsSyncFn(p));
  if (existingCandidates.length === 0) {
    throw new Error(`Sidecar binary not found in ${candidates.join(' or ')}.`);
  }
  let srcBinary = existingCandidates[0];
  if (existingCandidates.length > 1) {
    const stats = existingCandidates.map((p) => ({ path: p, mtime: statSyncFn(p).mtimeMs }));
    stats.sort((a, b) => b.mtime - a.mtime);
    srcBinary = stats[0].path;
  }
  return srcBinary;
}

const isDirectRun = process.argv[1] && resolve(process.argv[1]) === resolve(fileURLToPath(import.meta.url));

if (isDirectRun) {
  const triple = hostTriple();
  const isWindows = process.platform === 'win32';
  const exeSuffix = isWindows ? '.exe' : '';

  const destDir = join(repoRoot, 'src-tauri', 'binaries');
  mkdirSync(destDir, { recursive: true });

  // Stage every sidecar listed in tauri.conf.json's externalBin.
  for (const name of ['voxctrl-llm-sidecar', 'voxctrl-cohere-sidecar', 'voxctrl-neutts-sidecar']) {
    const candidates = [
      join(repoRoot, 'target', 'release', `${name}${exeSuffix}`),
      join(repoRoot, 'target', 'debug', `${name}${exeSuffix}`),
    ];
    if (!candidates.some((p) => existsSync(p))) {
      console.warn(`[prepare-sidecar] Note: ${name} binary not found yet in target/release or target/debug`);
      continue;
    }
    const src = selectBinary(candidates, existsSync, statSync);
    const dest = join(destDir, `${name}-${triple}${exeSuffix}`);
    copyFileSync(src, dest);
    if (!isWindows) {
      chmodSync(dest, 0o755);
    }
    console.log(`[prepare-sidecar] staged ${src} -> ${dest}`);
  }
}
