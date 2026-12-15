// One immutable snapshot per MCP connection. Never combine cached instructions
// from an earlier version with tool implementations from a different build.
import { createHash } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { loadSkills, type Skill } from "./skills.js";

const manifestName = "skill-bundle.json";
const stages = {
  schematic: ["schematic-capture", "editor-operations"],
  rules: ["manufacturing-profile"],
  placement: ["pcb-placement"],
  fanout: ["hdi-design"],
  routing: ["power-integrity", "diff-pair-routing", "manual-routing", "length-matching", "routing-recovery", "editor-operations", "pcb-text"],
  release: ["release-gate"],
};
export function stageSkills(stage: unknown) {
  return typeof stage === "string" && Object.hasOwn(stages, stage)
    ? stages[stage as keyof typeof stages].map((name) => "air-eda-" + name)
    : ["air-eda-board-workflow"];
}

function inventory(skills: Skill[]) {
  const entries = skills.map((s) => [s.uri, s.files.map((f) => [f.uri, f.digest])]);
  return "sha256:" + createHash("sha256").update(JSON.stringify(entries)).digest("hex");
}

export function verifyBundle(skills: Skill[]) {
  const files = new Set(skills.flatMap((s) => s.files.map((f) => f.uri)));
  const required = ["board-workflow", "cpu-module", "qrb2210", ...Object.values(stages).flat()];
  for (const name of required) {
    if (!files.has("skill://air-eda-" + name + "/SKILL.md")) throw new Error("Missing workflow skill: " + name);
  }
  for (const skill of skills) {
    const text = skill.files.find((f) => f.uri === skill.uri)!.bytes.toString("utf8");
    for (const match of text.matchAll(/skill:\/\/[a-z0-9-]+\/SKILL\.md|\]\((references\/[^)]+)\)/g)) {
      const uri = match[1] ? skill.uri.slice(0, skill.uri.lastIndexOf("/") + 1) + match[1] : match[0];
      if (!files.has(uri)) throw new Error("Missing skill reference: " + uri);
    }
  }
  return inventory(skills);
}

// Called after electron-builder copies extraResources and before signing.
export function stampBundle(source: string, packaged: string, version: string) {
  const expected = verifyBundle(loadSkills(join(source, "skills")));
  const skills = loadSkills(join(packaged, "skills"));
  if (verifyBundle(skills) !== expected) throw new Error("Packaged skills differ from the build inputs");
  writeFileSync(join(packaged, manifestName), JSON.stringify({ version, revision: expected }) + "\n");
}

export function openBundle(root: string) {
  const skills = loadSkills(join(root, "skills"));
  const revision = inventory(skills);
  const path = join(root, manifestName);
  const readManifest = () => JSON.parse(readFileSync(path, "utf8")) as { version: string; revision: string };
  const manifest = existsSync(path) ? readManifest() : undefined;
  if (manifest && (!/^\d+\.\d+\.\d+$/.test(manifest.version) || manifest.revision !== revision))
    throw new Error("AIR-EDA skill bundle is inconsistent. Reinstall the matching desktop build.");
  const version = manifest?.version ?? null;
  function status() {
    let reconnect_required = false;
    if (manifest) {
      try {
        const installed = readManifest();
        reconnect_required = installed.version !== version || installed.revision !== revision;
        const state = process.env.AIR_EDA_DESKTOP_STATE;
        if (state && existsSync(state)) {
          const running = JSON.parse(readFileSync(state, "utf8"));
          if (running.version && running.version !== version) reconnect_required = true;
        }
      } catch {
        reconnect_required = true;
      }
    }
    return { app_version: version, revision, reconnect_required };
  }
  function list() {
    return {
      ...status(),
      skills: skills.map((s) => ({
        name: s.frontmatter.name,
        description: s.frontmatter.description,
        uri: s.uri,
        resources: s.files.map((f) => f.uri),
      })),
    };
  }
  function assertCurrent() {
    const current = status();
    if (current.reconnect_required) throw new Error("AIR-EDA changed. Reconnect MCP, then list_skills again.");
    return current;
  }
  function read(name: string, reference?: string) {
    const current = assertCurrent();
    const matches = skills.filter((s) => s.uri === name || s.frontmatter.name === name);
    if (matches.length !== 1) throw new Error("Select a unique skill URI from list_skills");
    const skill = matches[0];
    const uri = !reference
      ? skill.uri
      : reference.startsWith("skill://")
        ? reference
        : skill.uri.slice(0, skill.uri.lastIndexOf("/") + 1) + reference;
    // Only lookup in the preloaded catalog. No caller-controlled filesystem reads.
    const file = skill.files.find((f) => f.uri === uri);
    if (!file || !file.mimeType.startsWith("text/"))
      throw new Error("Choose a listed text resource of this skill");
    return { ...current, uri, digest: file.digest, text: file.bytes.toString("utf8") };
  }
  return { skills, status, assertCurrent, list, read, version, revision };
}
