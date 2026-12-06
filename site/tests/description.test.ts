import { describe, expect, it } from "vitest";
import { extractDescription } from "../src/lib/description";

describe("extractDescription", () => {
  it("prefers an explicit frontmatter description", () => {
    const body = "# Title\n\nBody paragraph.";
    expect(extractDescription(body, "  Custom summary.  ")).toBe("Custom summary.");
  });

  it("skips headings, containers, callouts, code fences, and tables", () => {
    const body = [
      "# Quickstart",
      "",
      "::: info Requirements",
      "Python 3.10+ is required.",
      ":::",
      "",
      "> [!NOTE]",
      "> Callout note.",
      "",
      "```python",
      "import gem",
      "```",
      "",
      "| Col | Val |",
      "|---|---|",
      "| A | B |",
      "",
      "Parse a `.dem` replay with [`gem.parse()`](../reference/api.md) and **inspect** `player_summary`.",
      "",
      "Second paragraph.",
    ].join("\n");

    expect(extractDescription(body)).toBe(
      "Parse a .dem replay with gem.parse() and inspect player_summary.",
    );
  });

  it("skips figure blocks and snippet imports", () => {
    const body = [
      "# Fights",
      "",
      "::: figure fights",
      "**Figure 1.** Caption inside figure.",
      ":::",
      "",
      "<<< @/examples/cookbook/fights.py{python}",
      "",
      "gem detects fights from hero deaths in the combat log.",
    ].join("\n");

    expect(extractDescription(body)).toBe(
      "gem detects fights from hero deaths in the combat log.",
    );
  });

  it("truncates cleanly at a word boundary", () => {
    const long =
      "gem turns Source 2 replay binaries into structured Python objects, pandas DataFrames, JSON documents, and Parquet datasets for offline Dota 2 match analysis without API keys.";
    const result = extractDescription(long, undefined, 100);
    expect(result).toBeDefined();
    expect(result!.length).toBeLessThanOrEqual(101);
    expect(result!.endsWith("…")).toBe(true);
    expect(result).not.toMatch(/\s…$/);
  });

  it("returns undefined when no prose paragraph exists", () => {
    const body = [
      "# Reports",
      "",
      "> [!NOTE]",
      "> Removed in 0.14.",
    ].join("\n");
    expect(extractDescription(body)).toBeUndefined();
  });
});
