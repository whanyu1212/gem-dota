/**
 * Extract a plain-text meta description from a Markdown doc page.
 * Uses an explicit frontmatter description when provided; otherwise reads the
 * first prose paragraph outside headings, containers, callouts, code, and tables.
 */

const BLOCK_HTML_RE = /^<(?:\/?(?:div|table|thead|tbody|tr|th|td|p|figure|figcaption|aside|details|summary|ul|ol|li|pre|blockquote)\b|!--)/i;

function cleanMarkdown(text: string): string {
  return text
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/__([^_]+)__/g, "$1")
    .replace(/\*([^*]+)\*/g, "$1")
    .replace(/(^|[^\w])_([^_]+)_([^\w]|$)/g, "$1$2$3")
    .replace(/<[^>]+>/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

function truncateAtWord(text: string, maxLength: number): string {
  if (text.length <= maxLength) return text;
  const slice = text.slice(0, maxLength).trimEnd();
  const lastSpace = slice.lastIndexOf(" ");
  const base = lastSpace > Math.floor(maxLength * 0.5) ? slice.slice(0, lastSpace) : slice;
  return `${base.replace(/[,:;.\-—]+$/, "")}…`;
}

export function extractDescription(
  body: string,
  explicit?: string,
  maxLength = 160,
): string | undefined {
  const custom = explicit?.trim();
  if (custom) return custom;

  const lines = body.split(/\r?\n/);
  const paragraph: string[] = [];
  let inFence = false;
  let inContainer = false;

  for (const rawLine of lines) {
    const line = rawLine.trim();

    if (line.startsWith("```") || line.startsWith("~~~")) {
      if (paragraph.length) break;
      inFence = !inFence;
      continue;
    }
    if (inFence) continue;

    if (line.startsWith(":::")) {
      if (paragraph.length) break;
      inContainer = !inContainer && line !== ":::";
      continue;
    }
    if (inContainer) continue;

    const isSkipLine =
      line === "" ||
      line.startsWith("#") ||
      /^[-*_]{3,}$/.test(line) ||
      line.startsWith("<<<") ||
      line.startsWith(">") ||
      line.startsWith("|") ||
      line.startsWith("![") ||
      /^[-*+]\s+/.test(line) ||
      /^\d+\.\s+/.test(line) ||
      BLOCK_HTML_RE.test(line);

    if (isSkipLine) {
      if (paragraph.length) break;
      continue;
    }

    paragraph.push(line);
  }

  if (!paragraph.length) return undefined;
  const cleaned = cleanMarkdown(paragraph.join(" "));
  if (!cleaned) return undefined;
  return truncateAtWord(cleaned, maxLength);
}
