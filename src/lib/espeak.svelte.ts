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
  #running: Promise<boolean> | null = null;
  /** Counts the checks, so a slow early answer can't replace a later one. */
  #checks = 0;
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
    const check = ++this.#checks;
    let status: EspeakStatus;
    try {
      status = await invoke<EspeakStatus>("espeak_status");
    } catch (e) {
      console.error("espeak_status:", e);
      status = { installed: false, can_install: false, manual_command: "", download_url: "" };
    }
    if (check === this.#checks) this.status = status;
  }

  /**
   * Install it; the desktop asks for the password. True when it is there
   * afterwards. A second call joins the install that is already running.
   */
  install(): Promise<boolean> {
    this.#running ??= this.#install().finally(() => (this.#running = null));
    return this.#running;
  }

  async #install(): Promise<boolean> {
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
