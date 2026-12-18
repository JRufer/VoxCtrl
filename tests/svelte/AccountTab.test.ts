import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent } from "@testing-library/svelte";
import { get } from "svelte/store";
import AccountTab from "../../src/lib/Settings/AccountTab.svelte";
import GeneralTab from "../../src/lib/Settings/GeneralTab.svelte";
import AgentTab from "../../src/lib/Settings/AgentTab.svelte";
import { config, type AppConfig } from "../../src/stores/config";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => invoke(cmd, args),
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

const signedOut = {
  server: "https://vox.example.net",
  signed_in: false,
  account: null,
  hosted_mode: false,
  offline_fallback: false,
  problem: null,
  speech_problem: null,
};

const account = {
  username: "ada",
  name: "Ada",
  email: "ada@example.com",
  plan: "plus",
  status: "active",
  subscriber: true,
  agent_name: "Jarvis",
};

function cfgWith(hosted: boolean): AppConfig {
  const c = structuredClone(get(config));
  c.account = { server: "", username: hosted ? "ada" : "", hosted_mode: hosted, offline_fallback: false, own_tts_engine: false };
  return c;
}

describe("Account tab", () => {
  beforeEach(() => invoke.mockReset());

  test("signed out: invite-only sign-in with the derived server", async () => {
    invoke.mockImplementation(async (cmd: string) => (cmd === "account_status" ? signedOut : null));
    render(AccountTab, { cfg: cfgWith(false) });
    expect(await screen.findByText("Invite only")).toBeTruthy();
    expect(screen.getByText("https://vox.example.net")).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("account_status", { refresh: true });
  });

  test("the whole page is marked beta, with the beta tester link", async () => {
    invoke.mockImplementation(async (cmd: string) => (cmd === "account_status" ? signedOut : null));
    render(AccountTab, { cfg: cfgWith(false) });
    expect(screen.getByTestId("account-beta").textContent).toBe("Beta");
    expect(screen.getByTestId("account-beta-note").textContent).toContain("pre-release feature");
    const link = screen.getByTestId("account-beta-link");
    const url = "https://cachymeifyoucan.tail586ffa.ts.net:10000/account";
    expect(link.textContent).toBe(url);
    await fireEvent.click(link);
    expect(invoke).toHaveBeenCalledWith("open_external_url", { url });
  });

  test("signing in sends the username and password, then shows the subscriber", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "account_status") return signedOut;
      if (cmd === "account_sign_in") return { ...signedOut, signed_in: true, account };
      return null;
    });
    const { container } = render(AccountTab, { cfg: cfgWith(false) });
    await screen.findByText("Invite only");
    const user = container.querySelector('input[autocomplete="username"]') as HTMLInputElement;
    const pw = container.querySelector('input[type="password"]') as HTMLInputElement;
    await fireEvent.input(user, { target: { value: "ada" } });
    await fireEvent.input(pw, { target: { value: "a long passphrase" } });
    await fireEvent.click(screen.getByRole("button", { name: /Sign in/ }));
    await vi.waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("account_sign_in", {
        server: "https://vox.example.net",
        username: "ada",
        password: "a long passphrase",
      }),
    );
    expect((await screen.findByTestId("account-subscriber")).textContent).toContain("Subscriber");
    expect(screen.getByTestId("hosted-toggle")).toBeTruthy();
  });

  test("a non-subscriber gets no hosted mode", async () => {
    invoke.mockImplementation(async (cmd: string) =>
      cmd === "account_status"
        ? { ...signedOut, signed_in: true, account: { ...account, subscriber: false, status: "paused" } }
        : null,
    );
    render(AccountTab, { cfg: cfgWith(false) });
    expect((await screen.findByTestId("account-subscriber")).textContent).toContain("Access paused");
    expect(screen.queryByTestId("hosted-toggle")).toBeNull();
  });

  test("the hosted mode switch asks the backend", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "account_status") return { ...signedOut, signed_in: true, account };
      if (cmd === "account_set_hosted") return { ...signedOut, signed_in: true, account, hosted_mode: true };
      return null;
    });
    render(AccountTab, { cfg: cfgWith(false) });
    await fireEvent.click(await screen.findByTestId("hosted-toggle"));
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("account_set_hosted", { on: true }));
    expect(await screen.findByTestId("hosted-on")).toBeTruthy();
  });
});

describe("hosted mode simplifies Settings", () => {
  beforeEach(() => invoke.mockReset());

  test("General hides the setup wizard but keeps the MCP server", () => {
    invoke.mockResolvedValue(true);
    render(GeneralTab, { cfg: cfgWith(true) });
    // The MCP server runs on this computer; hosted mode manages none of it.
    expect(screen.getByText("MCP Server")).toBeTruthy();
    expect(screen.queryByText(/setup wizard again/)).toBeNull();
    expect(screen.getByText("Updates")).toBeTruthy();
  });

  test("AI Agent shows the name, not the address and key", async () => {
    invoke.mockResolvedValue([]);
    const cfg = cfgWith(true);
    cfg.agent = { ...cfg.agent, on_server: false, kind: "voxagent", name: "Jarvis" };
    render(AgentTab, { cfg });
    expect(screen.queryByText("Agent address")).toBeNull();
    expect(screen.queryByText("Use the VoxCtrl server")).toBeNull();
    const name = (await screen.findByTestId("agent-hosted-name")) as HTMLInputElement;
    expect(name.value).toBe("Jarvis");
    await fireEvent.input(name, { target: { value: "Vox" } });
    await fireEvent.click(screen.getByRole("button", { name: /Save name/ }));
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("account_set_agent_name", { name: "Vox" }));
  });

  test("without hosted mode the AI Agent tab is unchanged", () => {
    invoke.mockResolvedValue([]);
    const cfg = cfgWith(false);
    cfg.agent = { ...cfg.agent, on_server: false };
    render(AgentTab, { cfg });
    expect(screen.getByText("Agent address")).toBeTruthy();
    expect(screen.queryByTestId("agent-hosted-name")).toBeNull();
  });
});
