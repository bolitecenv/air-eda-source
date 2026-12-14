// Skills over MCP (SEP-2640, extension `io.modelcontextprotocol/skills`).
//
// Every directory under skills/ that holds a SKILL.md is served as a skill:
// each file becomes a `skill://<skill-path>/<file-path>` resource, and the
// `skills/list` / `skills/get` methods return the verbatim frontmatter plus a
// sha256 digest and byte size for every file. Hosts verify reads against those
// digests, so the bytes we hash are exactly the bytes `resources/read` returns.
//
// Skills are read once at startup: content is static, so the digests are
// stable for the life of the process. A malformed skill fails the boot rather
// than being served unverifiable.

import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join, relative, sep } from "node:path";
import { INVALID_PARAMS, ProtocolError, type McpServer } from "@modelcontextprotocol/server";
import { parse as parseYaml } from "yaml";
import { z } from "zod";

export const SKILLS_EXTENSION = "io.modelcontextprotocol/skills";

// Per-skill limits every conforming host accepts (SEP-2640 "Limits").
const MAX_RESOURCES_PER_SKILL = 512;
const MAX_BYTES_PER_SKILL = 16 * 1024 * 1024;
// Agent Skills naming rule for `name` (and so for the final skill-path segment).
const SKILL_NAME = /^[a-z0-9]+(-[a-z0-9]+)*$/;

const MIME_TYPES: Record<string, string> = {
  ".md": "text/markdown",
  ".txt": "text/plain",
  ".json": "application/json",
  ".yaml": "application/yaml",
  ".yml": "application/yaml",
  ".py": "text/x-python",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".ts": "text/plain",
  ".sh": "text/x-shellscript",
  ".csv": "text/csv",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".pdf": "application/pdf",
};

interface SkillFile {
  uri: string;
  mimeType: string;
  bytes: Buffer;
  digest: string;
  size: number;
}

export interface Skill {
  /** URI of the skill's SKILL.md. */
  uri: string;
  frontmatter: Record<string, unknown> & { name: string; description: string };
  /** SKILL.md and every supporting file, nested skills' files included. */
  files: SkillFile[];
}

interface SkillEntry {
  uri: string;
  frontmatter: Record<string, unknown>;
  resources: Array<{ uri: string; digest: string; size: number }>;
}

function listFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true })
    .filter((entry) => !entry.name.startsWith("."))
    .flatMap((entry) => {
      const path = join(dir, entry.name);
      return entry.isDirectory() ? listFiles(path) : entry.isFile() ? [path] : [];
    })
    .sort();
}

function toPosix(path: string): string {
  return path.split(sep).join("/");
}

function parseFrontmatter(source: string, where: string): Skill["frontmatter"] {
  const match = /^---\r?\n([\s\S]*?)\r?\n---\r?\n/.exec(source);
  if (!match) throw new Error(`${where}: SKILL.md must begin with YAML frontmatter`);
  const data: unknown = parseYaml(match[1]);
  if (!data || typeof data !== "object" || Array.isArray(data)) {
    throw new Error(`${where}: frontmatter must be a YAML mapping`);
  }
  const fm = data as Record<string, unknown>;
  if (typeof fm.name !== "string" || typeof fm.description !== "string") {
    throw new Error(`${where}: frontmatter requires string 'name' and 'description'`);
  }
  return fm as Skill["frontmatter"];
}

function readSkillFile(root: string, path: string): SkillFile {
  const bytes = readFileSync(path);
  return {
    uri: `skill://${toPosix(relative(root, path))}`,
    mimeType: MIME_TYPES[extname(path).toLowerCase()] ?? "application/octet-stream",
    bytes,
    digest: `sha256:${createHash("sha256").update(bytes).digest("hex")}`,
    size: bytes.length,
  };
}

/** Load every skill under `root`. A missing root means no skills, not an error. */
export function loadSkills(root: string): Skill[] {
  try {
    if (!statSync(root).isDirectory()) return [];
  } catch {
    return [];
  }
  const files = new Map(listFiles(root).map((path) => [path, readSkillFile(root, path)]));
  const skills: Skill[] = [];
  for (const [path, file] of files) {
    if (!path.endsWith(`${sep}SKILL.md`)) continue;
    const skillDir = path.slice(0, -`${sep}SKILL.md`.length);
    const skillPath = toPosix(relative(root, skillDir));
    const frontmatter = parseFrontmatter(file.bytes.toString("utf8"), skillPath);
    if (!SKILL_NAME.test(frontmatter.name) || frontmatter.name.length > 64) {
      throw new Error(`${skillPath}: invalid skill name '${frontmatter.name}'`);
    }
    if (skillPath.split("/").at(-1) !== frontmatter.name) {
      throw new Error(`${skillPath}: directory name must equal frontmatter name '${frontmatter.name}'`);
    }
    const skillFiles = [...files.entries()]
      .filter(([other]) => other.startsWith(skillDir + sep))
      .map(([, f]) => f);
    const total = skillFiles.reduce((sum, f) => sum + f.size, 0);
    if (skillFiles.length > MAX_RESOURCES_PER_SKILL || total > MAX_BYTES_PER_SKILL) {
      throw new Error(`${skillPath}: exceeds ${MAX_RESOURCES_PER_SKILL} files or 16 MiB`);
    }
    skills.push({ uri: file.uri, frontmatter, files: skillFiles });
  }
  return skills;
}

function toEntry(skill: Skill): SkillEntry {
  return {
    uri: skill.uri,
    frontmatter: skill.frontmatter,
    resources: skill.files.map(({ uri, digest, size }) => ({ uri, digest, size })),
  };
}

/**
 * Serve `skills` over MCP: one resource per file, `skills/list`, `skills/get`,
 * and the extension declaration in the server capabilities.
 */
export function registerSkills(server: McpServer, skills: Skill[], assertCurrent: () => void): void {
  if (skills.length === 0) return;

  const skillByUri = new Map(skills.map((skill) => [skill.uri, skill]));
  // A nested skill's files also belong to the enclosing skill; register each URI once.
  const files = new Map(skills.flatMap((skill) => skill.files.map((f) => [f.uri, f] as const)));
  for (const file of files.values()) {
    const skill = skillByUri.get(file.uri);
    server.registerResource(
      skill ? skill.frontmatter.name : file.uri.slice("skill://".length),
      file.uri,
      {
        mimeType: file.mimeType,
        ...(skill ? { description: skill.frontmatter.description } : {}),
      },
      async () => {
        assertCurrent();
        return {
          contents: [
            file.mimeType.startsWith("text/") || file.mimeType.startsWith("application/json") ||
            file.mimeType === "application/yaml" || file.mimeType === "image/svg+xml"
              ? { uri: file.uri, mimeType: file.mimeType, text: file.bytes.toString("utf8") }
              : { uri: file.uri, mimeType: file.mimeType, blob: file.bytes.toString("base64") },
          ],
        };
      },
    );
  }

  // The catalog is small and static, so it is always returned as one complete page.
  server.server.setRequestHandler(
    "skills/list",
    { params: z.looseObject({ cursor: z.string().optional() }) },
    async () => {
      assertCurrent();
      return { skills: skills.map(toEntry) };
    },
  );
  server.server.setRequestHandler(
    "skills/get",
    { params: z.looseObject({ uri: z.string() }) },
    async ({ uri }) => {
      assertCurrent();
      const skill = skillByUri.get(uri);
      if (!skill) throw new ProtocolError(INVALID_PARAMS, `Unknown skill: ${uri}`, { uri });
      return { skill: toEntry(skill) };
    },
  );
  server.server.registerCapabilities({ extensions: { [SKILLS_EXTENSION]: {} } });
}

/** A one-line pointer for the server `instructions`, so hosts without skills support still see the URIs. */
export function describeSkills(skills: Skill[]): string {
  if (skills.length === 0) return "";
  return `\nWorkflow skills (resources/read before the matching task): ${skills.map((s) => s.uri).join(", ")}`;
}
