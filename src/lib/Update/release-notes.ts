/**
 * The little Markdown that VoxCtrl's release notes use, turned into data for
 * ReleaseNotes.svelte: headings, paragraphs, lists, code, quotes, bold,
 * italics and links. Anything else is shown as it was written.
 *
 * Not a Markdown library, to keep the app small, and it never makes HTML: the
 * text comes from the network, and Svelte escapes every piece of it.
 */

export type Inline =
  | { type: "text" | "strong" | "em" | "code"; text: string }
  | { type: "link"; text: string; url: string };

export type Block =
  | { type: "version"; text: string }
  | { type: "heading"; level: number; inline: Inline[] }
  | { type: "paragraph" | "quote"; inline: Inline[] }
  | { type: "item"; marker: string; depth: number; inline: Inline[] }
  | { type: "code"; text: string };

/** Titles that only repeat the version its section already starts with. */
const REPEATED_TITLE = /^(what's new in|voxctrl) v?\d+(\.\d+)+\S*$/i;
const VERSION = /^v\d+(\.\d+)+\S*$/;

export function parseInline(source: string): Inline[] {
  const out: Inline[] = [];
  const pattern =
    /`([^`]+)`|\*\*(.+?)\*\*|\*([^\s*](?:[^*]*[^\s*])?)\*|\[([^\]]+)\]\(([^)\s]+)\)/g;
  let at = 0;
  const text = (value: string) => {
    if (value) out.push({ type: "text", text: value });
  };
  for (const match of source.matchAll(pattern)) {
    text(source.slice(at, match.index));
    at = match.index + match[0].length;
    const [, code, strong, em, label, url] = match;
    if (code !== undefined) out.push({ type: "code", text: code });
    else if (strong !== undefined) out.push({ type: "strong", text: plain(strong) });
    else if (em !== undefined) out.push({ type: "em", text: plain(em) });
    // Links into the repository's docs are relative and lead nowhere here.
    else if (/^https:\/\//.test(url)) out.push({ type: "link", text: plain(label), url });
    else text(plain(label));
  }
  text(source.slice(at));
  return out;
}

/** The words inside bold, italics or a link, without marks of their own. */
function plain(source: string): string {
  return source.replace(/\[([^\]]+)\]\([^)\s]+\)/g, "$1").replace(/[`*]/g, "");
}

export function parseNotes(source: string): Block[] {
  const blocks: Block[] = [];
  // The block that a wrapped line still belongs to.
  let open: { type: "paragraph" | "quote" | "item"; text: string; marker: string; depth: number } | null = null;
  let code: string[] | null = null;

  const close = () => {
    if (!open) return;
    const inline = parseInline(open.text);
    if (open.type === "item") blocks.push({ type: "item", marker: open.marker, depth: open.depth, inline });
    else blocks.push({ type: open.type, inline });
    open = null;
  };

  for (const line of source.replace(/\r\n/g, "\n").split("\n")) {
    if (/^\s*```/.test(line)) {
      if (code) {
        blocks.push({ type: "code", text: code.join("\n") });
        code = null;
      } else {
        close();
        code = [];
      }
      continue;
    }
    if (code) {
      code.push(line);
      continue;
    }

    const heading = line.match(/^(#{1,6})\s+(.*?)\s*$/);
    const item = line.match(/^(\s*)([-*]|\d+\.)\s+(.*)$/);
    const quote = line.match(/^>\s?(.*)$/);
    const words = line.trim();

    if (!words) {
      close();
    } else if (heading) {
      close();
      const [, marks, title] = heading;
      if (VERSION.test(title)) blocks.push({ type: "version", text: title });
      else if (!REPEATED_TITLE.test(title)) {
        blocks.push({ type: "heading", level: marks.length, inline: parseInline(title) });
      }
    } else if (item) {
      close();
      const [, indent, marker, text] = item;
      open = {
        type: "item",
        text,
        marker: /\d/.test(marker) ? marker : "•",
        depth: Math.min(Math.floor(indent.length / 2), 3),
      };
    } else if (quote) {
      if (open?.type === "quote") open.text += ` ${quote[1].trim()}`;
      else {
        close();
        open = { type: "quote", text: quote[1].trim(), marker: "", depth: 0 };
      }
    } else if (open) {
      open.text += ` ${words}`;
    } else {
      open = { type: "paragraph", text: words, marker: "", depth: 0 };
    }
  }
  close();
  // Notes cut short inside a code block.
  if (code) blocks.push({ type: "code", text: code.join("\n") });
  return blocks;
}
