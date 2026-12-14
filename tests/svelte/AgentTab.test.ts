import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/svelte";
import { get } from "svelte/store";
import AgentTab from "../../src/lib/Settings/AgentTab.svelte";
import { config, type AppConfig } from "../../src/stores/config";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invoke(cmd, args),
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

  test("a name replaces Hey Vox everywhere on the page", () => {
    const { container } = render(AgentTab, { cfg: agentCfg({ name: "Carl" }) });
    const text = container.textContent ?? "";
    expect(text).toContain("Hey Carl");
    expect(text).toContain("Vox Control, tell Carl");
    expect(text).not.toContain("Hey Vox,");
    // Short names get a warning about mishearing.
    expect(text).toContain("Short names are easy to mishear");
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

/// Skills: listed from the hosted agent; one is edited or a new one written, then saved back.
describe("AI Agent skills", () => {
  const standup = {
    id: "00000000-0000-4000-8000-000000000001",
    name: "standup",
    description: "Morning summary of my open tasks",
    enabled: true,
    version: 1,
  };
  const groceries = { ...standup, id: "00000000-0000-4000-8000-000000000002", name: "groceries", description: "", enabled: false, version: 4, gallery_slug: "groceries" };
  const standupMd = "---\nname: standup\ndescription: Morning summary of my open tasks\n---\nThree bullets.\n";
  let skills: any[];

  beforeEach(() => {
    skills = [standup, groceries];
    invoke.mockReset();
    invoke.mockImplementation(async (cmd: string, args?: any) => {
      if (cmd === "agent_skills") return { skills: [...skills], limit: 20 };
      if (cmd === "agent_skill") return { skill: skills.find((s) => s.id === args.id), skill_md: standupMd };
      if (cmd === "save_agent_skill") {
        const name = /name: (.+)/.exec(args.skillMd)?.[1] ?? "x";
        if (args.id) return { ...skills.find((s) => s.id === args.id), version: args.expectedVersion + 1 };
        const made = { ...standup, id: "00000000-0000-4000-8000-000000000003", name };
        skills.push(made);
        return made;
      }
      if (cmd === "agent_soul") return { text: "", is_default: true, updated_at: null, max_chars: 4000 };
      return [];
    });
  });

  const hostedCfg = () => agentCfg({ name: "Carl", kind: "voxagent", url: "https://agent.example" });

  test("a hosted agent's skills are listed with their state", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    const list = await screen.findByTestId("agent-skill-list");
    expect(list.textContent).toContain("standup");
    expect(list.textContent).toContain("Morning summary of my open tasks");
    expect(list.textContent).toContain("Off");
    expect(list.textContent).toContain("From the gallery");
    expect(screen.getByTestId("agent-skills").textContent).toMatch(/2\s+of 20/);
  });

  test("an existing skill opens in the editor and saves with the version it was loaded at", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    await screen.findByTestId("agent-skill-list");
    await fireEvent.click(screen.getAllByTestId("agent-skill-edit")[0]);
    const box = (await screen.findByTestId("agent-skill-text")) as HTMLTextAreaElement;
    expect(box.value).toBe(standupMd);
    const save = screen.getByTestId("agent-skill-save") as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    await fireEvent.input(box, { target: { value: standupMd.replace("Three", "Two") } });
    expect(save.disabled).toBe(false);
    await fireEvent.click(save);
    expect(invoke).toHaveBeenCalledWith(
      "save_agent_skill",
      expect.objectContaining({ id: standup.id, skillMd: standupMd.replace("Three", "Two"), expectedVersion: 1 }),
    );
    expect(await screen.findByText(/Saved standup\. Carl can use it from your next question\./)).toBeTruthy();
    expect(screen.queryByTestId("agent-skill-text")).toBeNull();
  });

  test("New skill starts from a template and is created on save", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    await screen.findByTestId("agent-skill-list");
    await fireEvent.click(screen.getByTestId("agent-skill-new"));
    const box = (await screen.findByTestId("agent-skill-text")) as HTMLTextAreaElement;
    expect(box.value).toContain("name: my-new-skill");
    const md = "---\nname: bedtime\ndescription: Wind down\n---\nDim the lights.\n";
    await fireEvent.input(box, { target: { value: md } });
    await fireEvent.click(screen.getByTestId("agent-skill-save"));
    expect(invoke).toHaveBeenCalledWith(
      "save_agent_skill",
      expect.objectContaining({ id: null, skillMd: md, expectedVersion: null }),
    );
    expect(await screen.findByText(/Taught Carl bedtime\./)).toBeTruthy();
    expect((await screen.findByTestId("agent-skill-list")).textContent).toContain("bedtime");
  });

  test("the agent's refusal is shown and the edit is kept", async () => {
    render(AgentTab, { cfg: hostedCfg() });
    await screen.findByTestId("agent-skill-list");
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "save_agent_skill") throw "Carl: Invalid skill: name must be letters, digits and dashes.";
      if (cmd === "agent_skills") return { skills, limit: 20 };
      return [];
    });
    await fireEvent.click(screen.getByTestId("agent-skill-new"));
    await fireEvent.click(screen.getByTestId("agent-skill-save"));
    expect((await screen.findByText(/Invalid skill/)).getAttribute("role")).toBe("alert");
    expect(screen.getByTestId("agent-skill-text")).toBeTruthy();
  });

  test("a Hermes reached directly has no skills card", () => {
    render(AgentTab, { cfg: agentCfg({ name: "Carl", kind: "hermes" }) });
    expect(screen.queryByTestId("agent-skills")).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith("agent_skills", expect.anything());
  });
});
