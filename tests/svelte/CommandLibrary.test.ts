import { describe, test, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/svelte";
import CommandsTab from "../../src/lib/Settings/CommandsTab.svelte";
import {
  CATEGORIES,
  LIBRARY,
  STARTERS_TICKED,
  addedFrom,
  buildAsIs,
  buildTarget,
  routineParts,
  searchLibrary,
  starterCommands,
  settingError,
  startingValues,
  takenPhrases,
} from "../../src/lib/Settings/command-library";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: (cmd: string, args?: unknown) => invoke(cmd, args) }));

const command = (id: string) => LIBRARY.find((c) => c.id === id)!;
const calls = (name: string) => invoke.mock.calls.filter(([cmd]) => cmd === name).map(([, args]) => args);

describe("the library's data", () => {
  test("every command is in a known category", () => {
    expect(LIBRARY.length).toBeGreaterThanOrEqual(40);
    for (const c of LIBRARY) expect(CATEGORIES.some((k) => k.id === c.category), c.id).toBe(true);
  });

  test("search reads tags and phrases, and puts name matches first", () => {
    expect(searchLibrary(LIBRARY, "groceries").map((c) => c.id)).toEqual(["shopping-list"]);
    expect(searchLibrary(LIBRARY, "volume")[0].id).toBe("set-volume");
    expect(searchLibrary(LIBRARY, "browser tab closed").map((c) => c.id)).toContain("reopen-tab");
    expect(searchLibrary(LIBRARY, "zzz")).toEqual([]);
    expect(searchLibrary(LIBRARY, " ")).toEqual(LIBRARY);
  });

  test("builds a complete output command, under an id not in use", () => {
    const ha = command("home-assistant");
    const values = { server: "http://home:8123/", webhook: "movie" };
    const first = buildTarget(ha, ["movie time", "film night"], values, []);
    expect(first).toMatchObject({
      id: "home-assistant",
      label: "movie time",
      also_say: ["film night"],
      words: "none",
      delivery: "http",
      http_url: "http://home:8123/api/webhook/movie",
    });
    expect(buildTarget(ha, ["lights"], values, [first]).id).toBe("home-assistant-2");
  });

  test("leaves the place for spoken words alone", () => {
    const c = command("say-in-language");
    expect(buildTarget(c, c.say, startingValues(c), []).open).toBe(
      "https://translate.google.com/?sl=auto&tl=es&op=translate&text={text}",
    );
  });

  test("checks settings", () => {
    const [minutes] = command("tea-timer").settings!;
    expect(settingError(minutes, "5")).toBeNull();
    expect(settingError(minutes, "5m rm")).toMatch(/whole number/);
    const [address] = command("open-website").settings!;
    expect(settingError(address, "")).toMatch(/Fill/);
    expect(settingError(address, "voxctrl.com")).toMatch(/https/);
    expect(settingError(address, "https://voxctrl.com")).toBeNull();
    expect(settingError(command("open-folder").settings![0], "~/{text}")).toMatch(/brackets/);
  });

  test("a routine brings the commands it is missing, and uses the ones there are", () => {
    const mail = { ...buildAsIs(command("open-email"), []), label: "my inbox" };
    const parts = routineParts(command("start-workday"), [mail]);
    expect(parts["open-email"]).toBe(mail);
    expect(Object.keys(parts)).toEqual(["open-email", "open-calendar", "tell-date"]);
  });

  test("a command added as it comes leaves out phrases that are taken", () => {
    const mine = { ...buildAsIs(command("quick-note"), []), id: "mine", label: "mute", also_say: [] };
    const mute = buildAsIs(command("mute-sound"), [mine]);
    expect([mute.label, ...mute.also_say!]).not.toContain("mute");
    expect(addedFrom(command("mute-sound"), [mine, mute])).toEqual([mute]);
  });

  test("setup offers at least five commands on each system, and the ticked ones are among them", () => {
    for (const os of ["linux", "windows"] as const) {
      const ids = starterCommands(os).map((c) => c.id);
      expect(ids.length).toBeGreaterThanOrEqual(10);
      expect(ids).toEqual(expect.arrayContaining(STARTERS_TICKED));
      expect(starterCommands(os).every((c) => (c.settings ?? []).every((s) => s.value))).toBe(true);
    }
  });

  test("an AI helper starts with the server set under OpenAI API", () => {
    const values = startingValues(command("say-it-politely"), { ai_server: "http://gpu:8080", ai_model: "qwen3" });
    expect(values).toEqual({ server: "http://gpu:8080", model: "qwen3" });
  });

  test("phrases in use are found", () => {
    const notes = { ...buildTarget(command("quick-note"), ["Notes", "jot"], {}, []), id: "n" };
    expect(takenPhrases(["notes", "Jot ", "journal"], [notes])).toEqual(["notes", "Jot "]);
  });
});

describe("the library screen", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "get_targets" || cmd === "get_bindings" || cmd === "missing_programs" ? [] : null,
    );
  });
  afterEach(() => vi.useRealTimers());

  async function open(title: RegExp | string) {
    render(CommandsTab);
    await fireEvent.click(await screen.findByText(/Browse the Library/));
    await fireEvent.click(screen.getByText(title));
  }

  test("shows only what runs on this system", async () => {
    render(CommandsTab);
    await fireEvent.click(await screen.findByText(/Browse the Library/));
    expect(screen.queryByText("Open Task Manager")).toBeNull();
    expect(screen.getByText("Start a timer")).toBeTruthy();
  });

  test("a renamed command is saved, and the list says how to use it", async () => {
    await open("Search YouTube");
    await fireEvent.input(screen.getByLabelText("What you say"), { target: { value: "tube" } });
    await fireEvent.click(screen.getByText("Add command"));

    expect(await screen.findByText(/Hey Vox, tube lo-fi beats/)).toBeTruthy();
    const [{ targets }] = calls("save_targets") as any[];
    expect(targets).toHaveLength(1);
    expect(targets[0]).toMatchObject({ id: "search-youtube", label: "tube", delivery: "open", words: "required" });
    expect(screen.getByText("Added")).toBeTruthy();
  });

  test("a missing setting or a phrase in use stops it", async () => {
    await open("Open a favorite website");
    await fireEvent.click(screen.getByText("Add command"));
    expect(screen.getByText("Fill this in.")).toBeTruthy();
    expect(calls("save_targets")).toHaveLength(0);
  });

  test("a failed save is not shown as added", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "save_targets") throw "disk full";
      return [];
    });
    await open("Lock my screen");
    await fireEvent.click(screen.getByText("Add command"));
    expect(await screen.findByText(/disk full/)).toBeTruthy();
    expect(screen.queryByText("Added")).toBeNull();
  });

  test("trying it runs the command with the example words and shows a failure", async () => {
    await open("Take a note");
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "try_output_command") throw "read-only folder";
    });
    await fireEvent.click(screen.getByText(/Try it now/));
    expect(await screen.findByText(/That didn't work: read-only folder/)).toBeTruthy();
    expect(calls("try_output_command")[0]).toMatchObject({
      text: "the spare key is with Sam",
      target: { delivery: "file", file_path: "~/VoxCtrl/Notes.md" },
    });
    expect(calls("save_targets")).toHaveLength(0);
  });

  test("a shortcut waits for the person to switch windows, and going back cancels it", async () => {
    await open("Undo");
    vi.useFakeTimers();
    await fireEvent.click(screen.getByText(/Try it now/));
    expect(screen.getByText(/Pressing in 3/)).toBeTruthy();
    await vi.advanceTimersByTimeAsync(2000);
    expect(calls("try_output_command")).toHaveLength(0);
    await fireEvent.click(screen.getByText("Back"));
    await vi.advanceTimersByTimeAsync(5000);
    expect(calls("try_output_command")).toHaveLength(0);
  });

  test("a routine is added with the commands in it, and can be tried before that", async () => {
    await open("Movie mode");
    await fireEvent.click(screen.getByText(/Try it now/));
    const tried = calls("try_output_command")[0] as any;
    expect(tried.parts.map((p: any) => p.id)).toEqual(["set-volume", "full-screen"]);

    await fireEvent.click(screen.getByLabelText("Remove step 2"));
    await fireEvent.click(screen.getByText("Add command"));
    const [{ targets }] = calls("save_targets") as any[];
    expect(targets.map((t: any) => t.id)).toEqual(["set-volume", "movie-night"]);
    expect(targets[1].steps).toEqual([{ target: "set-volume", text: "60" }]);
  });

  test("a step that takes words needs them", async () => {
    await open("Movie mode");
    await fireEvent.input(screen.getByLabelText(/Words for/), { target: { value: " " } });
    await fireEvent.click(screen.getByText("Add command"));
    expect(screen.getByText(/Fill in what to say/)).toBeTruthy();
    expect(calls("save_targets")).toHaveLength(0);
  });

  test("says when a program is missing", async () => {
    invoke.mockImplementation(async (cmd: string, args: any) => (cmd === "missing_programs" ? args.programs : []));
    await open("Take a screenshot");
    expect(await screen.findByText(/spectacle or gnome-screenshot or flameshot/)).toBeTruthy();
  });
});
