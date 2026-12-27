import { describe, test, expect, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/svelte";
import { readdirSync, readFileSync } from "node:fs";
import ReleaseNotes from "../../src/lib/Update/ReleaseNotes.svelte";
import { parseInline, parseNotes } from "../../src/lib/Update/release-notes";

const openExternal = vi.fn();
vi.mock("@tauri-apps/plugin-shell", () => ({ open: (url: string) => openExternal(url) }));

const text = (s: string) => ({ type: "text", text: s });

describe("release notes", () => {
  test("wrapped lines are joined, so paragraphs and list items flow", () => {
    expect(parseNotes("One\ntwo.\n\n- first\n  point\n- second\n  1. nested")).toEqual([
      { type: "paragraph", inline: [text("One two.")] },
      { type: "item", marker: "•", depth: 0, inline: [text("first point")] },
      { type: "item", marker: "•", depth: 0, inline: [text("second")] },
      { type: "item", marker: "1.", depth: 1, inline: [text("nested")] },
    ]);
  });

  test("each release gets one title, not three", () => {
    const blocks = parseNotes("## v1.0.70\n## What's new in 1.0.70\n\n# VoxCtrl 1.0.70\n\n### Fixes\nHi");
    expect(blocks.map((b) => b.type)).toEqual(["version", "heading", "paragraph"]);
  });

  test("bold, italics, code and links", () => {
    expect(parseInline("**Bold `x`** *it* `a*b*` [site](https://voxctrl.com) [doc](../a.md)")).toEqual([
      { type: "strong", text: "Bold x" },
      text(" "),
      { type: "em", text: "it" },
      text(" "),
      { type: "code", text: "a*b*" },
      text(" "),
      { type: "link", text: "site", url: "https://voxctrl.com" },
      text(" "),
      text("doc"),
    ]);
  });

  test("marks that are not formatting stay as written", () => {
    for (const s of ["2 * 3 * 4", "a ** b", "`open", "[x] done"]) expect(parseInline(s)).toEqual([text(s)]);
  });

  test("HTML in the notes is shown, never run", () => {
    const { container } = render(ReleaseNotes, { notes: "<img src=x onerror=alert(1)> **<b>hi</b>**" });
    expect(container.querySelector("img, b")).toBeNull();
    expect(container.textContent).toContain("<img src=x");
  });

  test("only https links open, in the browser", async () => {
    render(ReleaseNotes, { notes: "[site](https://voxctrl.com) [bad](javascript:alert)" });
    await fireEvent.click(screen.getByText("site"));
    expect(openExternal).toHaveBeenCalledWith("https://voxctrl.com");
    expect(screen.getAllByRole("button")).toHaveLength(1);
  });

  test("no real release note leaves bold marks on screen", () => {
    const dir = "docs/release-notes";
    for (const file of readdirSync(dir).filter((f) => f.endsWith(".md"))) {
      const shown = parseNotes(readFileSync(`${dir}/${file}`, "utf8"))
        .flatMap((b) => ("inline" in b ? b.inline : []))
        .filter((p) => p.type !== "code")
        .map((p) => p.text)
        .join("");
      expect(shown, file).not.toContain("**");
    }
  });
});
