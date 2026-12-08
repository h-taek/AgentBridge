#!/usr/bin/env node
// @agentbridge-helper-version 0.8.0
"use strict";
var __defProp = Object.defineProperty;
var __getOwnPropDesc = Object.getOwnPropertyDescriptor;
var __getOwnPropNames = Object.getOwnPropertyNames;
var __hasOwnProp = Object.prototype.hasOwnProperty;
var __esm = (fn, res) => function __init() {
  return fn && (res = (0, fn[__getOwnPropNames(fn)[0]])(fn = 0)), res;
};
var __export = (target, all) => {
  for (var name in all)
    __defProp(target, name, { get: all[name], enumerable: true });
};
var __copyProps = (to, from, except, desc) => {
  if (from && typeof from === "object" || typeof from === "function") {
    for (let key of __getOwnPropNames(from))
      if (!__hasOwnProp.call(to, key) && key !== except)
        __defProp(to, key, { get: () => from[key], enumerable: !(desc = __getOwnPropDesc(from, key)) || desc.enumerable });
  }
  return to;
};
var __toCommonJS = (mod) => __copyProps(__defProp({}, "__esModule", { value: true }), mod);

// packages/core/src/globalInject.ts
var globalInject_exports = {};
__export(globalInject_exports, {
  extractInvocationNum: () => extractInvocationNum,
  extractSessionIdFromStdin: () => extractSessionIdFromStdin
});
function parseStdin(stdinRaw) {
  if (!stdinRaw || !stdinRaw.trim()) return null;
  let obj;
  try {
    obj = JSON.parse(stdinRaw);
  } catch {
    return null;
  }
  if (!obj || typeof obj !== "object" || Array.isArray(obj)) return null;
  return obj;
}
function extractSessionIdFromStdin(stdinRaw, agent) {
  const rec = parseStdin(stdinRaw);
  if (!rec) return "";
  const keys = agent === "agy" ? ["conversationId", "conversation_id"] : agent === "codex" ? ["session_id"] : [];
  for (const k of keys) {
    const v = rec[k];
    if (typeof v === "string" && v.trim()) return v;
  }
  return "";
}
function extractInvocationNum(stdinRaw) {
  const v = parseStdin(stdinRaw)?.invocationNum;
  return typeof v === "number" && Number.isFinite(v) ? v : null;
}
var init_globalInject = __esm({
  "packages/core/src/globalInject.ts"() {
    "use strict";
  }
});

// packages/core/src/storageRoot.ts
function getStorageRoot() {
  return (0, import_path.join)((0, import_os.homedir)(), "agentbridge");
}
var import_os, import_path;
var init_storageRoot = __esm({
  "packages/core/src/storageRoot.ts"() {
    "use strict";
    import_os = require("os");
    import_path = require("path");
  }
});

// packages/core/src/globalPaths.ts
var globalPaths_exports = {};
__export(globalPaths_exports, {
  DEFAULT_PROFILE_ID: () => DEFAULT_PROFILE_ID,
  assertProfileSegment: () => assertProfileSegment,
  getGlobalDir: () => getGlobalDir,
  profileDir: () => profileDir,
  profileDocsDir: () => profileDocsDir,
  profileIndexPath: () => profileIndexPath,
  profileMetaPath: () => profileMetaPath,
  profilesRoot: () => profilesRoot,
  projectsRoot: () => projectsRoot,
  proposalsDir: () => proposalsDir
});
function getGlobalDir(rootOverride) {
  return (0, import_node_path.join)(rootOverride ?? getStorageRoot(), "global");
}
function profilesRoot(globalDir) {
  return (0, import_node_path.join)(globalDir, "profiles");
}
function projectsRoot(globalDir) {
  return (0, import_node_path.join)(globalDir, "projects");
}
function scopeRoot(globalDir, scope) {
  return scope === "project" ? projectsRoot(globalDir) : profilesRoot(globalDir);
}
function assertProfileSegment(profileId) {
  const v = String(profileId ?? "");
  if (!v || v === "." || v === ".." || /[\\/\u0000]/.test(v)) {
    throw new Error(`Invalid profileId "${v}": must be a single path segment.`);
  }
  return v;
}
function profileDir(globalDir, profileId, scope = "user") {
  return (0, import_node_path.join)(scopeRoot(globalDir, scope), assertProfileSegment(profileId));
}
function profileMetaPath(globalDir, profileId, scope = "user") {
  return (0, import_node_path.join)(profileDir(globalDir, profileId, scope), "profile.json");
}
function profileIndexPath(globalDir, profileId, scope = "user") {
  return (0, import_node_path.join)(profileDir(globalDir, profileId, scope), "index.md");
}
function profileDocsDir(globalDir, profileId, scope = "user") {
  return (0, import_node_path.join)(profileDir(globalDir, profileId, scope), "docs");
}
function proposalsDir(globalDir, profileId, scope = "user") {
  return (0, import_node_path.join)(profileDir(globalDir, profileId, scope), "proposals");
}
var import_node_path, DEFAULT_PROFILE_ID;
var init_globalPaths = __esm({
  "packages/core/src/globalPaths.ts"() {
    "use strict";
    import_node_path = require("node:path");
    init_storageRoot();
    DEFAULT_PROFILE_ID = "default";
  }
});

// packages/core/src/fileLock.ts
function isPidAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}
async function tryBreakStaleLock(lockDir) {
  let meta = null;
  try {
    meta = JSON.parse(await import_fs.promises.readFile((0, import_path2.join)(lockDir, "meta.json"), "utf8"));
  } catch {
  }
  let stale;
  if (meta) {
    stale = !isPidAlive(meta.pid) || Date.now() - meta.acquiredAt > STALE_LOCK_MS;
  } else {
    try {
      const stat = await import_fs.promises.stat(lockDir);
      stale = Date.now() - stat.mtimeMs > STALE_LOCK_MS;
    } catch {
      return true;
    }
  }
  if (!stale) return false;
  const tmpDir = `${lockDir}.breaking.${process.pid}.${Date.now()}`;
  try {
    await import_fs.promises.rename(lockDir, tmpDir);
  } catch {
    return false;
  }
  await import_fs.promises.rm(tmpDir, { recursive: true, force: true });
  return true;
}
async function withFileLock(targetDir, fn) {
  const lockDir = (0, import_path2.join)(targetDir, ".lock");
  await import_fs.promises.mkdir(targetDir, { recursive: true });
  const deadline = Date.now() + ACQUIRE_TIMEOUT_MS;
  let acquiredAt;
  for (; ; ) {
    try {
      await import_fs.promises.mkdir(lockDir);
      acquiredAt = Date.now();
      break;
    } catch (err) {
      if (err.code !== "EEXIST") throw err;
      const broken = await tryBreakStaleLock(lockDir);
      if (!broken) {
        if (Date.now() > deadline) {
          throw new Error(`fileLock: timeout acquiring ${lockDir}`);
        }
        await new Promise((r) => setTimeout(r, RETRY_INTERVAL_MS));
      }
    }
  }
  try {
    const meta = { pid: process.pid, acquiredAt };
    await import_fs.promises.writeFile((0, import_path2.join)(lockDir, "meta.json"), JSON.stringify(meta), "utf8");
    return await fn();
  } finally {
    await import_fs.promises.rm(lockDir, { recursive: true, force: true });
  }
}
var import_fs, import_path2, RETRY_INTERVAL_MS, ACQUIRE_TIMEOUT_MS, STALE_LOCK_MS;
var init_fileLock = __esm({
  "packages/core/src/fileLock.ts"() {
    "use strict";
    import_fs = require("fs");
    import_path2 = require("path");
    RETRY_INTERVAL_MS = 50;
    ACQUIRE_TIMEOUT_MS = 5e3;
    STALE_LOCK_MS = 1e4;
    if (STALE_LOCK_MS <= ACQUIRE_TIMEOUT_MS) {
      throw new Error(
        `fileLock: STALE_LOCK_MS(${STALE_LOCK_MS}) must be > ACQUIRE_TIMEOUT_MS(${ACQUIRE_TIMEOUT_MS})`
      );
    }
  }
});

// packages/core/src/shared/global.ts
var GLOBAL_CATEGORIES, DOC_CAPS, PROPOSAL_CAPS;
var init_global = __esm({
  "packages/core/src/shared/global.ts"() {
    "use strict";
    GLOBAL_CATEGORIES = [
      "role",
      "repos",
      "domain",
      "workflows",
      "conventions",
      "infra",
      "verification"
    ];
    DOC_CAPS = {
      title: 200,
      summary: 2e3,
      body: 2e4
    };
    PROPOSAL_CAPS = {
      title: DOC_CAPS.title,
      summary: DOC_CAPS.summary,
      body: DOC_CAPS.body,
      maxPerPass: 12
      // 한 패스가 만들 제안 상한 — 폭주 방지
    };
  }
});

// packages/core/src/globalMarkdown.ts
function normalizeBody(raw, title) {
  let s = raw.trim();
  const titleLine = `# ${title.trim()}`;
  if (s.startsWith(titleLine)) s = s.slice(titleLine.length).trimStart();
  if (s.startsWith("## Summary")) {
    const next = s.match(/\n(?=## )/);
    s = next ? s.slice(next.index).trimStart() : "";
  }
  return s;
}
function renderDocMarkdown(doc) {
  const summary = String(doc.summary || "").trim();
  if (!summary) throw new Error("summary is required for every durable doc");
  const body = normalizeBody(String(doc.body || ""), doc.title);
  return [
    `# ${doc.title.trim()}`,
    "",
    "## Summary",
    "",
    summary,
    "",
    ...doc.tags && doc.tags.length > 0 ? ["## Tags", "", ...doc.tags.map((t) => `- ${t}`), ""] : [],
    "## Details",
    "",
    body || "(no details yet)",
    ""
  ].join("\n");
}
function extractTitle(markdown) {
  return String(markdown || "").match(/^#\s+(.+)$/m)?.[1]?.trim() || "";
}
function extractSummary(markdown) {
  return String(markdown || "").match(/## Summary\s+([\s\S]*?)(?:\n## |$)/)?.[1]?.trim() || "";
}
function categoryRank(category) {
  const i = INDEX_CATEGORY_ORDER.indexOf(category);
  return i === -1 ? INDEX_CATEGORY_ORDER.length : i;
}
function oneLine(value) {
  return String(value || "").replace(/\s+/g, " ").trim();
}
function renderMemoryIndex(input) {
  const lines = [`# Memory index \u2014 ${input.scope}`, "", "Read an entry's body with `memory read <id>`.", ""];
  if (input.docs.length === 0) {
    lines.push("(no entries yet)", "");
    return lines.join("\n");
  }
  const entry = (d) => {
    const title = oneLine(d.title) || d.slug;
    const summary = oneLine(d.summary);
    return `- ${d.category}/${d.slug} \u2014 ${title}${summary ? `: ${summary}` : ""}`;
  };
  const byId = (a, b) => `${a.category}/${a.slug}`.localeCompare(`${b.category}/${b.slug}`);
  const pinned = input.docs.filter((d) => (d.tags ?? []).includes("pinned")).sort(byId);
  if (pinned.length > 0) lines.push("## Pinned", "", ...pinned.map(entry), "");
  const rest = input.docs.filter((d) => !(d.tags ?? []).includes("pinned"));
  const categories = [...new Set(rest.map((d) => d.category))].sort(
    (a, b) => categoryRank(a) - categoryRank(b) || a.localeCompare(b)
  );
  for (const category of categories) {
    const docs = rest.filter((d) => d.category === category).sort(byId);
    lines.push(`## ${INDEX_CATEGORY_LABELS[category] ?? category}`, "", ...docs.map(entry), "");
  }
  return lines.join("\n");
}
var INDEX_CATEGORY_LABELS, INDEX_CATEGORY_ORDER;
var init_globalMarkdown = __esm({
  "packages/core/src/globalMarkdown.ts"() {
    "use strict";
    init_global();
    INDEX_CATEGORY_LABELS = {
      role: "Role",
      repos: "Repos",
      domain: "Domain",
      workflows: "Workflows",
      conventions: "Conventions",
      infra: "Infra",
      verification: "Verification",
      general: "General"
    };
    INDEX_CATEGORY_ORDER = [...GLOBAL_CATEGORIES, "general"];
  }
});

// packages/core/src/globalValidate.ts
function isRecord(v) {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}
function unknownKeys(rec, allowed) {
  return Object.keys(rec).filter((k) => !allowed.has(k));
}
function reqStr(rec, key, subject, cap) {
  const v = rec[key];
  if (typeof v !== "string" || v.trim() === "") {
    throw new Error(`Invalid global update: ${subject}.${key} must be a non-empty string.`);
  }
  if (v.length > cap) throw new Error(`Invalid global update: ${subject}.${key} exceeds ${cap} chars.`);
  return v.trim();
}
function validateSlug(slug, subject) {
  if (slug.endsWith(".md")) throw new Error(`Invalid global update: ${subject}.slug must omit ".md".`);
  if (slug.startsWith("/") || slug.includes("\\") || slug.includes("/") || slug.split("/").includes("..") || slug.includes("..")) {
    throw new Error(`Invalid global update: ${subject}.slug must be a single leaf without "/", "\\", "..", or absolute path.`);
  }
}
function validateBody(body, subject) {
  if (/^\s*#\s+/.test(body)) throw new Error(`Invalid global update: ${subject}.body must not include the top-level markdown title; use the title field.`);
  if (/^## Summary\b/m.test(body)) throw new Error(`Invalid global update: ${subject}.body must not include ## Summary; use the summary field.`);
}
function validateGlobalUpdateInput(input) {
  if (!isRecord(input)) throw new Error("Invalid global update: root must be an object with docs[].");
  const extra = unknownKeys(input, ROOT_KEYS);
  if (extra.length) throw new Error(`Invalid global update: unsupported root field(s): ${extra.join(", ")}.`);
  if (!Array.isArray(input.docs) || input.docs.length === 0) {
    throw new Error("Invalid global update: docs must be a non-empty array.");
  }
  input.docs.forEach((doc, i) => {
    const subject = `docs[${i}]`;
    if (!isRecord(doc)) throw new Error(`Invalid global update: ${subject} must be an object.`);
    const extraKeys = unknownKeys(doc, DOC_KEYS);
    if (extraKeys.length) {
      const hints = extraKeys.map((k) => LEGACY_HINTS[k]).filter(Boolean);
      const suffix = hints.length ? ` ${[...new Set(hints)].join("; ")}.` : "";
      throw new Error(`Invalid global update: ${subject} has unsupported field(s): ${extraKeys.join(", ")}.${suffix}`);
    }
    reqStr(doc, "title", subject, DOC_CAPS.title);
    const slug = reqStr(doc, "slug", subject, 200);
    reqStr(doc, "summary", subject, DOC_CAPS.summary);
    if (typeof doc.body !== "string") throw new Error(`Invalid global update: ${subject}.body must be a string.`);
    if (doc.body.length > DOC_CAPS.body) throw new Error(`Invalid global update: ${subject}.body exceeds ${DOC_CAPS.body} chars.`);
    const body = doc.body;
    const category = reqStr(doc, "category", subject, 50);
    if (!CATS.has(category)) {
      throw new Error(`Invalid global update: ${subject}.category must be one of ${[...CATS].join(", ")}.`);
    }
    if (doc.tags !== void 0 && (!Array.isArray(doc.tags) || doc.tags.some((t) => typeof t !== "string"))) {
      throw new Error(`Invalid global update: ${subject}.tags must be an array of strings when provided.`);
    }
    validateSlug(slug, subject);
    validateBody(body, subject);
  });
}
var CATS, ROOT_KEYS, DOC_KEYS, LEGACY_HINTS;
var init_globalValidate = __esm({
  "packages/core/src/globalValidate.ts"() {
    "use strict";
    init_global();
    CATS = new Set(GLOBAL_CATEGORIES);
    ROOT_KEYS = /* @__PURE__ */ new Set(["docs"]);
    DOC_KEYS = /* @__PURE__ */ new Set(["category", "slug", "title", "summary", "body", "tags"]);
    LEGACY_HINTS = {
      content: "use `body`",
      // 검색 키워드 칸은 0.11.0에서 없앴다 — 기억은 목차(제목·요약)로 고른다.
      indexEntries: "search keywords are no longer stored; drop `indexEntries`",
      path: "use `category` + `slug`",
      id: "use `category` + `slug`"
    };
  }
});

// packages/core/src/globalStore.ts
var globalStore_exports = {};
__export(globalStore_exports, {
  ensureDefaultProfile: () => ensureDefaultProfile,
  ensureProfile: () => ensureProfile,
  readProfileDocs: () => readProfileDocs,
  resolveProfile: () => resolveProfile,
  setDocPinned: () => setDocPinned,
  syncProfileIndex: () => syncProfileIndex,
  writeProfileDocs: () => writeProfileDocs
});
function resolveProfile(_workspaceId) {
  return DEFAULT_PROFILE_ID;
}
async function ensureProfile(globalDir, profileId, scope = "user") {
  await withFileLock(globalDir, async () => {
    const dir = profileDir(globalDir, profileId, scope);
    try {
      await import_node_fs.promises.stat(dir);
      return;
    } catch {
    }
    const root = scope === "project" ? projectsRoot(globalDir) : profilesRoot(globalDir);
    await import_node_fs.promises.mkdir(root, { recursive: true });
    const tmp = (0, import_node_path2.join)(root, `.tmp-${profileId}-${process.pid}-${Date.now()}`);
    await import_node_fs.promises.rm(tmp, { recursive: true, force: true });
    await import_node_fs.promises.mkdir((0, import_node_path2.join)(tmp, "docs"), { recursive: true });
    await import_node_fs.promises.mkdir((0, import_node_path2.join)(tmp, "proposals"), { recursive: true });
    const now = (/* @__PURE__ */ new Date()).toISOString();
    await import_node_fs.promises.writeFile(
      (0, import_node_path2.join)(tmp, "profile.json"),
      JSON.stringify({ version: 1, name: profileId, summary: "", createdAt: now, updatedAt: now }, null, 2) + "\n",
      "utf8"
    );
    try {
      await import_node_fs.promises.rename(tmp, dir);
    } catch {
      await import_node_fs.promises.rm(tmp, { recursive: true, force: true });
    }
  });
}
function ensureDefaultProfile(globalDir) {
  return ensureProfile(globalDir, DEFAULT_PROFILE_ID);
}
async function listDocRelPaths(dir, prefix = "") {
  const entries = await import_node_fs.promises.readdir(dir, { withFileTypes: true }).catch(() => []);
  const files = [];
  for (const entry of entries) {
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) files.push(...await listDocRelPaths((0, import_node_path2.join)(dir, entry.name), rel));
    else if (entry.isFile() && entry.name.endsWith(".md")) files.push(rel);
  }
  return files.sort();
}
function extractTagsBeforeDetails(markdown) {
  const lines = String(markdown || "").split(/\r?\n/);
  let inTags = false;
  const tags = [];
  for (const line of lines) {
    if (/^## Details(?:\s|$)/.test(line)) break;
    if (/^## /.test(line)) {
      inTags = /^## Tags(?:\s|$)/.test(line);
      continue;
    }
    if (inTags) {
      const trimmed = line.trim();
      if (trimmed.startsWith("- ")) {
        const tag = trimmed.slice(2).trim();
        if (tag) tags.push(tag);
      }
    }
  }
  return tags;
}
function isPinnedTagLine(line) {
  const trimmed = line.trim();
  return trimmed.startsWith("- ") && trimmed.slice(2).trim() === "pinned";
}
function updatePinnedInMarkdown(markdown, pinned) {
  const eol = markdown.includes("\r\n") ? "\r\n" : "\n";
  const lines = markdown.split(/\r?\n/);
  const detailsIdx = lines.findIndex((l) => /^## Details(?:\s|$)/.test(l));
  const limit = detailsIdx >= 0 ? detailsIdx : lines.length;
  let tagsStart = -1;
  let tagsEnd = limit;
  for (let i = 0; i < limit; i++) {
    if (/^## Tags(?:\s|$)/.test(lines[i])) {
      tagsStart = i;
      for (let j = i + 1; j < limit; j++) {
        if (/^## /.test(lines[j])) {
          tagsEnd = j;
          break;
        }
      }
      break;
    }
  }
  if (pinned) {
    if (tagsStart >= 0) {
      for (let i = tagsStart + 1; i < tagsEnd; i++) {
        if (isPinnedTagLine(lines[i])) return markdown;
      }
      let lastContent = -1;
      for (let i = tagsEnd - 1; i > tagsStart; i--) {
        if (lines[i].trim() !== "") {
          lastContent = i;
          break;
        }
      }
      if (lastContent >= 0) {
        lines.splice(lastContent + 1, 0, "- pinned");
      } else {
        const hasBlankAfterHeader = tagsStart + 1 < tagsEnd && lines[tagsStart + 1].trim() === "";
        if (hasBlankAfterHeader) {
          lines.splice(tagsStart + 2, 0, "- pinned", "");
        } else {
          lines.splice(tagsStart + 1, 0, "", "- pinned", "");
        }
      }
      return lines.join(eol);
    }
    let insertAt = limit;
    const summaryIdx = lines.slice(0, limit).findIndex((l) => /^## Summary(?:\s|$)/.test(l));
    if (summaryIdx >= 0) {
      insertAt = limit;
      for (let i = summaryIdx + 1; i < limit; i++) {
        if (/^## /.test(lines[i])) {
          insertAt = i;
          break;
        }
      }
    }
    const block = ["## Tags", "", "- pinned", ""];
    if (insertAt > 0 && lines[insertAt - 1].trim() !== "") {
      block.unshift("");
    }
    lines.splice(insertAt, 0, ...block);
    return lines.join(eol);
  }
  if (tagsStart < 0) return markdown;
  const pinnedIndices = [];
  for (let i = tagsStart + 1; i < tagsEnd; i++) {
    if (isPinnedTagLine(lines[i])) pinnedIndices.push(i);
  }
  if (pinnedIndices.length === 0) return markdown;
  for (let k = pinnedIndices.length - 1; k >= 0; k--) {
    lines.splice(pinnedIndices[k], 1);
  }
  const newTagsEnd = tagsEnd - pinnedIndices.length;
  const hasRemainingContent = lines.slice(tagsStart + 1, newTagsEnd).some((l) => l.trim() !== "");
  if (!hasRemainingContent) {
    lines.splice(tagsStart, newTagsEnd - tagsStart);
  }
  return lines.join(eol);
}
async function readProfileDocs(globalDir, profileId, scope = "user") {
  const docsDir = profileDocsDir(globalDir, profileId, scope);
  const files = await listDocRelPaths(docsDir);
  const recs = [];
  for (const file of files) {
    const fullPath = (0, import_node_path2.resolve)(docsDir, file);
    const raw = await import_node_fs.promises.readFile(fullPath, "utf8");
    const category = file.includes("/") ? file.split("/")[0] : "general";
    const slug = file.replace(/\.md$/i, "").split("/").slice(1).join("/") || file.replace(/\.md$/i, "");
    const detailsMatch = raw.match(/## Details\s+([\s\S]*?)$/);
    recs.push({
      category,
      slug,
      title: extractTitle(raw),
      summary: extractSummary(raw),
      body: detailsMatch?.[1]?.trim() || "",
      tags: extractTagsBeforeDetails(raw),
      path: fullPath
    });
  }
  return recs;
}
async function syncProfileIndex(globalDir, profileId, scope = "user") {
  const dir = profileDir(globalDir, profileId, scope);
  const stat = await import_node_fs.promises.stat(dir).catch(() => null);
  if (!stat?.isDirectory()) return null;
  const indexPath = profileIndexPath(globalDir, profileId, scope);
  const next = renderMemoryIndex({ scope, docs: await readProfileDocs(globalDir, profileId, scope) });
  const prev = await import_node_fs.promises.readFile(indexPath, "utf8").catch(() => null);
  if (prev !== next) {
    const tmp = `${indexPath}.${process.pid}.${Date.now()}.tmp`;
    await import_node_fs.promises.writeFile(tmp, next, "utf8");
    await import_node_fs.promises.rename(tmp, indexPath);
  }
  return indexPath;
}
async function writeProfileDocs(globalDir, profileId, input, scope = "user", opts) {
  validateGlobalUpdateInput(input);
  await ensureProfile(globalDir, profileId, scope);
  return withFileLock(globalDir, async () => {
    const docsDir = profileDocsDir(globalDir, profileId, scope);
    const written = [];
    for (const doc of input.docs) {
      await import_node_fs.promises.mkdir((0, import_node_path2.join)(docsDir, doc.category), { recursive: true });
      const full = (0, import_node_path2.join)(docsDir, doc.category, `${doc.slug}.md`);
      let docToWrite = doc;
      if (opts?.preserveTags) {
        const existingRaw = await import_node_fs.promises.readFile(full, "utf8").catch(() => null);
        if (existingRaw !== null) {
          const existingTags = extractTagsBeforeDetails(existingRaw);
          if (existingTags.length > 0) {
            docToWrite = { ...doc, tags: [.../* @__PURE__ */ new Set([...existingTags, ...doc.tags ?? []])] };
          }
        }
      }
      await import_node_fs.promises.writeFile(full, renderDocMarkdown(docToWrite), "utf8");
      written.push(full);
    }
    return { written };
  });
}
async function setDocPinned(globalDir, profileId, scope, docPath, pinned) {
  const docsDir = (0, import_node_path2.resolve)(profileDocsDir(globalDir, profileId, scope));
  const target = (0, import_node_path2.resolve)(docPath);
  const rel = (0, import_node_path2.relative)(docsDir, target);
  if (!rel || rel.startsWith("..") || (0, import_node_path2.isAbsolute)(rel) || !target.endsWith(".md")) {
    throw new Error(`Invalid docPath "${docPath}": must be a .md file inside profile docs.`);
  }
  await withFileLock(globalDir, async () => {
    const raw = await import_node_fs.promises.readFile(target, "utf8");
    const next = updatePinnedInMarkdown(raw, pinned);
    if (next !== raw) {
      await import_node_fs.promises.writeFile(target, next, "utf8");
    }
  });
}
var import_node_fs, import_node_path2;
var init_globalStore = __esm({
  "packages/core/src/globalStore.ts"() {
    "use strict";
    import_node_fs = require("node:fs");
    import_node_path2 = require("node:path");
    init_fileLock();
    init_globalPaths();
    init_globalMarkdown();
    init_globalValidate();
  }
});

// packages/core/src/workspaceId.ts
function canonicalWorkspacePath(folderFsPath) {
  let canonical;
  try {
    canonical = (0, import_fs2.realpathSync)(folderFsPath);
  } catch {
    canonical = (0, import_path3.resolve)(folderFsPath);
  }
  return canonical.normalize("NFC");
}
var import_fs2, import_path3;
var init_workspaceId = __esm({
  "packages/core/src/workspaceId.ts"() {
    "use strict";
    import_fs2 = require("fs");
    import_path3 = require("path");
  }
});

// packages/core/src/interfaces.ts
var noopLogger;
var init_interfaces = __esm({
  "packages/core/src/interfaces.ts"() {
    "use strict";
    noopLogger = {
      log: () => {
      },
      warn: () => {
      }
    };
  }
});

// packages/core/src/gitRemote.ts
var gitRemote_exports = {};
__export(gitRemote_exports, {
  adoptPathKeyedProject: () => adoptPathKeyedProject,
  normalizeRemoteUrl: () => normalizeRemoteUrl,
  profileIdForPath: () => profileIdForPath,
  profileIdForRemote: () => profileIdForRemote,
  readOriginUrl: () => readOriginUrl,
  resolveProjectProfileId: () => resolveProjectProfileId,
  resolveProjectProfileKey: () => resolveProjectProfileKey
});
function normalizeRemoteUrl(raw) {
  let s = String(raw ?? "").trim();
  if (!s) return "";
  s = s.replace(/^[a-z][a-z0-9+.-]*:\/\//i, "");
  s = s.replace(/^[^@/]+@/, "");
  s = s.replace(/:(\d+)\//, "/");
  s = s.replace(/:/, "/");
  s = s.replace(/\/+$/, "");
  s = s.replace(/\.git$/i, "");
  s = s.replace(/\/+$/, "");
  s = s.replace(/\/{2,}/g, "/");
  return s.toLowerCase();
}
function profileIdForRemote(normalized) {
  const digest = (0, import_node_crypto.createHash)("sha256").update(normalized, "utf8").digest("hex").slice(0, PROFILE_DIGEST_LEN);
  const tail = normalized.split("/").filter(Boolean).slice(-2).join("-");
  const name = tail.replace(/[^a-z0-9._-]+/gi, "-").replace(/^[.\-]+/, "").replace(/[.\-]+$/, "").slice(0, MAX_NAME_LEN);
  return `${name || "repo"}-${digest}`;
}
function profileIdForPath(folderFsPath) {
  const canonical = canonicalWorkspacePath(folderFsPath);
  const digest = (0, import_node_crypto.createHash)("sha256").update(canonical, "utf8").digest("hex").slice(0, PROFILE_DIGEST_LEN);
  const name = (canonical.split("/").filter(Boolean).pop() ?? "").replace(/[^a-z0-9._-]+/gi, "-").replace(/^[.\-]+/, "").replace(/[.\-]+$/, "").slice(0, MAX_NAME_LEN);
  return `${name || "project"}-${digest}`;
}
async function resolveProjectProfileKey(cwd, opts = {}) {
  const log = opts.logger ?? noopLogger;
  const read = opts.readRemote ?? readOriginUrl;
  let url = null;
  try {
    url = await read(cwd);
  } catch (err) {
    log.warn(`gitRemote: origin \uC870\uD68C \uC2E4\uD328 \u2014 ${err instanceof Error ? err.message : String(err)}`);
  }
  const normalized = url ? normalizeRemoteUrl(url) : "";
  return normalized ? { id: profileIdForRemote(normalized), keyedBy: "remote" } : { id: profileIdForPath(cwd), keyedBy: "path" };
}
async function resolveProjectProfileId(cwd, opts = {}) {
  return (await resolveProjectProfileKey(cwd, opts)).id;
}
function adoptPathKeyedProject(projectsRootDir, cwd, resolvedId, logger) {
  const log = logger ?? noopLogger;
  const pathId = profileIdForPath(cwd);
  if (resolvedId === pathId) return;
  const from = (0, import_node_path3.join)(projectsRootDir, pathId);
  const to = (0, import_node_path3.join)(projectsRootDir, resolvedId);
  if (!(0, import_node_fs2.existsSync)(from) || (0, import_node_fs2.existsSync)(to)) return;
  try {
    (0, import_node_fs2.renameSync)(from, to);
    log.log(`gitRemote: \uACBD\uB85C \uD0A4 \uD504\uB85C\uC81D\uD2B8 \uC9C0\uC2DD\uC744 remote \uD0A4\uB85C \uC62E\uACBC\uB2E4 \u2014 ${pathId} -> ${resolvedId}`);
  } catch (err) {
    log.warn(`gitRemote: \uD504\uB85C\uC81D\uD2B8 \uC9C0\uC2DD \uC774\uC804 \uC2E4\uD328 \u2014 ${err instanceof Error ? err.message : String(err)}`);
  }
}
var import_node_child_process, import_node_crypto, import_node_fs2, import_node_path3, GIT_TIMEOUT_MS, PROFILE_DIGEST_LEN, MAX_NAME_LEN, readOriginUrl;
var init_gitRemote = __esm({
  "packages/core/src/gitRemote.ts"() {
    "use strict";
    import_node_child_process = require("node:child_process");
    import_node_crypto = require("node:crypto");
    import_node_fs2 = require("node:fs");
    import_node_path3 = require("node:path");
    init_workspaceId();
    init_interfaces();
    GIT_TIMEOUT_MS = 3e3;
    PROFILE_DIGEST_LEN = 8;
    MAX_NAME_LEN = 48;
    readOriginUrl = (cwd) => new Promise((resolve3) => {
      (0, import_node_child_process.execFile)(
        "git",
        ["config", "--get", "remote.origin.url"],
        { cwd, timeout: GIT_TIMEOUT_MS, windowsHide: true },
        (err, stdout) => {
          if (err) return resolve3(null);
          const v = String(stdout ?? "").trim();
          resolve3(v || null);
        }
      );
    });
  }
});

// packages/core/src/turnCounter.ts
var turnCounter_exports = {};
__export(turnCounter_exports, {
  bumpTurnCount: () => bumpTurnCount,
  isProposalTurn: () => isProposalTurn,
  readTurnCount: () => readTurnCount,
  turnCountPath: () => turnCountPath
});
function turnCountPath(sessionDir) {
  return (0, import_node_path4.join)(sessionDir, "turn-count.json");
}
async function readTurnCount(sessionDir) {
  if (!sessionDir) return 0;
  try {
    const raw = await import_node_fs3.promises.readFile(turnCountPath(sessionDir), "utf8");
    const n = JSON.parse(raw).count;
    return typeof n === "number" && Number.isInteger(n) && n >= 0 ? n : 0;
  } catch {
    return 0;
  }
}
async function bumpTurnCount(sessionDir) {
  if (!sessionDir) return 0;
  const next = await readTurnCount(sessionDir) + 1;
  const file = turnCountPath(sessionDir);
  try {
    await import_node_fs3.promises.mkdir((0, import_node_path4.dirname)(file), { recursive: true });
    const tmp = `${file}.${process.pid}.tmp`;
    await import_node_fs3.promises.writeFile(tmp, JSON.stringify({ count: next, updatedAt: Date.now() }), "utf8");
    await import_node_fs3.promises.rename(tmp, file);
    return next;
  } catch {
    return 0;
  }
}
function isProposalTurn(count) {
  return count > 0 && count % PROPOSAL_EVERY === 0;
}
var import_node_fs3, import_node_path4, PROPOSAL_EVERY;
var init_turnCounter = __esm({
  "packages/core/src/turnCounter.ts"() {
    "use strict";
    import_node_fs3 = require("node:fs");
    import_node_path4 = require("node:path");
    PROPOSAL_EVERY = 5;
  }
});

// packages/core/src/contextTag.ts
var contextTag_exports = {};
__export(contextTag_exports, {
  CONTEXT_CLOSE_TAG: () => CONTEXT_CLOSE_TAG,
  CONTEXT_OPEN_TAG: () => CONTEXT_OPEN_TAG,
  CONTEXT_TAG_NAME_PREFIX: () => CONTEXT_TAG_NAME_PREFIX,
  wrapInjectedContext: () => wrapInjectedContext
});
function wrapInjectedContext(body) {
  return CONTEXT_OPEN_TAG + "\n\n" + body + "\n" + CONTEXT_CLOSE_TAG;
}
var CONTEXT_OPEN_TAG, CONTEXT_CLOSE_TAG, CONTEXT_TAG_NAME_PREFIX;
var init_contextTag = __esm({
  "packages/core/src/contextTag.ts"() {
    "use strict";
    CONTEXT_OPEN_TAG = "<agentbridge-context>";
    CONTEXT_CLOSE_TAG = "</agentbridge-context>";
    CONTEXT_TAG_NAME_PREFIX = "<agentbridge-context";
  }
});

// packages/core/src/skillTemplate.ts
var skillTemplate_exports = {};
__export(skillTemplate_exports, {
  LEGACY_SKILL_DIR_NAME: () => LEGACY_SKILL_DIR_NAME,
  SKILL_DIR_NAME: () => SKILL_DIR_NAME,
  SKILL_VERSION: () => SKILL_VERSION,
  renderRunPrefix: () => renderRunPrefix,
  renderSkillMarkdown: () => renderSkillMarkdown
});
function quote(p) {
  return /[\s'"$`\\]/.test(p) ? `'${p.replace(/'/g, `'\\''`)}'` : p;
}
function renderRunPrefix(opts) {
  return `${quote(opts.execPath)} ${quote(opts.cliPath)}`;
}
function renderSkillMarkdown(opts) {
  const run = renderRunPrefix(opts);
  return `---
name: agentbridge-cli
description: >-
  Use when the user refers to earlier work or an earlier session ("\uC544\uAE4C \uADF8\uAC70",
  "what we decided", "continue where we left off"), when looking for what was
  said in an earlier session ("\uC774\uC804 \uC138\uC158\uC5D0\uC11C \uBB50\uB77C\uACE0 \uD588\uC9C0", "what did we say
  last time"), when checking what was said in another session, tab or agent
  ("agy\uC5D0\uC11C \uBB50\uB77C\uACE0 \uD588\uC5B4", "\uCF54\uB371\uC2A4 \uCABD \uD655\uC778\uD574"), when starting a task in a
  project not seen this session, when the answer turns on how this user works
  (style, tooling, workflow, conventions) or on this repository's own rules,
  when the user states something durable worth remembering, when the user asks
  to run work in another agent session ("\uC11C\uBE0C\uC5D0\uC774\uC804\uD2B8 \uB744\uC6CC", "run this in
  codex", "get a second opinion from another model", "run these in parallel")
  or asks about subagents already started ("\uC11C\uBE0C \uB05D\uB0AC\uC5B4?", "\uBCF4\uACE0 \uC77D\uC5B4\uC918"), or
  when a context or memory command fails and the wiring may be broken.
---

# AgentBridge

AgentBridge keeps working context across sessions and across coding agents.
None of it is in your prompt. If you do not run a command, you do not have it.

Every command is:

    ${run} <command>

The environment identifies the session \u2014 do not pass paths or ids.

## When to run what

Look by default. Skip only these three:

- Questions needing no fact from outside this conversation, like the current
  time or date
- A one-line translation, a wording fix, a one-line shell command, plain
  reformatting
- Questions fully answered by what was already said in this conversation

When the user tells you to check the conversation record, run the command
first. Do not answer from a guess, do not work around it, do not ask back which
one to look at. Looking once at the start of a turn is not the rule either: if
the same error keeps coming back mid-task, or the direction feels wrong, look
again then.

Run these when the condition holds, not "if it seems useful":

- **Starting work on this project this session** \u2014 \`context\`
- **The user refers to something from before** ("\uC544\uAE4C \uADF8\uAC70", "what we decided",
  "continue where we left off") \u2014 \`turns --last 5\`
- **Looking for what was said in an earlier session** ("\uC774\uC804 \uC138\uC158\uC5D0\uC11C \uBB50\uB77C\uACE0
  \uD588\uC9C0", "what did we say last time") \u2014 \`turns --last <N>\`, with N generous
- **Checking what was said in another session, tab or agent** ("agy\uC5D0\uC11C \uBB50\uB77C\uACE0
  \uD588\uC5B4", "\uCF54\uB371\uC2A4 \uCABD \uD655\uC778\uD574") \u2014 \`turns --last <N>\`, with N generous
- **A question about a past decision's rationale, or how this user wants things
  done** (style, tooling, workflow, conventions) \u2014 find the entries in the
  memory index and \`memory read <id>\` them
- **A question about this repository's own rules or history** \u2014
  \`memory project\`
- **Before recording anything** \u2014 read first, see below

The memory index is the normal lookup \u2014 its paths are in the session-start
notice. Pick entries by title and summary, then \`memory read\` them. For a
word that appears only inside bodies, search the memory folder that holds the
index with your own file search. Reading everything (\`--full\`) is for the
write path.

When a fact comes from long-term memory and you did not verify it this turn,
say so. It is a record from an earlier time \u2014 do not state it as though it is
still true today.

## Commands

Each line is the part after the run command.

    context                       compacted state of the current project
    turns --last 5                raw recent conversation
    memory read <id>              one entry in full, body included
    memory user                   the user's durable preferences (summaries)
    memory user --full            ... with full bodies
    memory project                what is durable about this repository
    memory add --scope project|user --category <c> \\
        --title "..." --summary "..." --body "..."
    memory update <id> [same flags]
    memory pending                proposals waiting for approval
    memory withdraw <proposal-id> take one back
    session new [--harness claude|codex|agy]
                                  open a new main session tab \u2014 only when the
                                  user asks for a new main session
    status                        whether the wiring is alive, when a command
                                  fails

Categories: role, repos, domain, workflows, conventions, infra, verification.

### What \`turns\` and \`context\` hold

Every conversation in this project lands in one place \u2014 not just the window
you are in, but other tabs, other CLIs (claude, codex, agy) and earlier
sessions, in time order. \`turns\` is that raw record, each turn labeled with
the CLI it came from; it holds conversations you have never seen, so it is not
you re-reading your own context. \`context\` is the compacted working state (the
IR) built from it. The IR is compacted in batches, so it never holds the last
few turns \u2014 that is not staleness. \`context\` says how many turns came after
it; read those with \`turns\`.

\`turns\` and \`agent read\` are not the same. \`turns\` is every conversation in
this project; \`agent read <name>\` is one subagent you started. When the user
says to check the session conversation, that is \`turns\`.

## Subagents

If the session-start notice says you are a subagent, skip this section \u2014 a
subagent does not start sessions.

You can run other coding agents as subagents. Each gets its own session and
tab; you give it work, it reports back, you read the report.

This section is how to start a sub, read it back and close it. Running one
plan across several subs \u2014 splitting it into roles, picking each sub's model
from the model table, review rounds and merging \u2014 is orchestration, and its
procedure is in the \`agentbridge-orchestration\` skill. Starting a sub for a
single piece of work is not orchestration.

    agent models [--harness claude,codex,agy]
                                  each harness's plan and remaining usage, and
                                  its models with their tier, model-table scores
                                  and the efforts each takes
    agent models set <model id> [--coding N] [--reasoning N] [--agent N]
                [--price <in>/<out>] [--note "..."]
                [--tier frontier|smart|standard|light|off]
                                  write one model's scores, note or tier into
                                  the model table
    agent start --prompt "..." [--harness claude,codex,agy] [--isolate]
                [--model <name> [--effort <level>]]
    agent list                    the subs you started, and their state
    agent check [--wait] [--for <seconds>]
    agent read <name> [--last N] [--screen]
                                  that sub's full conversation; --screen for
                                  what its terminal shows right now
    agent diff <name> [--stat]    what that sub actually changed
    agent send <name> --prompt "..."
    agent merge <name>            put its changes into the real folder
    agent stop <name>             end it
    agent close <name>            end it and clean up what it left
    agent close --round           clean up the round: everything but the one
                                  you merged

\`agent models set\` changes only the given fields; writing scores or a note sets
that model's date to today, while writing only \`--tier\` changes no date (tiers
have no date). It does not check \`<model id>\` against the list. Score and price
values are finite numbers \`>= 0\` (zero is a value; not-a-number, negative and
empty values are refused), \`--price\` needs both \`<in>/<out>\`, \`--note ""\`
clears the note, and \`--tier\` takes only \`frontier\`, \`smart\`, \`standard\`,
\`light\` or \`off\`. Unknown flags, extra arguments, a flag given twice, and a
newline or control character in \`<model id>\` or \`--note\` are refused. A file
with an unknown field (top-level or inside a record) is wrongly shaped and
\`set\` refuses it.

\`agent start\` returns the names it issued \u2014 that is what the other commands
take. Default harness is claude; pass several to run the same prompt on each.

Put the whole instruction in \`--prompt\` (\`agent send\` too). Do not write it
to a file and hand the sub the path. Some models' safety classifiers rank what
arrives as the prompt above what a file says, and refuse an instruction that
came through a path. Material the work needs \u2014 a plan, a spec, the code under
review \u2014 can still be named by path; the instruction itself goes in the prompt.

\`--model\` picks the model a sub runs on: run \`agent models\` first and take the
model by the full name shown there. \`--effort\` is optional \u2014 without it the
sub runs at that harness and model's default effort. Pass it only when the user
names one, and only a value the table lists for that model (\`agent start\`
refuses others; a model marked \`(effort \uC5C6\uC74C)\` takes none). With several
harnesses, pair each value with its harness
(\`--model claude=claude-opus-5-5,codex=gpt-6.2-sol\`). Without \`--model\` the
sub runs on its harness's own settings.

\`--isolate\` gives the sub its own git worktree, so several subs can edit files
without colliding. Skip it for research or review \u2014 a fresh checkout has no
dependencies and no instruction files, and paying that cost buys nothing when
nothing is edited. The worktree and its branch stay until the sub is closed.

\`agent close <name>\` ends a sub and cleans up what it left. For an isolated
sub it removes the worktree and its branch, and tells you how to recover the
work. \`agent close --round\` closes every sub you started except the most
recently merged one, which stays because it is the branch you adopted and the
one you are most likely to keep working with. The next \`--round\` takes that
one too.

Reviewing a sub means putting two things side by side: what it says it did
(\`agent read\`) and what actually changed (\`agent diff\`). One without the other
is not a review. For a sub that ran without \`--isolate\`, the diff is the whole
folder as it stands now \u2014 your own edits and the user's are in there too.

\`agent merge\` takes an isolated sub's changes out of its worktree and lays them
on the real folder. All of them or none \u2014 if it cannot apply cleanly, nothing is
touched and you get the list of files that clashed. It does not commit, does not
move history, and does not end the sub. Partial picks are not supported: when
only part of a result should land, or two results should be combined, do not
write the change yourself \u2014 send the sub what to fix (\`agent send\`) and merge
once its whole diff is right.

\`agent check\` reports the subs that finished with a report you have not read,
and the subs that went quiet without finishing. \`--wait\` holds until there is
one to report: it wakes when any one sub finishes, or stalls for 60 seconds
without a done signal. It holds for up to a minute; \`--for\` raises that.

A sub does not tell you when it is done, and once your turn ends nobody reads
its report until the user writes again. So right after \`agent start\`, put
\`agent check --wait\` in the background and do other work in the meantime.
When it wakes, deal with that sub and put the wait back. Do not wrap it in a
loop that runs until every sub is done: a sub that finishes or stalls early
stays buried while the loop waits for the rest. Before ending a turn, ask
whether this turn's answer needs a sub's result. If it does, keep the wait on
until that result is in. Do not end the turn saying you will read the report
when it lands; you will not see it land. End the turn without the result only
when the user said not to wait or handed off a long run, and then tell them
the result is read on their next message. Reading a report with \`agent read\`
is what marks it read.

A sub can also go quiet without finishing: the user interrupted its turn, it
hit a usage limit, or it is stuck waiting on something. \`check\` reports
those separately from finished ones. That state is
what we observed, not a verdict \u2014 read the sub to see how far it got
(\`agent read <name> --screen\` shows why it stopped), then send it more
instructions or close it.

"Finished" means the sub's harness ended its turn, not that the work you gave
it is done. When a finished sub's reply is empty, \`agent read\` shows its
screen as well. When the reply says it is waiting, run
\`agent read <name> --screen\`. Read the screen before deciding the sub failed.
If it shows the sub still working or waiting, check again later instead of
closing it. A sub does not start subagents of its own, its harness's built-in
ones included: if the screen shows it passed the work to one, that is a
finding against its report, not something to wait for.

Every read output item starts with its identifier (\`<category>/<slug>\`) \u2014
that is what \`memory update\` takes.

\`session new\` is not a subagent. It opens a separate main session with no tie to
this one \u2014 no report, no round cleanup. Use it only when the user asks for a new
main session (for example, a fresh seat to drive over remote control). For work
you hand off and review, use \`agent start\`.

## Recording something

### The bar

Record only past this bar. Check in this order.

1. Did the user set this for the future? Record it if the user asked
   you to remember it, or set it as how things should go from now on.
   The test: would the user have said it even if you had done the work
   right? A rule they chose, yes. Pointing out a slip \u2014 "why didn't you
   read the existing code?" \u2014 no. It only came up because of the slip,
   so it is not this exception, however it is phrased, "from now on"
   included. A plain request to remember stays this exception even when
   it comes with a correction. Anything else goes to 2.

2. Would a capable model know or do this without being told? Then do
   not record it, and nothing below brings it back \u2014 not even a second
   time. This covers widely known facts about languages, libraries,
   tools and standards, and good practice a model follows unprompted.
   The test: if this entry were deleted, would a capable model work any
   differently? If not, it is not worth recording. What passes is what
   a model cannot work out on its own: a choice this user made where
   several reasonable options exist, knowledge newer than or outside a
   model's training, and this project's own settings. When a general
   practice comes with a choice of the user's attached, record only the
   choice.

3. Will it still be true, and still change how work is done, in a
   different task weeks from now? Do not record:
   - how to do the task in front of you \u2014 steps, workarounds, values
     that stop mattering when this task ends
   - a correction the user made to this turn's output, once it is fixed
   - a single incident. One correction is not a rule yet. Record it when
     it comes up a second time.

Most turns have nothing worth recording. Recording nothing is the default.

### Steps

When something clears the bar:

1. Pick the scope. \`--scope\` is required. It is \`--scope project\` unless the
   user said in so many words that this applies everywhere, across projects.
   A sentence that reads as general is still project scope until the user
   says so. Sub evaluations are the one exception \u2014 they are user scope; see
   the \`agentbridge-orchestration\` skill.
2. Read that side in full \u2014 \`memory user --full\` or \`memory project --full\`.
   Not a search: you need everything to know whether this is new. Read only the
   side you picked.
3. Nothing covers it \u2014 \`memory add\`. Something covers it \u2014
   \`memory update <id>\`, passing only the flags you are changing.

Both go to a queue the user approves. They do not appear in reads until then.
\`memory update\` refuses an entry that already has a proposal pending. The
refusal carries that proposal's id and its body: merge your change into that
body, \`memory withdraw <proposal-id>\`, and send it again.

\`--summary\` is the conclusion \u2014 one or two sentences, what to do. \`--body\` is
the grounds: why it was decided, what it replaces, and the user's own wording
where the wording is the point. Do not paraphrase a phrasing preference.

### What counts as evidence

Weigh what you saw, in this order:

1. **What the user said.** Repetition, corrections (scope, order, wording), an
   interruption, a "do it again" \u2014 these are the signal. A correction of a slip
   against what a capable model already does is still not a rule \u2014 step 1 of
   the bar.
2. **Tool output.** What a command actually printed beats what anyone assumed.
3. **What you said.** Weakest. Your turns record what you tried, not what the
   user wants.

Throw away, first, anything that fails step 2 of the bar \u2014 what a capable model
would know or do without being told. Then: options that were discussed and not
adopted; proposals you made that the user did not take up; anything the
repository already states (its README, the code itself); anything an
instruction file that is always loaded already says (CLAUDE.md, AGENTS.md,
GEMINI.md); anything that only matters until this task ends; and a restatement of something already recorded, or a new case
of a lesson already recorded \u2014 that is \`memory update <id>\`, not a second
entry.

Record what would change how someone works next time.

### Taking a proposal back

When a proposal in the queue should not be there \u2014 wrong scope, below the
bar, a duplicate, or the user said not to keep it \u2014 run \`memory pending\`,
then \`memory withdraw <proposal-id>\`. To change a pending proposal, withdraw
it and add it again. Approved entries are not withdrawn; they change through
\`memory update <id>\`.

## Outside AgentBridge

In a session AgentBridge did not open they print nothing and exit 0. Expected,
not an error.

<!-- @agentbridge-skill-version ${SKILL_VERSION} -->
`;
}
var SKILL_VERSION, SKILL_DIR_NAME, LEGACY_SKILL_DIR_NAME;
var init_skillTemplate = __esm({
  "packages/core/src/skillTemplate.ts"() {
    "use strict";
    SKILL_VERSION = "0.8.0";
    SKILL_DIR_NAME = "agentbridge-cli";
    LEGACY_SKILL_DIR_NAME = "agentbridge";
  }
});

// packages/core/bin/agentbridge-memory.js
var fs = require("fs");
var path = require("path");
var { extractSessionIdFromStdin: extractSessionIdFromStdin2, extractInvocationNum: extractInvocationNum2 } = (init_globalInject(), __toCommonJS(globalInject_exports));
var { getGlobalDir: getGlobalDir2, profileIndexPath: profileIndexPath2 } = (init_globalPaths(), __toCommonJS(globalPaths_exports));
var { resolveProfile: resolveProfile2, syncProfileIndex: syncProfileIndex2 } = (init_globalStore(), __toCommonJS(globalStore_exports));
var { resolveProjectProfileId: resolveProjectProfileId2 } = (init_gitRemote(), __toCommonJS(gitRemote_exports));
var { readTurnCount: readTurnCount2, bumpTurnCount: bumpTurnCount2, isProposalTurn: isProposalTurn2 } = (init_turnCounter(), __toCommonJS(turnCounter_exports));
var { wrapInjectedContext: wrapInjectedContext2 } = (init_contextTag(), __toCommonJS(contextTag_exports));
var { renderRunPrefix: renderRunPrefix2 } = (init_skillTemplate(), __toCommonJS(skillTemplate_exports));
var TERMINATION_EVENTS = /* @__PURE__ */ new Set(["Stop", "StopFailure"]);
var INJECTION_EVENTS = /* @__PURE__ */ new Set(["UserPromptSubmit", "PreInvocation"]);
var START_EVENTS = /* @__PURE__ */ new Set(["SessionStart"]);
function writeHookError(wsDir, agent, event, message) {
  try {
    const token = process.env.AGENTBRIDGE_WS_SESSION || "";
    if (!wsDir || !token || token !== path.basename(token)) return;
    const dir = path.join(wsDir, "sessions", token);
    fs.mkdirSync(dir, { recursive: true });
    const out = path.join(dir, "hook-error.json");
    const tmp = out + "." + process.pid + ".tmp";
    fs.writeFileSync(tmp, JSON.stringify({ agent, event, message: String(message), at: Date.now() }));
    fs.renameSync(tmp, out);
  } catch {
  }
}
function sessionDirOf(wsDir) {
  const token = process.env.AGENTBRIDGE_WS_SESSION || "";
  if (!wsDir || !token || token !== path.basename(token)) return "";
  return path.join(wsDir, "sessions", token);
}
function buildTurnSignal(agent, event, payload) {
  const p = payload && typeof payload === "object" ? payload : {};
  const str = (v) => typeof v === "string" && v.trim() ? v : "";
  if (agent === "agy") {
    return {
      agent,
      event,
      sessionId: str(p.conversationId) || str(p.conversation_id),
      transcriptPath: str(p.transcriptPath) || str(p.transcript_path),
      // 배경 작업이 남아 있으면 턴이 아직 안 끝났다.
      complete: p.fullyIdle === true,
      terminationReason: str(p.terminationReason),
      error: str(p.error),
      at: Date.now()
    };
  }
  return {
    agent,
    event,
    sessionId: str(p.session_id),
    transcriptPath: str(p.transcript_path),
    // 자식(서브에이전트) 신호는 부모 턴이 아니다. Stop 스키마엔 원래 없지만 방어로 싣는다.
    agentId: str(p.agent_id),
    // claude는 API·모델 오류로 끊기면 Stop 대신 StopFailure가 온다 (research 04 §1).
    complete: event !== "StopFailure",
    error: str(p.error),
    at: Date.now()
  };
}
var ALLOWED_EVENTS = /* @__PURE__ */ new Set([
  "SessionStart",
  "UserPromptSubmit",
  "BeforeAgent",
  "PreToolUse",
  "PostToolUse",
  "Stop",
  "StopFailure",
  "PreInvocation",
  "PostInvocation"
]);
function parseArgs(argv) {
  const out = {
    cmd: argv[0] || null,
    agent: null,
    event: null
  };
  for (let i = 1; i < argv.length; i++) {
    const a = argv[i];
    const next = argv[i + 1];
    if (a === "--agent" && next) {
      out.agent = next;
      i++;
    } else if (a === "--event" && next) {
      out.event = next;
      i++;
    }
  }
  return out;
}
function readStdin(timeoutMs) {
  return new Promise((resolve3) => {
    if (process.stdin.isTTY) {
      resolve3("");
      return;
    }
    let data = "";
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      try {
        process.stdin.pause();
      } catch {
      }
      resolve3(data);
    };
    const timer = setTimeout(finish, timeoutMs);
    if (timer && typeof timer.unref === "function") timer.unref();
    process.stdin.setEncoding("utf8");
    process.stdin.on("data", (c) => {
      data += c;
    });
    process.stdin.on("end", () => {
      clearTimeout(timer);
      finish();
    });
    process.stdin.on("error", () => {
      clearTimeout(timer);
      finish();
    });
  });
}
function isSubSession(wsDir, sessionToken) {
  if (!sessionToken || sessionToken !== path.basename(sessionToken)) return false;
  try {
    const sessions = JSON.parse(fs.readFileSync(path.join(wsDir, "workspace.json"), "utf8")).sessions || [];
    const mine = sessions.find((s) => s.sessionId === sessionToken);
    return !!(mine && mine.parentSessionId);
  } catch {
    return false;
  }
}
function cliPathFor(storageRoot) {
  const fromEnv = process.env.AGENTBRIDGE_CLI || "";
  if (fromEnv && path.isAbsolute(fromEnv) && path.basename(fromEnv) === "agentbridge.js") {
    let real = fromEnv;
    try {
      real = fs.realpathSync(fromEnv);
    } catch {
      return path.join(storageRoot, "bin", "agentbridge.js");
    }
    const rel = path.relative(storageRoot, real);
    if (rel && !rel.startsWith("..") && !path.isAbsolute(rel)) return fromEnv;
  }
  return path.join(storageRoot, "bin", "agentbridge.js");
}
function windowRunNote(storageRoot) {
  const here = renderRunPrefix2({ execPath: process.execPath, cliPath: cliPathFor(storageRoot) });
  const skill = renderRunPrefix2({
    execPath: process.execPath,
    cliPath: path.join(storageRoot, "bin", "agentbridge.js")
  });
  if (here === skill) return "";
  return [
    "In this window, run every command as below, not with the path in the skill:",
    "",
    "    " + here + " <command>"
  ].join("\n");
}
var SUB_MAIN = [
  "When the user asks you to start a subagent, start another agent session with",
  "`agent start`. Handing work to another agent or model, getting a second opinion,",
  "and running several in parallel count as this too. In that case do not use the",
  "subagent tool built into the agent program you are running in. How to use it is",
  "in the `Subagents` section of the `agentbridge-cli` skill. When you split up",
  "work on your own without the user asking, you may use the built-in tool."
];
var SUB_SUB = [
  "This session is a subagent that another agent session (the main session)",
  "started. Do not start subagents or new sessions. Do not use the subagent tool",
  "built into the agent program you are running in either. If the work needs more",
  "hands, say so in your report; the main session decides whether to start more."
];
var PINNED_REPORT_MAIN = [
  "3. Begin your first answer with one line, in English even when the rest of the",
  "   answer is in another language: `Pinned memory read: <id>, <id>`. List only",
  "   the ids whose body you received from `memory read` in this session. If there",
  "   are no `Pinned` entries, write `Pinned memory read: none`."
];
var READ_REPORT_MAIN = [
  "",
  "In any turn where you run `memory read` for an entry outside `Pinned`, begin",
  "that turn's answer with one line, in English: `Memory read: <id>, <id>`. List",
  "only the ids whose body you received from `memory read` in that turn."
];
function buildStartInstructions(storageRoot, opts) {
  const o = opts || {};
  const out = [];
  const push = (...lines) => out.push(...lines);
  push(
    "AgentBridge keeps the conversations and working state of this project across",
    "sessions and across agents (claude, codex, agy), and runs other agents as",
    "subagents. None of what it keeps is in this prompt; you get it by running a",
    "command. Which command to run and when is in the `agentbridge-cli` skill. Open",
    "that skill before you run a command."
  );
  const note = windowRunNote(storageRoot);
  if (note) push("", note);
  push("", "## Long-term memory", "");
  const idx = o.indexPaths || {};
  const indexLines = [];
  if (idx.user) indexLines.push("- User memory index: " + idx.user);
  if (idx.project) indexLines.push("- This project's memory index: " + idx.project);
  if (indexLines.length === 0) {
    push("No long-term memory index is available in this session.");
  } else {
    push(
      "Long-term memory is the record of how this user works and of this project's",
      "rules and decisions. Each entry in the index files below has an id",
      "(`<category>/<slug>`), a title and a one-line summary; the bodies are not there.",
      "",
      ...indexLines,
      "",
      "Before your first answer in this session, do these steps in order:",
      "",
      "1. Read the index files above.",
      "2. For each entry under `Pinned`, run `memory read <id>`. Pinned entries are",
      "   rules the user fixed for every task in this session. The summary in the",
      "   index does not stand in for the body: reading the summary is not reading",
      "   the entry.",
      ...o.isSub ? [] : PINNED_REPORT_MAIN,
      "",
      "For the other entries, read a body with `memory read <id>` only when the entry",
      "bears on the user's request. When the topic of the request changes during the",
      "session, look again in the index you already read.",
      ...o.isSub ? [] : READ_REPORT_MAIN
    );
  }
  push(
    "",
    "## Your agent's own memory",
    "",
    "Do not write to the memory feature that the agent program you are running in",
    "provides on its own (for example Claude Code's memory directory and MEMORY.md).",
    "When something is worth remembering, record it only with AgentBridge",
    "`memory add`. What to record is set out in the `Recording something` section of",
    "the `agentbridge-cli` skill.",
    "",
    "## Subagents",
    "",
    ...o.isSub ? SUB_SUB : SUB_MAIN,
    "",
    "## Language",
    "",
    "Answer in the language the user writes in, even though this notice is in",
    "English. When languages are mixed, follow the language of the most recent user",
    "message."
  );
  return out.join("\n");
}
function buildProposalBlock() {
  return [
    "Look back over the last five turns against the bar in the `Recording something`",
    "section of the `agentbridge-cli` skill. If something clears it, record it with",
    "`memory add`. If nothing does, which is most of the time, do nothing."
  ].join("\n");
}
async function resolveProfileIds(wsDir) {
  let project = null;
  try {
    const workspacePath = JSON.parse(
      fs.readFileSync(path.join(wsDir, "workspace.json"), "utf8")
    ).workspacePath;
    if (typeof workspacePath === "string" && workspacePath) {
      project = await resolveProjectProfileId2(workspacePath);
    }
  } catch {
  }
  return { user: resolveProfile2(path.basename(wsDir)), project };
}
async function indexPathFor(globalDir, profileId, scope) {
  if (!profileId) return null;
  try {
    return await syncProfileIndex2(globalDir, profileId, scope);
  } catch (e) {
    process.stderr.write("agentbridge-memory: index sync skipped \u2014 " + String(e && e.message ? e.message : e) + "\n");
    const existing = profileIndexPath2(globalDir, profileId, scope);
    return fs.existsSync(existing) ? existing : null;
  }
}
async function main() {
  const parsed = parseArgs(process.argv.slice(2));
  if (parsed.cmd !== "inject") {
    process.stderr.write(
      "agentbridge-memory: usage: inject --agent <claude|codex|agy> --event <name>\n"
    );
    process.exit(2);
  }
  if (parsed.agent !== "claude" && parsed.agent !== "codex" && parsed.agent !== "agy") {
    process.stderr.write("agentbridge-memory: --agent must be claude|codex|agy\n");
    process.exit(2);
  }
  if (!parsed.event || !ALLOWED_EVENTS.has(parsed.event)) {
    process.stderr.write(
      "agentbridge-memory: --event required, one of: " + Array.from(ALLOWED_EVENTS).join("|") + "\n"
    );
    process.exit(2);
  }
  const realpath = (v) => {
    try {
      return fs.realpathSync(v);
    } catch {
      return path.resolve(v);
    }
  };
  const storageRoot = realpath(path.dirname(path.dirname(__filename)));
  const wsDir = process.env.AGENTBRIDGE_WS_DIR ? realpath(process.env.AGENTBRIDGE_WS_DIR) : "";
  if (!wsDir) {
    process.stdout.write(JSON.stringify(buildHookOutput(parsed.agent, parsed.event, "")));
    process.exit(0);
  }
  const rel = path.relative(storageRoot, wsDir);
  if (!rel || rel.startsWith("..") || path.isAbsolute(rel)) {
    process.stderr.write("agentbridge-memory: AGENTBRIDGE_WS_DIR must live under the storage root\n");
    writeHookError(wsDir, parsed.agent, parsed.event, "AGENTBRIDGE_WS_DIR\uAC00 \uC800\uC7A5\uC18C \uB8E8\uD2B8 \uBC16\uC744 \uAC00\uB9AC\uD0A8\uB2E4");
    process.stdout.write(JSON.stringify(buildHookOutput(parsed.agent, parsed.event, "")));
    process.exit(0);
  }
  const stdinRaw = await readStdin(200);
  try {
    const token = process.env.AGENTBRIDGE_WS_SESSION || "";
    let sid = extractSessionIdFromStdin2(stdinRaw, parsed.agent);
    if (!sid) {
      if (parsed.agent === "agy") sid = process.env.ANTIGRAVITY_CONVERSATION_ID || "";
      else if (parsed.agent === "codex") sid = process.env.CODEX_THREAD_ID || "";
    }
    const captureHere = !START_EVENTS.has(parsed.event);
    if (captureHere && parsed.agent !== "claude" && token && sid && token === path.basename(token)) {
      const dir = path.join(wsDir, "sessions", token);
      fs.mkdirSync(dir, { recursive: true });
      const out = path.join(dir, "captured.json");
      const tmp = out + "." + process.pid + ".tmp";
      fs.writeFileSync(
        tmp,
        JSON.stringify({
          agent: parsed.agent,
          modelSessionId: sid,
          ppid: process.ppid,
          capturedAt: Date.now()
        })
      );
      fs.renameSync(tmp, out);
    }
  } catch (e) {
    const msg = String(e && e.message ? e.message : e);
    process.stderr.write("agentbridge-memory: capture write skipped \u2014 " + msg + "\n");
    writeHookError(wsDir, parsed.agent, parsed.event, "\uC138\uC158 id \uCEA1\uCC98 \uC2E4\uD328 \u2014 " + msg);
  }
  if (INJECTION_EVENTS.has(parsed.event)) {
    try {
      const token = process.env.AGENTBRIDGE_WS_SESSION || "";
      if (token && token === path.basename(token)) {
        const sid = extractSessionIdFromStdin2(stdinRaw, parsed.agent);
        const dir = path.join(wsDir, "sessions", token);
        fs.mkdirSync(dir, { recursive: true });
        const out = path.join(dir, "turn-start.json");
        const tmp = out + "." + process.pid + ".tmp";
        fs.writeFileSync(
          tmp,
          JSON.stringify({ agent: parsed.agent, event: parsed.event, sessionId: sid, at: Date.now() })
        );
        fs.renameSync(tmp, out);
      }
    } catch (e) {
      const msg = String(e && e.message ? e.message : e);
      process.stderr.write("agentbridge-memory: turn start write skipped \u2014 " + msg + "\n");
      writeHookError(wsDir, parsed.agent, parsed.event, "\uD134 \uC2DC\uC791 \uC2E0\uD638 \uC4F0\uAE30 \uC2E4\uD328 \u2014 " + msg);
    }
  }
  if (TERMINATION_EVENTS.has(parsed.event)) {
    try {
      const token = process.env.AGENTBRIDGE_WS_SESSION || "";
      if (token && token === path.basename(token)) {
        let payload = null;
        try {
          payload = JSON.parse(stdinRaw);
        } catch {
          payload = null;
        }
        const dir = path.join(wsDir, "sessions", token);
        fs.mkdirSync(dir, { recursive: true });
        const out = path.join(dir, "turn-signal.json");
        const tmp = out + "." + process.pid + ".tmp";
        fs.writeFileSync(tmp, JSON.stringify(buildTurnSignal(parsed.agent, parsed.event, payload)));
        fs.renameSync(tmp, out);
      }
    } catch (e) {
      const msg = String(e && e.message ? e.message : e);
      process.stderr.write("agentbridge-memory: turn signal write skipped \u2014 " + msg + "\n");
      writeHookError(wsDir, parsed.agent, parsed.event, "\uD134 \uC885\uB8CC \uC2E0\uD638 \uC4F0\uAE30 \uC2E4\uD328 \u2014 " + msg);
    }
    if (parsed.event === "Stop") {
      try {
        await bumpTurnCount2(sessionDirOf(wsDir));
      } catch {
      }
    }
    process.stdout.write(JSON.stringify(buildTerminationOutput(parsed.agent)));
    process.exit(0);
  }
  if (START_EVENTS.has(parsed.event)) {
    const indexPaths = { user: null, project: null };
    try {
      const ids = await resolveProfileIds(wsDir);
      const globalDir = getGlobalDir2(storageRoot);
      indexPaths.user = await indexPathFor(globalDir, ids.user, "user");
      indexPaths.project = await indexPathFor(globalDir, ids.project, "project");
    } catch (e) {
      process.stderr.write("agentbridge-memory: index skipped \u2014 " + String(e && e.message ? e.message : e) + "\n");
    }
    const isSub = isSubSession(wsDir, process.env.AGENTBRIDGE_WS_SESSION || "");
    process.stdout.write(
      JSON.stringify(
        buildHookOutput(
          parsed.agent,
          parsed.event,
          wrapInjectedContext2(buildStartInstructions(storageRoot, { indexPaths, isSub }))
        )
      )
    );
    process.exit(0);
  }
  if (!INJECTION_EVENTS.has(parsed.event)) {
    process.stdout.write(JSON.stringify(buildHookOutput(parsed.agent, parsed.event, "")));
    process.exit(0);
  }
  if (parsed.agent === "agy") {
    const n = extractInvocationNum2(stdinRaw);
    if (n !== null && n !== 0) {
      process.stdout.write(JSON.stringify(buildHookOutput(parsed.agent, parsed.event, "")));
      process.exit(0);
    }
  }
  let proposal = "";
  try {
    if (isProposalTurn2(await readTurnCount2(sessionDirOf(wsDir)))) proposal = buildProposalBlock();
  } catch {
  }
  process.stdout.write(
    JSON.stringify(
      buildHookOutput(parsed.agent, parsed.event, proposal ? wrapInjectedContext2(proposal) : "")
    )
  );
  process.exit(0);
}
function buildTerminationOutput(agent) {
  if (agent === "agy") return { decision: "stop" };
  return { suppressOutput: true };
}
function buildHookOutput(agent, event, additionalContext) {
  if (agent === "agy") {
    if (!additionalContext) return {};
    return {
      injectSteps: [{ ephemeralMessage: additionalContext }]
    };
  }
  return {
    hookSpecificOutput: {
      hookEventName: event,
      additionalContext
    },
    suppressOutput: true
  };
}
main().catch((err) => {
  process.stderr.write("agentbridge-memory: " + String(err && err.stack ? err.stack : err) + "\n");
  let fallbackEvent = "UserPromptSubmit";
  let fallbackAgent = "claude";
  try {
    const parsed = parseArgs(process.argv.slice(2));
    if (parsed.event && ALLOWED_EVENTS.has(parsed.event)) fallbackEvent = parsed.event;
    if (parsed.agent === "claude" || parsed.agent === "codex" || parsed.agent === "agy") {
      fallbackAgent = parsed.agent;
    }
  } catch {
  }
  process.stdout.write(JSON.stringify(buildHookOutput(fallbackAgent, fallbackEvent, "")));
  process.exit(0);
});
