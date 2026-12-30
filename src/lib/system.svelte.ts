import { invoke } from "@tauri-apps/api/core";

interface SystemPaths {
  windows: boolean;
  config_dir: string;
  data_dir: string;
}

/**
 * Which system the app runs on and where it keeps its files, so that hints name
 * the real folder: `~/.local/share/voxctrl` means nothing on Windows.
 */
class System {
  windows = $state(false);
  configDir = $state("~/.config/voxctrl");
  dataDir = $state("~/.local/share/voxctrl");
  #loading: Promise<void> | null = null;

  /** Ask the app once; every caller after the first shares the answer. */
  load(): Promise<void> {
    this.#loading ??= this.#ask();
    return this.#loading;
  }

  async #ask() {
    try {
      const paths = await invoke<SystemPaths>("system_paths");
      if (!paths?.data_dir) return;
      this.windows = paths.windows;
      this.configDir = paths.config_dir;
      this.dataDir = paths.data_dir;
    } catch (e) {
      console.error("system_paths:", e);
      this.#loading = null;
    }
  }

  /** `base` with an optional subfolder, in this system's notation. */
  folder(base: string, sub = ""): string {
    const sep = this.windows ? "\\" : "/";
    return [base, ...sub.split("/").filter(Boolean), ""].join(sep);
  }
}

export const system = new System();
