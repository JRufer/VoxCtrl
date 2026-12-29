import { describe, test, expect, vi, beforeEach } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { espeak } from "../../src/lib/espeak.svelte";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const answer = (installed: boolean) => ({ installed, can_install: true, manual_command: "", download_url: "" });

beforeEach(() => {
  vi.mocked(invoke).mockReset();
});

describe("the eSpeak-NG store", () => {
  test("a second install call joins the first and gets its result", async () => {
    let finish = () => {};
    vi.mocked(invoke).mockImplementation((cmd: string) =>
      cmd === "install_espeak" ? new Promise<void>((done) => (finish = done)) : Promise.resolve(answer(true)),
    );
    const first = espeak.install();
    const second = espeak.install();
    finish();
    expect(await Promise.all([first, second])).toEqual([true, true]);
    expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === "install_espeak")).toHaveLength(1);
  });

  test("a slow older check does not replace a newer answer", async () => {
    const waiting: ((status: unknown) => void)[] = [];
    vi.mocked(invoke).mockImplementation(() => new Promise((done) => waiting.push(done)));
    const older = espeak.refresh();
    const newer = espeak.refresh();
    waiting[1](answer(true));
    await newer;
    waiting[0](answer(false));
    await older;
    expect(espeak.installed).toBe(true);
  });
});
