const MD_EXT = /\.(?:md|mdx|markdown|txt)$/i;
const STRICT_MD_EXT = /\.(?:md|mdx|markdown)$/i;
const CODE_EXT =
  /\.(?:rs|ts|tsx|js|jsx|mjs|cjs|mts|cts|json|jsonc|toml|yaml|yml|ini|conf|cfg|lock|css|scss|sass|less|html|htm|xml|svg|py|pyi|go|mod|sum|swift|kt|kts|java|c|cc|cpp|cxx|h|hh|hpp|sh|bash|zsh|fish|ps1|sql|graphql|gql|proto|prisma|rb|php|lua|zig|nix|ex|exs|erl|hs|ml|mli|diff|patch|log|csv|tsv|vue|svelte|astro)$/i;
const BARE_PROJECT_FILES =
  /^(?:Cargo\.toml|package\.json|tsconfig\.json|Makefile|Dockerfile|Containerfile|Justfile)$/i;

// Characters that never appear in a plain file path an agent would mention.
const BAD_CHARS = /[\s<>|*?"`$(){}[\]\\]/;

export interface ParsedChatFileTarget {
  path: string;
  line?: number;
}

export function isMarkdownFilePath(path: string): boolean {
  return STRICT_MD_EXT.test(path.trim());
}

/**
 * Returns the cleaned markdown file path if `text` (inline code content or a link href) names one,
 * else null. Accepts relative, absolute and `file://` paths; strips `:line[:col]` and `#fragment`.
 */
export function parseMarkdownPath(text: string): string | null {
  let s = text.trim();
  if (!s || s.length > 1024) return null;
  if (/^(?:https?|mailto|data|javascript):/i.test(s) || s.startsWith("#")) return null;
  let decoded = false;
  if (s.startsWith("file://")) {
    s = s.slice("file://".length).replace(/#.*$/, "");
    // Validate the still-encoded form (a file URL has no raw spaces); the decoded path may have them.
    if (BAD_CHARS.test(s)) return null;
    try {
      s = decodeURIComponent(s);
    } catch {
      return null;
    }
    decoded = true;
  }
  s = s.replace(/#.*$/, "").replace(/:\d+(?::\d+)?$/, "");
  if (!s || (!decoded && BAD_CHARS.test(s)) || s.includes("\0") || !STRICT_MD_EXT.test(s)) {
    return null;
  }
  return s;
}

/**
 * Parses a workspace/plan file reference (markdown, text, or pathed source/config files) from chat.
 * Bare filenames without `/` are only matched for markdown/text or well-known root manifest files
 * so expressions like `main.rs` or `console.log` are not turned into false-positive chips.
 */
export function parseChatFileTarget(text: string): ParsedChatFileTarget | null {
  let s = text.trim();
  if (!s || s.length > 1024) return null;
  if (/^(?:https?|mailto|data|javascript):/i.test(s) || s.startsWith("#")) return null;

  let decoded = false;
  let line: number | undefined;

  if (s.startsWith("file://")) {
    const rawNoScheme = s.slice("file://".length);
    const fragIdx = rawNoScheme.indexOf("#");
    const frag = fragIdx >= 0 ? rawNoScheme.slice(fragIdx + 1) : "";
    const lineMatch = /^L(\d+)/i.exec(frag);
    if (lineMatch) line = Number.parseInt(lineMatch[1], 10);
    s = fragIdx >= 0 ? rawNoScheme.slice(0, fragIdx) : rawNoScheme;
    if (BAD_CHARS.test(s)) return null;
    try {
      s = decodeURIComponent(s);
    } catch {
      return null;
    }
    decoded = true;
  } else {
    const fragIdx = s.indexOf("#");
    if (fragIdx >= 0) {
      const frag = s.slice(fragIdx + 1);
      const lineMatch = /^L(\d+)/i.exec(frag);
      if (lineMatch) line = Number.parseInt(lineMatch[1], 10);
      s = s.slice(0, fragIdx);
    }
  }

  const colonLine = /:(\d+)(?::\d+)?$/.exec(s);
  if (colonLine) {
    if (line === undefined) line = Number.parseInt(colonLine[1], 10);
    s = s.slice(0, colonLine.index);
  }

  if (!s || (!decoded && BAD_CHARS.test(s)) || s.includes("\0")) return null;

  const isMarkdownOrText = MD_EXT.test(s);
  const hasPathSep = s.includes("/");
  const baseName = hasPathSep ? s.slice(s.lastIndexOf("/") + 1) : s;
  const isAllowedCode =
    (hasPathSep || decoded || BARE_PROJECT_FILES.test(s)) &&
    (CODE_EXT.test(s) || BARE_PROJECT_FILES.test(baseName));

  if (!isMarkdownOrText && !isAllowedCode) return null;
  return line && Number.isFinite(line) && line > 0 ? { path: s, line } : { path: s };
}

/** Resolves `target` against the directory of `basePath` (both workspace-relative or absolute). */
export function resolveSiblingPath(basePath: string, target: string): string {
  if (target.startsWith("/") || target.startsWith("~/")) return target;
  const baseDir = basePath.includes("/") ? basePath.slice(0, basePath.lastIndexOf("/")) : "";
  const absolute = basePath.startsWith("/");
  const out: string[] = [];
  for (const seg of `${baseDir}/${target}`.split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === ".." && out.length > 0 && out[out.length - 1] !== "..") out.pop();
    else out.push(seg);
  }
  return (absolute ? "/" : "") + out.join("/");
}
