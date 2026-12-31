import { QUESTIONS, SYSTEM_ACTIONS, type OutputTarget } from "./routing-types";

/** The site only: the rest of a webhook address is often a secret. */
const site = (address?: string) => address?.match(/^https?:\/\/([^/?#]+)/i)?.[1] ?? address ?? "";

/** In plain words, what a command does. `others` names the commands in a routine. */
export function describeCommand(t: OutputTarget, others: OutputTarget[] = []): string {
  const words = (s?: string) => (s ?? "").replaceAll("{text}", "…your words…");
  const sends = t.words === "none" ? "a request" : "your words";
  switch (t.delivery) {
    case "open":
      return `Opens ${words(t.open)}`;
    case "keys":
      return `Presses ${t.keys} in the window you are using`;
    case "system":
      return SYSTEM_ACTIONS.find((a) => a.value === t.system_action)?.label ?? "System control";
    case "answer":
      if (t.question === "commands") return "Opens the list of everything you can say";
      return `${t.answer_mode === "show" ? "Shows" : t.answer_mode === "speak" ? "Says" : "Says and shows"} ${
        QUESTIONS.find((q) => q.value === t.question)?.answer ?? "an answer"
      }`;
    case "routine":
      return `Runs ${(t.steps ?? []).map((s) => others.find((o) => o.id === s.target)?.label ?? s.target).join(", then ")}`;
    case "file":
      return `Adds a line to ${t.file_path}`;
    case "clipboard":
      return "Copies your words to the clipboard";
    case "http":
      return `Sends ${sends} to ${site(t.http_url)}`;
    case "webhook":
      return `Sends ${sends} to ${site(t.webhook_url)}`;
    case "chat": {
      const who = t.chat_provider === "voxai" ? "Vox AI" : `${t.chat_model} at ${t.chat_url}`;
      const then: Record<string, string> = {
        speak: "and says the reply",
        inject: "and types the reply where your cursor is",
        clipboard: "and copies the reply",
      };
      return `Sends your words to ${who} ${t.chat_provider === "voxai" ? "" : (then[t.chat_reply_mode] ?? "")}`.trim();
    }
    case "exec":
      return `Runs ${words(t.command)}`;
    case "speak":
      return "Reads your words aloud";
    case "mcp":
      return `Uses the MCP tool ${t.mcp_tool}`;
    case "socket":
    case "pipe":
    case "dbus":
      return "Sends your words to another program";
    default:
      return "Types your words where your cursor is";
  }
}
