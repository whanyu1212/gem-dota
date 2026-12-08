import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { relative, resolve } from "node:path";
import { getCollection, type CollectionEntry } from "astro:content";
import { SECTIONS, type NavGroup, type Section } from "../nav";
import { extractDescription } from "./description";
import { lastEdits } from "./git";

export type DocEntry = CollectionEntry<"docs">;

// Astro runs from site/ (its project root), and entry.filePath is relative to it.
// import.meta.url would point into the bundled build output, not src/.
const siteRoot = process.cwd();
const repoRoot = resolve(siteRoot, "..");
export const REPO_URL = "https://github.com/whanyu1212/gem-dota";

/** Whether the entry is a folder's index page (x/index.md, or index.md at the root). */
export function isIndexPage(entry: DocEntry): boolean {
  return entry.id === "index" || entry.id.endsWith("/index");
}

/** The folder an index page stands for: "" for a root index.md, "x" for x/index.md. */
export function indexFolder(entry: DocEntry): string {
  return entry.id === "index" ? "" : entry.id.slice(0, -"/index".length);
}

/** The page's path without the base, e.g. "/guides/01_quickstart" or "/reference/". */
export function pagePath(entry: DocEntry): string {
  if (entry.id === "index") return "/";
  return isIndexPage(entry) ? `/${indexFolder(entry)}/` : `/${entry.id}`;
}

/** The title: frontmatter `title`, else the first `# heading`, without Markdown code marks. */
export function pageTitle(entry: DocEntry): string {
  const heading = /^#\s+(.+?)\s*#*\s*$/m.exec(entry.body ?? "")?.[1];
  return (entry.data.title ?? heading ?? entry.id).replace(/`/g, "");
}

/** Meta description: frontmatter `description`, else the first prose paragraph. */
export function pageDescription(entry: DocEntry): string | undefined {
  return extractDescription(entry.body ?? "", entry.data.description);
}

export async function getDocs(): Promise<DocEntry[]> {
  return getCollection("docs");
}

/** The file's path from the repository root, e.g. "site/src/content/docs/guides/01_quickstart.md". */
export function repoPath(entry: DocEntry): string {
  return relative(repoRoot, resolve(siteRoot, entry.filePath!));
}

let lastCommits: Map<string, string> | undefined;

/** When the page's file last changed (ISO date), from one `git log` over the repo. */
export function lastUpdated(entry: DocEntry): string | undefined {
  if (!lastCommits) {
    try {
      const log = execFileSync("git", ["log", "--format=@%cI", "--name-status", "-M", "--", "."], {
        cwd: repoRoot,
        encoding: "utf8",
        maxBuffer: 256 * 1024 * 1024,
      });
      lastCommits = lastEdits(log);
    } catch {
      // Not a git checkout: pages show no date.
      lastCommits = new Map();
    }
  }
  return lastCommits.get(repoPath(entry));
}

/** The package version from pyproject.toml. */
export const VERSION =
  /^version\s*=\s*"([^"]+)"/m.exec(readFileSync(resolve(repoRoot, "pyproject.toml"), "utf8"))?.[1] ?? "";

/** Short content hash of public/favicon.svg for cache-busting the tab icon. */
export const FAVICON_HASH = createHash("sha256")
  .update(readFileSync(resolve(siteRoot, "public/favicon.svg")))
  .digest("hex")
  .slice(0, 8);

const PUBLIC_API_ORDER = [
  "reference/api",
  "reference/models",
  "reference/dataframes",
  "reference/batch",
  "reference/analysis",
  "reference/catalog",
  "reference/constants",
  "reference/enums",
  "reference/assembly",
  "reference/combat_aggregator",
];

const PARSER_INTERNALS_ORDER = [
  "reference/parser",
  "reference/stream",
  "reference/reader",
  "reference/sendtable",
  "reference/field_decoder",
  "reference/field_path",
  "reference/field_state",
  "reference/string_table",
  "reference/entities",
  "reference/game_events",
  "reference/combatlog",
];

/** The Reference sidebar, built from the reference pages. */
export function referenceGroups(docs: DocEntry[]): NavGroup[] {
  const pages = docs.filter((entry) => entry.id.startsWith("reference/") && !isIndexPage(entry));
  const item = (entry: DocEntry) => ({ text: pageTitle(entry), link: pagePath(entry) });
  const byTitle = (a: { text: string }, b: { text: string }) => a.text.localeCompare(b.text);
  const byOrder = (order: string[]) => (a: DocEntry, b: DocEntry) => {
    const ia = order.indexOf(a.id);
    const ib = order.indexOf(b.id);
    if (ia !== -1 && ib !== -1) return ia - ib;
    if (ia !== -1) return -1;
    if (ib !== -1) return 1;
    return pageTitle(a).localeCompare(pageTitle(b));
  };

  const internalsSet = new Set(PARSER_INTERNALS_ORDER);
  const modulePages = pages.filter(
    (entry) => !entry.id.startsWith("reference/extractors/") && entry.id !== "reference/reports",
  );
  const publicPages = modulePages
    .filter((entry) => !internalsSet.has(entry.id))
    .sort(byOrder(PUBLIC_API_ORDER))
    .map(item);
  const internalPages = modulePages
    .filter((entry) => internalsSet.has(entry.id))
    .sort(byOrder(PARSER_INTERNALS_ORDER))
    .map(item);

  return [
    { text: "Reference", items: [{ text: "Overview", link: "/reference/" }] },
    { text: "Public API & Output", items: publicPages },
    {
      text: "Extractors",
      items: [
        { text: "Overview", link: "/reference/extractors/" },
        ...pages.filter((entry) => entry.id.startsWith("reference/extractors/")).map(item).sort(byTitle),
      ],
    },
    { text: "Parser Internals", items: internalPages },
  ];
}

/** The page's section, with the Reference sidebar filled in. */
export function sectionFor(path: string, docs: DocEntry[]): Section | undefined {
  const section = SECTIONS.find((s) => s.contains(path));
  if (section?.key === "reference") return { ...section, groups: referenceGroups(docs) };
  return section;
}
