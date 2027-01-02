import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/svelte";
import { get } from "svelte/store";
import AgentTab from "../../src/lib/Settings/AgentTab.svelte";
import { config, type AppConfig } from "../../src/stores/config";

const invoke = vi.fn();
/** What `account_status` answers: a subscriber with Vox Services on unless a test says otherwise. */
const subscriber = { signed_in: true, account: { subscriber: true, status: "active" }, hosted_mode: true };
let accountStatus: unknown = subscriber;
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) =>
    cmd === "account_status" ? Promise.resolve(accountStatus) : invoke(cmd, args),
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

// The defaults, taken before anything the mocked backend answers replaces them.
const defaults = structuredClone(get(config));

function agentCfg(agent: Partial<AppConfig["agent"]>): AppConfig {
  const c = structuredClone(defaults);
  c.agent = { ...c.agent, enabled: true, on_server: false, ...agent };
  return c;
}

/// The agent's name is the wake phrase: "Hey Carl", or "Hey Vox" with none.
describe("AI Agent name and wake phrase", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue([]);
  });

  test("no name: the agent is Vox", () => {
    const { container } = render(AgentTab, { cfg: agentCfg({ name: "" }) });
    expect(container.textContent).toContain("Hey Vox");
    expect(container.textContent).not.toContain("Hermes”");
  });

  test("a name replaces Hey Vox everywhere on the page", async () => {
    const { container } = render(AgentTab, { cfg: agentCfg({ name: "Carl" }) });
    // The name is used once the account is known to be a subscriber.
    await vi.waitFor(() => expect(container.textContent).toContain("Hey Carl"));
    const text = container.textContent ?? "";
    expect(text).toContain("Hey Carl");
    expect(text).toContain("Vox Control, tell Carl");
    expect(text).not.toContain("Hey Vox,");
    // Short names get a warning about mishearing.
    expect(text).toContain("Short names are easy to mishear");
  });

  test("Vox AI locked, the page says Hey Vox, not the agent's name", async () => {
    accountStatus = { signed_in: false, account: null, hosted_mode: true };
    try {
      const { container } = render(AgentTab, { cfg: agentCfg({ name: "Carl" }) });
      await Promise.resolve();
      await new Promise((r) => setTimeout(r, 0));
      expect(container.textContent).toContain("Hey Vox");
      expect(container.textContent).not.toContain("Hey Carl");
    } finally {
      accountStatus = subscriber;
    }
  });

  test("other spellings are saved as a list", async () => {
    const cfg = agentCfg({ name: "Carl" });
    render(AgentTab, { cfg });
    const field = screen.getByTestId("agent-also-heard") as HTMLInputElement;
    await fireEvent.input(field, { target: { value: "Karl,  Carle , " } });
    await fireEvent.change(field);
    expect(get(config).agent.also_heard_as).toEqual(["Karl", "Carle"]);
  });

  test("the name can be set without hosted mode", async () => {
    const cfg = agentCfg({ name: "" });
    render(AgentTab, { cfg });
    const field = screen.getByTestId("agent-name") as HTMLInputElement;
    await fireEvent.input(field, { target: { value: "Jarvis" } });
    await fireEvent.change(field);
    expect(get(config).agent.name).toBe("Jarvis");
  });
});

/// soul.md: filled from the hosted agent, and sent back only when Reload is pressed.
describe("AI Agent soul.md", () => {
  const stored = { text: "# Soul\n\n- Be brief.", is_default: true, updated_at: null, max_chars: 4000 };

  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd === "agent_soul") return stored;
      if (cmd === "save_agent_soul") {
        return { text: args.text.trim(), is_default: false, updated_at: "2026-12-12T08:00:00Z", max_chars: 4000 };
      }
      return [];
    });
  });

  test("a hosted agent's soul.md fills the box; Reload appears once it is edited", async () => {
    render(AgentTab, { cfg: agentCfg({ name: "Carl", kind: "voxagent", url: "https://agent.example" }) });
    const box = (await screen.findByDisplayValue("# Soul", { exact: false })) as HTMLTextAreaElement;
    expect(box.value).toBe(stored.text);
    expect(screen.queryByTestId("agent-soul-reload")).toBeNull();

    await fireEvent.input(box, { target: { value: "Talk like a ship's captain." } });
    const reload = await screen.findByTestId("agent-soul-reload");
    expect(document.body.textContent).toContain("Not in use yet");
    await fireEvent.click(reload);

    expect(invoke).toHaveBeenCalledWith(
      "save_agent_soul",
      expect.objectContaining({ text: "Talk like a ship's captain.", maxChars: 4000 }),
    );
    expect(await screen.findByText(/Reloaded\. Your next question to Carl uses it\./)).toBeTruthy();
    expect(screen.queryByTestId("agent-soul-reload")).toBeNull();
  });

  test("a Hermes reached directly has no soul.md box", () => {
    render(AgentTab, { cfg: agentCfg({ name: "Carl", kind: "hermes" }) });
    expect(screen.queryByTestId("agent-soul")).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith("agent_soul", expect.anything());
  });
});

/// Memory: the hosted agent's memory file, read, edited and saved back.
describe("AI Agent memory", () => {
  const stored = { text: "# Memory\n\n## Places\n- Home: Huntsville, Alabama", updated_at: null, max_chars: 6000 };

  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd === "agent_soul") return { text: "", is_default: true, updated_at: null, max_chars: 4000 };
      if (cmd === "agent_memory") return stored;
      if (cmd === "save_agent_memory") {
        return { text: args.text.trim(), updated_at: "2026-12-17T08:00:00Z", max_chars: 6000 };
      }
      return [];
    });
  });

  test("the memory file fills the box; Save appears once it is edited and sends it", async () => {
    render(AgentTab, { cfg: agentCfg({ name: "Carl", kind: "voxagent", url: "https://agent.example" }) });
    const box = (await screen.findByDisplayValue("Huntsville", { exact: false })) as HTMLTextAreaElement;
    expect(box.value).toBe(stored.text);
    expect(screen.queryByTestId("agent-memory-save")).toBeNull();
    // The card comes after Skills.
    const cards = [...document.querySelectorAll(".vx-card-title")].map((t) => t.textContent?.trim());
    expect(cards.indexOf("Memory")).toBeGreaterThan(cards.indexOf("Skills"));

    const edited = `${stored.text}\n\n## Important dates\n- Josh's birthday: 3 May`;
    await fireEvent.input(box, { target: { value: edited } });
    await fireEvent.click(await screen.findByTestId("agent-memory-save"));
    expect(invoke).toHaveBeenCalledWith("save_agent_memory", expect.objectContaining({ text: edited, maxChars: 6000 }));
    expect(await screen.findByText(/Saved\. Your next question to Carl uses it\./)).toBeTruthy();
    expect(screen.queryByTestId("agent-memory-save")).toBeNull();
  });

  test("too long cannot be saved", async () => {
    render(AgentTab, { cfg: agentCfg({ name: "Carl", kind: "voxagent", url: "https://agent.example" }) });
    const box = (await screen.findByDisplayValue("Huntsville", { exact: false })) as HTMLTextAreaElement;
    await fireEvent.input(box, { target: { value: "x".repeat(6001) } });
    expect(((await screen.findByTestId("agent-memory-save")) as HTMLButtonElement).disabled).toBe(true);
  });

  test("a Hermes reached directly has no memory box", () => {
    render(AgentTab, { cfg: agentCfg({ name: "Carl", kind: "hermes" }) });
    expect(screen.queryByTestId("agent-memory")).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith("agent_memory", expect.anything());
  });
});

/// Skills: a dropdown of the hosted agent's skills; the picked one's text is edited
/// in one box, or a new one written, then saved back. The same layout as VoxCtrl Keys.
describe("AI Agent skills", () => {
  const standup = {
    id: "00000000-0000-4000-8000-000000000001",
    name: "standup",
    description: "Morning summary of my open tasks",
    enabled: true,
    version: 1,
  };
  const groceries = {
    ...standup,
    id: "00000000-0000-4000-8000-000000000002",
    name: "groceries",
    description: "",
    enabled: false,
    version: 4,
    gallery_slug: "groceries",
  };
  const text: Record<string, string> = {
    [standup.id]: "---\nname: standup\ndescription: Morning summary of my open tasks\n---\nThree bullets.\n",
    [groceries.id]: "---\nname: groceries\ndescription: Shopping list\n---\nBy aisle.\n",
  };
  let skills: any[];

  beforeEach(() => {
    skills = [standup, groceries];
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd === "agent_skills") return { skills: [...skills], limit: 20 };
      if (cmd === "agent_skill") return { skill: skills.find((s) => s.id === args.id), skill_md: text[args.id] };
      if (cmd === "save_agent_skill") {
        const name = /name: (.+)/.exec(args.skillMd)?.[1] ?? "x";
        if (args.id) return { ...skills.find((s) => s.id === args.id), version: args.expectedVersion + 1 };
        const made = { ...standup, id: "00000000-0000-4000-8000-000000000003", name };
        skills.push(made);
        text[made.id] = args.skillMd;
        return made;
      }
      if (cmd === "delete_agent_skill") {
        skills = skills.filter((s) => s.id !== args.id);
        return null;
      }
      if (cmd === "agent_soul") return { text: "", is_default: true, updated_at: null, max_chars: 4000 };
      return [];
    });
  });

  const hostedCfg = () => agentCfg({ name: "Carl", kind: "voxagent", url: "https://agent.example" });
  const trigger = () => screen.getByTestId("agent-skill-select").querySelector("button") as HTMLButtonElement;
  const box = () => screen.findByTestId("agent-skill-text") as Promise<HTMLTextAreaElement>;

  test("the first skill is picked and its text fills the box; the dropdown lists them all", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    expect((await box()).value).toBe(text[standup.id]);
    expect(trigger().textContent).toContain("standup");
    expect(screen.getByTestId("agent-skill-state").textContent).toBe("Morning summary of my open tasks");
    expect(screen.getByTestId("agent-skills").textContent).toMatch(/2\s+of 20/);
    // The skills card sits just under soul.md.
    const cards = [...document.querySelectorAll(".vx-card-title")].map((t) => t.textContent?.trim());
    expect(cards[cards.indexOf("soul.md") + 1]).toBe("Skills");

    await fireEvent.click(trigger());
    await fireEvent.click(await screen.findByText("groceries (off)"));
    await vi.waitFor(async () => expect((await box()).value).toBe(text[groceries.id]));
    expect(screen.getByTestId("agent-skill-state").textContent).toBe("Turned off · From the gallery");
  });

  test("an edit saves with the version it was loaded at, and locks the dropdown until then", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    const area = await box();
    expect(screen.queryByTestId("agent-skill-save")).toBeNull();
    await fireEvent.input(area, { target: { value: text[standup.id].replace("Three", "Two") } });
    expect(trigger().disabled).toBe(true);
    await fireEvent.click(screen.getByTestId("agent-skill-save"));
    expect(invoke).toHaveBeenCalledWith(
      "save_agent_skill",
      expect.objectContaining({ id: standup.id, skillMd: text[standup.id].replace("Three", "Two"), expectedVersion: 1 }),
    );
    expect(await screen.findByText(/Saved standup\. Carl can use it from your next question\./)).toBeTruthy();
    expect(trigger().disabled).toBe(false);
  });

  test("Browse skills adds a ready-made one, and is not there without a gallery", async () => {
    const plain = render(AgentTab, { cfg: hostedCfg() });
    await box();
    expect(screen.queryByTestId("agent-skill-browse")).toBeNull();
    plain.unmount();

    const usual = invoke.getMockImplementation()!;
    invoke.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd === "agent_gallery") {
        return [
          { slug: "groceries", name: "groceries", description: "A list by aisle" },
          { slug: "meal-plan", name: "meal-plan", description: "A week of dinners" },
        ];
      }
      if (cmd === "add_gallery_skill") {
        const made = { ...standup, id: "00000000-0000-4000-8000-000000000009", name: args.slug, gallery_slug: args.slug };
        skills.push(made);
        text[made.id] = "---\nname: meal-plan\n---\nDinners.\n";
        return made;
      }
      return usual(cmd, args);
    });
    render(AgentTab, { cfg: hostedCfg() });
    await fireEvent.click(await screen.findByTestId("agent-skill-browse"));
    expect(screen.getByText("A week of dinners")).toBeTruthy();
    expect((screen.getByLabelText("groceries is added") as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.click(screen.getByLabelText("Add meal-plan"));
    expect(invoke).toHaveBeenCalledWith("add_gallery_skill", expect.objectContaining({ slug: "meal-plan" }));
    expect(await screen.findByText(/Added meal-plan\. Carl can use it/)).toBeTruthy();
    expect((await box()).value).toContain("Dinners.");
    expect(screen.getByLabelText("meal-plan is added")).toBeTruthy();
  });

  test("a skill is given a time to run by itself, on this computer when asked", async () => {
    const plain = render(AgentTab, { cfg: hostedCfg() });
    await box();
    expect(screen.queryByTestId("agent-skill-schedule")).toBeNull();
    plain.unmount();

    const usual = invoke.getMockImplementation()!;
    invoke.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd === "daily_offers") return { skill_schedules: true };
      if (cmd === "schedule_agent_skill") {
        const skill = skills.find((s: any) => s.id === args.id)! as any;
        skill.schedule = args.schedule;
        return skill;
      }
      return usual(cmd, args);
    });
    const cfg = hostedCfg();
    render(AgentTab, { cfg });
    const row = await screen.findByTestId("agent-skill-schedule");
    expect(row.textContent).toContain("Runs only when you ask for it");
    await fireEvent.click(screen.getByText("Set a time"));
    // Weekdays at eight to begin with; Friday off.
    await fireEvent.click(screen.getByLabelText("Friday"));
    await fireEvent.click(screen.getByText("Save time"));
    expect(invoke).toHaveBeenCalledWith("schedule_agent_skill", expect.objectContaining({ schedule: "0 8 * * 1,2,3,4" }));
    expect(await screen.findByText(/Runs by itself: Mon, Tue, Wed, Thu at 8:00/)).toBeTruthy();
    expect(screen.getByText(/won't run by itself until one of your devices has this on/)).toBeTruthy();
    await fireEvent.click(screen.getByTestId("agent-run-schedules"));
    expect(cfg.agent.run_schedules).toBe(true);
    await fireEvent.click(screen.getByText("Turn off"));
    expect(invoke).toHaveBeenCalledWith("schedule_agent_skill", expect.objectContaining({ schedule: null }));
  });

  test("New skill starts from a template and is created on save", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    await box();
    await fireEvent.click(screen.getByTestId("agent-skill-new"));
    const area = await box();
    expect(area.value).toContain("name: my-new-skill");
    expect(trigger().textContent).toContain("New skill (not saved)");
    const md = "---\nname: bedtime\ndescription: Wind down\n---\nDim the lights.\n";
    await fireEvent.input(area, { target: { value: md } });
    await fireEvent.click(screen.getByTestId("agent-skill-save"));
    expect(invoke).toHaveBeenCalledWith(
      "save_agent_skill",
      expect.objectContaining({ id: null, skillMd: md, expectedVersion: null }),
    );
    expect(await screen.findByText(/Taught Carl bedtime\./)).toBeTruthy();
    await vi.waitFor(() => expect(trigger().textContent).toContain("bedtime"));
  });

  test("Discard on a new skill goes back to the one shown before", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    await box();
    await fireEvent.click(screen.getByTestId("agent-skill-new"));
    await fireEvent.click(screen.getByText("Discard"));
    await vi.waitFor(async () => expect((await box()).value).toBe(text[standup.id]));
    expect(trigger().textContent).toContain("standup");
  });

  test("Delete skill asks first, then deletes the picked skill and shows the next", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    await box();
    await fireEvent.click(screen.getByTestId("agent-skill-delete"));
    expect(invoke).not.toHaveBeenCalledWith("delete_agent_skill", expect.anything());
    expect(screen.getByRole("alertdialog").textContent).toContain("Delete standup?");

    // Keep it backs out.
    await fireEvent.click(screen.getByText("Keep it"));
    expect(screen.queryByRole("alertdialog")).toBeNull();

    await fireEvent.click(screen.getByTestId("agent-skill-delete"));
    await fireEvent.click(screen.getByTestId("agent-skill-delete-confirm"));
    expect(invoke).toHaveBeenCalledWith("delete_agent_skill", expect.objectContaining({ id: standup.id }));
    expect(await screen.findByText(/Deleted standup\. Carl won't use it any more\./)).toBeTruthy();
    await vi.waitFor(async () => expect((await box()).value).toBe(text[groceries.id]));
    expect(trigger().textContent).toContain("groceries");
  });

  test("Delete skill is not offered while an edit or a new skill is unsaved", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    const area = await box();
    await fireEvent.input(area, { target: { value: "changed" } });
    expect(screen.queryByTestId("agent-skill-delete")).toBeNull();
    await fireEvent.click(screen.getByText("Discard"));
    expect(screen.getByTestId("agent-skill-delete")).toBeTruthy();
    await fireEvent.click(screen.getByTestId("agent-skill-new"));
    expect(screen.queryByTestId("agent-skill-delete")).toBeNull();
  });

  test("the agent's refusal is shown and the edit is kept", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    await box();
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "save_agent_skill") throw "Carl: Invalid skill: name must be letters, digits and dashes.";
      return [];
    });
    await fireEvent.click(screen.getByTestId("agent-skill-new"));
    await fireEvent.click(screen.getByTestId("agent-skill-save"));
    expect((await screen.findByText(/Invalid skill/)).getAttribute("role")).toBe("alert");
    expect((await box()).value).toContain("my-new-skill");
  });

  test("no skills yet: no dropdown, and New skill is offered", async () => {
    skills = [];
    render(AgentTab, { cfg: hostedCfg() });
    expect(await screen.findByText(/No skills yet/)).toBeTruthy();
    expect(screen.queryByTestId("agent-skill-select")).toBeNull();
    expect((screen.getByTestId("agent-skill-new") as HTMLButtonElement).disabled).toBe(false);
  });

  test("a Hermes reached directly has no skills card", () => {
    render(AgentTab, { cfg: agentCfg({ name: "Carl", kind: "hermes" }) });
    expect(screen.queryByTestId("agent-skills")).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith("agent_skills", expect.anything());
  });
});

/// Remote agent commands: the switch under Connection, only while signed in.
describe("Remote agent commands", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "remote_commands_status" ? { state: "connected", targets: 2, message: null } : [],
    );
  });

  test("hidden while signed out", () => {
    render(AgentTab, { cfg: agentCfg({}) });
    expect(screen.queryByTestId("agent-remote-commands")).toBeNull();
  });

  test("signed in: off at first, and turning it on saves it", async () => {
    const cfg = agentCfg({});
    cfg.account = { ...cfg.account, username: "josh" };
    render(AgentTab, { cfg });
    const box = screen.getByTestId("agent-remote-commands") as HTMLInputElement;
    expect(box.checked).toBe(false);
    await fireEvent.click(box);
    expect(get(config).agent.remote_commands).toBe(true);
  });

  test("on: says whether the phone can reach this computer, and asks for targets", async () => {
    const cfg = agentCfg({ remote_commands: true, local_targets: [] });
    cfg.account = { ...cfg.account, username: "josh" };
    const { container } = render(AgentTab, { cfg });
    await vi.waitFor(() =>
      expect(screen.getByTestId("agent-remote-hint").textContent).toContain("Your phone can reach this computer (2 targets)"),
    );
    expect(container.textContent).toContain("No targets are ticked yet");
    expect(container.textContent).toContain("Targets Vox may use on this computer");
  });
});

/// Your own agent needs no account; only Vox AI (the agent while Vox Services
/// is on) needs a signed-in subscriber.
describe("Only Vox AI needs a subscription", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue([]);
  });

  test("signed out with your own Hermes: no banner, page usable, Hey Carl", async () => {
    accountStatus = { signed_in: false, account: null };
    try {
      const { container } = render(AgentTab, { cfg: agentCfg({ kind: "hermes", name: "Carl" }) });
      await new Promise((r) => setTimeout(r, 0));
      await vi.waitFor(() => expect((screen.getByTestId("agent-body") as HTMLFieldSetElement).disabled).toBe(false));
      expect(screen.queryByTestId("agent-locked")).toBeNull();
      expect(container.textContent).toContain("Hey Carl");
    } finally {
      accountStatus = subscriber;
    }
  });

  test("signed out with your own VoxCtrl server's agent: page usable", async () => {
    accountStatus = { signed_in: false, account: null };
    try {
      render(AgentTab, { cfg: agentCfg({ on_server: true }) });
      await vi.waitFor(() => expect((screen.getByTestId("agent-body") as HTMLFieldSetElement).disabled).toBe(false));
      expect(screen.queryByTestId("agent-locked")).toBeNull();
    } finally {
      accountStatus = subscriber;
    }
  });

  test("subscriber with Vox Services off: own agent, page usable", async () => {
    accountStatus = { ...subscriber, hosted_mode: false };
    try {
      render(AgentTab, { cfg: agentCfg({ name: "Carl" }) });
      await vi.waitFor(() => expect((screen.getByTestId("agent-body") as HTMLFieldSetElement).disabled).toBe(false));
      expect(screen.queryByTestId("agent-locked")).toBeNull();
    } finally {
      accountStatus = subscriber;
    }
  });

  test("Vox Services on without a subscription: banner, everything disabled, nothing asked of the agent", async () => {
    accountStatus = { signed_in: false, account: null, hosted_mode: true };
    const onOpenAccount = vi.fn();
    try {
      const { container } = render(AgentTab, { cfg: agentCfg({ kind: "voxagent", name: "Carl" }), onOpenAccount });
      const banner = await screen.findByTestId("agent-locked");
      expect(banner.textContent).toContain("Vox AI is part of Vox Services");
      expect(banner.textContent).toContain("Use the VoxCtrl service");
      const body = screen.getByTestId("agent-body") as HTMLFieldSetElement;
      expect(body.disabled).toBe(true);
      expect(body.inert || body.hasAttribute("inert")).toBe(true);
      expect((screen.getByTestId("agent-enabled") as HTMLInputElement).matches(":disabled")).toBe(true);
      expect(container.textContent).not.toContain("Hey Carl");
      await fireEvent.click(screen.getByTestId("agent-open-account"));
      expect(onOpenAccount).toHaveBeenCalled();
      const asked = invoke.mock.calls.map((c) => c[0]);
      expect(asked).not.toContain("agent_soul");
      expect(asked).not.toContain("agent_skills");
    } finally {
      accountStatus = subscriber;
    }
  });

  test("paused account with Vox Services still on: says so, disabled", async () => {
    accountStatus = { signed_in: true, account: { subscriber: false, status: "paused" }, hosted_mode: true };
    try {
      render(AgentTab, { cfg: agentCfg({}) });
      const banner = await screen.findByTestId("agent-locked");
      expect(banner.textContent).toContain("paused");
      expect((screen.getByTestId("agent-body") as HTMLFieldSetElement).disabled).toBe(true);
    } finally {
      accountStatus = subscriber;
    }
  });

  test("subscriber: no banner, page usable", async () => {
    render(AgentTab, { cfg: agentCfg({}) });
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByTestId("agent-locked")).toBeNull();
    expect((screen.getByTestId("agent-body") as HTMLFieldSetElement).disabled).toBe(false);
  });

  test("signed out on a new install: offers to sign in, and doesn't test a server nobody set up", async () => {
    accountStatus = { signed_in: false, account: null, hosted_mode: false };
    const onOpenAccount = vi.fn();
    try {
      const { container } = render(AgentTab, { cfg: structuredClone(defaults), onOpenAccount });
      await fireEvent.click(await screen.findByTestId("agent-sign-in"));
      expect(onOpenAccount).toHaveBeenCalled();
      expect(container.textContent).toContain("No VoxCtrl server of your own is set up");
      expect((screen.getByRole("button", { name: /Test connection/ }) as HTMLButtonElement).disabled).toBe(true);
      expect(invoke.mock.calls.map((c) => c[0])).not.toContain("agent_soul");
    } finally {
      accountStatus = subscriber;
    }
  });

  test("a server that is set up can be tested, also at the starting address when dictation uses it", async () => {
    const test = () => screen.getByRole("button", { name: /Test connection/ }) as HTMLButtonElement;
    const own = agentCfg({ on_server: true });
    own.engine.remote_openai.endpoint = "http://home:8765/v1";
    const first = render(AgentTab, { cfg: own });
    await vi.waitFor(() => expect(test().disabled).toBe(false));
    first.unmount();
    const local = agentCfg({ on_server: true });
    local.engine.backend = "remote-openai";
    render(AgentTab, { cfg: local });
    await vi.waitFor(() => expect(test().disabled).toBe(false));
  });

  test("signed in with Vox AI off: one button turns it on, and a refusal is shown", async () => {
    accountStatus = { ...subscriber, hosted_mode: false };
    try {
      invoke.mockImplementation(async (cmd: string) => {
        if (cmd === "account_set_hosted") throw "Try again later.";
        return [];
      });
      render(AgentTab, { cfg: agentCfg({}) });
      await fireEvent.click(await screen.findByTestId("agent-turn-on"));
      await vi.waitFor(() => expect(screen.getByTestId("agent-vox-ai-offer").textContent).toContain("Try again later."));
      invoke.mockImplementation(async (cmd: string) => (cmd === "account_set_hosted" ? subscriber : []));
      await fireEvent.click(screen.getByTestId("agent-turn-on"));
      expect(invoke).toHaveBeenCalledWith("account_set_hosted", { on: true, agentCommands: true });
      await vi.waitFor(() => expect(screen.queryByTestId("agent-vox-ai-offer")).toBeNull());
    } finally {
      accountStatus = subscriber;
    }
  });
});
