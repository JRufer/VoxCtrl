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
