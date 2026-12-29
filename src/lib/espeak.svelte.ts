import { invoke } from "@tauri-apps/api/core";

interface EspeakStatus {
  installed: boolean;
  can_install: boolean;
  manual_command: string;
  /** The Windows installer; empty on Linux. */
  download_url: string;
}

/**
 * The system's eSpeak-NG program, which two voices need: eSpeak itself, and
 * Inflect Micro to turn text into sounds. Shared by Settings and the wizard.
 */
class Espeak {
  /** null until the first check has answered. */
  status = $state<EspeakStatus | null>(null);
  installing = $state(false);
  error = $state<string | null>(null);

  get installed() {
    return !!this.status?.installed;
  }

  /** Get the Windows installer: the browser downloads it, the user runs it. */
  async download() {
    this.error = null;
    try {
      await invoke("open_external_url", { url: this.status?.download_url });
    } catch (e) {
      this.error = `${e}`;
    }
  }

  async refresh() {
    if (!this.installing) this.error = null;
    try {
      this.status = await invoke<EspeakStatus>("espeak_status");
    } catch (e) {
      console.error("espeak_status:", e);
      this.status = { installed: false, can_install: false, manual_command: "", download_url: "" };
    }
  }

  /** Install it; the desktop asks for the password. True when it is there afterwards. */
  async install(): Promise<boolean> {
    if (this.installing) return false;
    this.installing = true;
    this.error = null;
    try {
      await invoke("install_espeak");
    } catch (e) {
      this.error = `${e}`;
    }
    await this.refresh();
    this.installing = false;
    if (this.installed) this.error = null;
    return this.installed;
  }
}

export const espeak = new Espeak();
