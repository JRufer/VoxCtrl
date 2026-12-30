import { describe, test, expect, vi } from "vitest";
import { render, waitFor } from "@testing-library/svelte";
import { invoke } from "@tauri-apps/api/core";
import AboutTab from "../../src/lib/Settings/AboutTab.svelte";
import DataDir from "../../src/lib/Settings/DataDir.svelte";
import GeneralTab from "../../src/lib/Settings/GeneralTab.svelte";
import TargetEditorModal from "../../src/lib/Settings/TargetEditorModal.svelte";
import { system } from "../../src/lib/system.svelte";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: vi.fn(async () => "1.0.76") }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

const LINUX = /~\/|XDG_|\.sock|\/tmp\/|\/home\/|\/run\/|dbus|unix|fifo|xdg-open|linux/i;

/** What the user reads: the text and the placeholders. */
function shown(container: HTMLElement) {
  const inputs = [...container.querySelectorAll("input, textarea")];
  return container.textContent + " " + inputs.map((i) => i.getAttribute("placeholder") ?? "").join(" ");
}

describe("hints on Windows", () => {
  test("before the app answers they are the Linux defaults", () => {
    expect(system.folder(system.dataDir, "models/voxcpm2")).toBe("~/.local/share/voxctrl/models/voxcpm2/");
  });

  test("are Windows ones from the first frame in Windows' browser engine", async () => {
    const agent = vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    vi.resetModules();
    const fresh = (await import("../../src/lib/system.svelte")).system;
    expect(fresh.windows).toBe(true);
    expect(fresh.folder(fresh.dataDir, "models")).toBe("%LOCALAPPDATA%\\voxctrl\\models\\");
    agent.mockRestore();
  });

  test("name Windows folders and pipes, and nothing from Linux", async () => {
    vi.mocked(invoke).mockImplementation(async (cmd: string) => {
      if (cmd === "system_paths")
        return {
          windows: true,
          config_dir: "C:\\Users\\me\\AppData\\Roaming\\voxctrl",
          data_dir: "C:\\Users\\me\\AppData\\Local\\voxctrl",
        };
      if (cmd.startsWith("list_") || cmd.startsWith("get_")) return [];
      return null;
    });

    const dir = render(DataDir, { sub: "models/voxcpm2" });
    await waitFor(() =>
      expect(dir.container.textContent).toContain("C:\\Users\\me\\AppData\\Local\\voxctrl\\models\\voxcpm2\\"),
    );

    const about = render(AboutTab);
    expect(about.container.textContent).toContain("C:\\Users\\me\\AppData\\Roaming\\voxctrl\\");
    expect(about.container.textContent).toContain("\\\\.\\pipe\\voxctrl-mcp");
    expect(shown(about.container).replace("for Linux and Windows", "")).not.toMatch(LINUX);

    const general = render(GeneralTab, {
      cfg: { general: {}, mcp: { enabled: true, speech_feed: true, record_timeout: 10 }, ui: {}, updates: {} } as any,
    });
    expect(shown(general.container)).toContain("\\\\.\\pipe\\voxctrl-mcp");
    expect(shown(general.container)).not.toMatch(LINUX);

    for (const delivery of ["exec", "file", "socket", "pipe", "mcp"]) {
      const { unmount } = render(TargetEditorModal, {
        editingTarget: { id: "t", label: "T", delivery } as any,
        isNew: true,
        existingTargets: [],
        onSave: () => {},
        onCancel: () => {},
      });
      expect(shown(document.body), delivery).not.toMatch(/XDG_|\.sock|\/tmp\/|\/home\/|\/run\/|dbus|unix|fifo|xdg-open/i);
      unmount();
    }
  });
});
