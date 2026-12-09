// 장기 기억 정리 스킬 본문 (0.9.0 spec/04, 0.11.0 spec/02 §7).
//
// 기억은 대화 중에 승인 없이 쌓이므로 낡은 항목과 같은 말을 하는 항목이 생긴다. 정리 절차는 이
// 스킬 본문이 전부다 — 승인은 대화에서 받고 모델이 파일을 직접 고친다. 정리는 모든 프로젝트의 기억을
// 대상으로 하므로 이 세션의 프로젝트에만 닿는 CLI 명령을 쓰지 않는다.
//
// 마이그레이션(memoryMigrate.ts)은 형식만 바꾼다. 옮겨진 기억의 설명을 한 줄로, 본문을
// Why/How to apply로 다시 쓰는 일이 이 스킬의 몫이다.
//
// `agentbridge-cli` 스킬과 따로 둔다. 드물게 쓰는 긴 절차라 그 스킬을 열 때마다 함께 읽힐 이유가
// 없다. 설치·갱신·제거는 `agentbridge-cli` 스킬과 같은 자리, 같은 시점이다(skillInstaller).
//
// 본문은 영어다(기존 스킬과 같은 규칙). 기억 폴더의 절대경로는 설치 위치(cliPath)에서 정해
// 본문에 박는다 — cliPath는 <저장소 루트>/bin/agentbridge.js이고 기억 폴더는 <저장소 루트>/global이다.

import { dirname, join } from 'node:path';

export const CLEANUP_SKILL_DIR_NAME = 'agentbridge-memory-cleanup';

export function renderCleanupSkillMarkdown(opts: { execPath: string; cliPath: string }): string {
  const globalDir = join(dirname(dirname(opts.cliPath)), 'global');
  return `---
name: agentbridge-memory-cleanup
description: >-
  Use only when the user asks to clean up, refresh, prune, deduplicate or merge
  AgentBridge long-term memory — "기억 정리해", "메모리 중복 합쳐", "오래된 기억
  지워", "기억 최신화해", "clean up memory". Works on the memory files directly:
  reads the global memory and every project's memory, checks facts against the
  current code, rewrites descriptions and bodies into the memory format, shows a
  plan, and after the user approves it in chat, edits, deletes and moves the
  files — with a backup taken at the start and a final check against it at the
  end.
---

# Cleaning up AgentBridge memory

Open the \`agentbridge-cli\` skill before this one — command usage lives there,
and this skill does not repeat it.

## What this does

Long-term memory grows one memory at a time, during conversations, with no
approval step. Over time several things go wrong: several memories say the
same thing; facts that were true then are no longer true; a one-off event is
kept as if it were a rule; a memory sits in the wrong scope; and a memory does
not follow the memory format — its description is not one line that says when
it is needed, its body has no \`**Why:**\` / \`**How to apply:**\`, or its type is
wrong. Memories carried over from the old format by the app's migration have
exactly these gaps. This skill reads the whole memory at once and fixes them.

- The target is the global memory and the memory of every project. It is the
  same no matter which project this session was opened in. The IR (the
  compacted working state) is not a target.
- Work on the files directly. Do not use AgentBridge CLI commands for any part
  of this — \`memory project\`, \`memory update\` and \`memory delete\` reach only
  the global memory and the project this session was opened in, and cleanup
  covers all of them.
- Change only what the user approves in this conversation.
- Take a backup before the first change, verify against it at the end, and
  delete it when done.
- Write every plan, question, status line and report in the language of the
  user's latest message. Keep commands, paths, names and Markdown headings as
  they are.

## How memory is laid out

The memory folder is \`${globalDir}\`.

- The global memory is \`profiles/default/\`. Project memory is
  \`projects/<folder>/\`, one folder per repository. The folder name comes from
  the repository's normalized git \`origin\`, or from the workspace path when
  there is no remote; clones of the same remote share one folder.
- \`projects/<folder>/workspaces.json\` lists the repository paths that use that
  folder: \`{ "workspaces": ["<absolute path>", ...] }\`. If the file is missing
  or a path is not on disk, that project cannot be checked against its code —
  unless another clone of the same \`origin\` is on disk; check against that.
- A memory is one file, \`docs/<name>.md\`, directly under \`docs/\` — no
  subfolders. The app reads only \`.md\` files directly under \`docs/\` that start
  with the header below; any other file there is not read.
- A memory file:

      ---
      name: <name>
      description: <one line>
      metadata:
        type: user | feedback | project | reference
        pinned: true
      ---

      <body>

  - \`name\` is the memory's id and equals the file name without \`.md\`. It is
    lowercase letters (Korean included), digits and hyphens, at most 60
    characters. A name appears at most once across the global memory and any
    one project.
  - \`description\` is one line of at most 150 characters. The index shows it
    and a session decides from it whether to open the memory, so it says when
    the memory is needed and its core rule.
  - \`type\`: \`user\` — who the user is (role, expertise, preferences);
    \`feedback\` — guidance the user gave on how to work, corrections and
    confirmed approaches alike; \`project\` — ongoing work, goals or constraints
    the code and git history do not show; \`reference\` — where things are
    outside (URLs, dashboards, tickets).
  - \`pinned: true\` only on pinned memories. Pinned memories come first in the
    index and every session reads their bodies before its first answer: a
    pinned global memory in every project, a pinned project memory in that
    project only.
  - The body states the fact. For \`feedback\` and \`project\`, the fact is
    followed by a \`**Why:**\` line (the reason, the user's own words where the
    wording is the point) and a \`**How to apply:**\` line. \`[[<name>]]\` links
    another memory.
- \`index.md\` at the top of each memory folder is generated by the app, one
  line per memory: \`- <name> — <description>\` under \`#### Pinned\` and then
  \`#### <type>\` headings. Do not edit or delete it; the app rebuilds it at the
  next session launch or memory write. Each index must stay within 9,000
  bytes, because every session carries the global index and its project's
  index in its instructions. Count bytes, not characters: a Korean character
  is 3 bytes in UTF-8, so 150 Korean characters already take 450.
- \`backups/\` holds backups the app's migration took. It is not memory; leave
  it alone.
- The app's migration carried old memories over mechanically: the old summary
  became the description, the old details the body, and the old category gave
  the type — \`role\` → user; \`workflows\`, \`conventions\`, \`verification\` →
  feedback; \`repos\`, \`domain\`, \`general\` → project; \`infra\` → reference.
  A type that matches this table may be a mechanical guess; check it against
  the content.

## Steps

### 1. Prepare

1. Look for backups an earlier cleanup left behind: folders named
   \`agentbridge-memory-backup-*\` (and \`agentbridge-memory-staging-*\`) under
   \`$TMPDIR\` and \`/tmp\`. If there are any,
   say they are left from a cleanup that did not finish and ask whether to
   delete them. A run whose restore could not be confirmed keeps its backup on
   purpose, so do not delete one without the user's answer, and do not restore
   from one unless the user asks.
2. Ask the user not to pin or unpin in the memory panel until you say cleanup
   is done. That would touch the files you are changing.
3. Check, before touching anything live, that you can write, rename and delete
   inside the memory folder and write to a temporary folder. If any of these is
   blocked, change nothing and report what is blocked.
4. Back up. Copy \`profiles/\` and \`projects/\` of the memory folder into a new
   folder of this run, \`$TMPDIR/agentbridge-memory-backup-<date-time>/\` (use
   \`/tmp\` if \`TMPDIR\` is unset or not writable). Confirm the copy has the same
   files with the same contents. Keep it outside the memory folder, where the
   panel's recursive file watch does not reach. Tell the user the path. This
   backup is the starting state you verify against and the place you restore
   from.
5. Whenever you stop to wait for the user while the backup exists — for the
   plan approval, for a question — say where the backup is and that it will be
   deleted if cleanup is dropped. If the user ends the conversation there, the
   backup would otherwise stay behind.

### 2. Read and check against the present

1. Read every scope's \`docs/\` the way the app does. Note separately any file
   that is not a memory (not \`.md\`, in a subfolder, or without the header).
   These are pre-existing exceptions.
2. Where a memory states facts — versions, file or command names, settings,
   how a tool behaves, folder layout, the state of some work — check them
   against the present. Project memory: that repository's code, docs, config
   and git history (paths from \`workspaces.json\`). Global memory: the
   repositories it concerns and newer memories. If repositories disagree, or
   none is available, mark the fact as unverified. An unverified fact is never
   a reason to delete or refresh; the memory can still be rewritten into the
   format. Note where two memories contradict each other and ask.

### 3. Decide

Give each memory exactly one final disposition. Any rewrite needed to reach it
belongs to that disposition. When you cannot decide whether to keep, delete,
merge or move a memory, the disposition is **Question**: rewrite it into the
format where it is, without deciding the open point, and the plan says what
you need to know. When two memories contradict each other, both are
Questions.

- **Keep** — the memory is right and already follows the memory format.
- **Rewrite** — the content holds, but the memory does not follow the format.
  - Description: one line of at most 150 characters that says when the memory
    is needed and its core rule. A memory carried over from the old format has
    its old summary here, often several sentences long.
  - Body: the fact first; for \`feedback\` and \`project\`, then \`**Why:**\` and
    \`**How to apply:**\`. Keep the grounds and the user's own words — move them
    into \`**Why:**\`, do not drop them. Past cases that only illustrate the
    rule can be folded into one line. Never invent a reason. The user's own
    words setting the rule count as one — quote them. When the memory records
    neither, write that the reason is not recorded (in the memory's language)
    and list the memory in the plan so the user can supply one.
  - Type: fix a type the migration's default mapping got wrong.
  - Name: shorten a name that is long or no longer fits. Update every
    \`[[<old name>]]\` link to it, and every place another memory refers to it
    by its old name or old title in plain text.
- **Refresh** — a fact changed but the rule it supports still holds. Write the
  current fact; keep the old one in the body, dated, only when it is needed as
  grounds. When you can confirm only that the old fact no longer holds, write
  that, dated, instead of guessing the new one. Apply the format while you are
  at it.
- **Delete** — the memory only records a past state ("we are at stage X",
  "the latest version is Y"); or it is how one task was done and matters to no
  other task; or a durable source already states the whole rule wherever the
  memory applies. A durable source is the repository's code or a document git
  tracks and that states rules — not a history such as PROGRESS or a
  changelog — or an instruction file that every harness loads on its own: the
  rule must be in CLAUDE.md, AGENTS.md and GEMINI.md alike, since claude, codex
  and agy each read only their own. A file git ignores — HANDOFF.md, local
  notes — is not a durable source: it is rewritten and pruned over time, and
  the rule would vanish from both places. If the memory holds something the
  source does not — the user's reason, their own words — Rewrite it down to
  that instead of deleting it.
- **Merge** — two or more memories give the same instruction under the same
  conditions. Several memories saying one thing a little differently cost
  index space and blur the rule. Sub evaluations are kept as one memory: the
  global \`feedback\` memory \`sub-evaluation\`. Its body starts with one
  \`**Why:**\` and one \`**How to apply:**\` for the whole memory, then has one
  section per harness and model, each a one-paragraph conclusion followed by
  its cases. Keep each model's recent cases and fold older ones into that
  section's conclusion. Do not remove a model's section: whether the model is
  still offered is the orchestration skill's call, which can run
  \`agent models\`.
  A project memory that gives the same instruction as a global memory merges
  into the global one; anything only that project needs stays in a project
  memory.
- **Move** — the memory is in the wrong scope.
  - The same rule in three or more different project folders is this user's
    general rule. Generalize it into one global memory and delete the project
    copies; if the global memory already has the rule, merge into it.
  - A rule repeated in only two projects stays where it is. Two can be
    coincidence.
  - A global memory that concerns one project only moves to that project; in
    every other project it takes index space for nothing. If the content does
    not say which project, ask.
  - A memory found in one project whose content is not tied to it: ask
    whether it should move up to the global memory.
- **Links** — a \`[[<name>]]\` whose target does not exist in the same project
  or the global memory is broken. Point it to the right memory, or remove it
  and write what the memory needs into it directly.
- **Budget** — estimate each folder's index after the plan in UTF-8 bytes: one
  line \`- <name> — <description>\` per memory plus the headings. If an index
  would exceed 9,000 bytes, a line can take about 9,000 divided by the number
  of memories, and the name is part of the line — a long Korean name can be a
  third of it. Bring it under with shorter descriptions, shorter names, merges
  or deletions, and say which.
- When the evidence conflicts or cannot be checked, do not delete — ask.

### 4. Show the plan and wait for approval

Change no file in the memory folder before the user approves.

Write the final content of every file you would change into a staging folder
of this run outside the memory folder, next to the backup
(\`agentbridge-memory-staging-<date-time>/\`, same relative paths). The staging
folder is the plan's full text; the plan in chat lists dispositions and the
points that need a decision, and tells the user where the staging folder is.

- Rewrite: memories that only change format (description, Why/How, type,
  name) as one batch, approved together — per scope the count, the staging
  path, and three examples (old name → new name, new description). List type
  changes and memories whose reason is not recorded separately, one line
  each.
- Refresh: scope, name, what changes into what, and the evidence (the file or
  commit you checked).
- Delete: scope, name, description, one-line reason. Mark pinned memories.
- Merge: the memory that stays, the memories that go, one-line reason.
- Move: the exact path before and after, one-line reason. For a move up to the
  global memory, the projects it was found in. Say so when a pin starts or
  stops appearing in some projects because of the move.
- Links: each broken link and how it is resolved.
- Budget: each index's estimated size before and after.
- Pre-existing exceptions from step 2, and whether to fix them (a fix becomes
  a plan item of its own).
- Questions: each memory left as it is, and what you need to know.
- Keep: a count per scope and the list of names only.

Every changed file's final content is settled in the staging folder. If a
destination already has a file, or two items claim the same path, defer that
item unless the user approves a merge or a different name. Change the plan
wherever the user says so. When the plan is long, the user may approve it in
parts; apply only the approved parts.

### 5. Apply

1. Right before the first write, compare the memory folder with the backup. If
   anything changed while the user was reading the plan, redo the plan for the
   affected items and get approval again.
2. Before each change, write down the path, its state before and its expected
   state after. This run log is what you restore from if something fails.
3. Apply only what was approved, copying the final content from the staging
   folder.
   - Rewrite and Refresh: write the file with the approved header and body.
     Keep \`pinned: true\` when it was there. When the name changes, write the
     new file \`docs/<new name>.md\`, check it, then remove the old file.
   - Delete: remove the file.
   - Merge: keep the memory with the most content and write it with a
     description that concludes the whole group. Join the bodies so no grounds
     or case is lost — except in \`sub-evaluation\`, where older cases are
     folded into the conclusion of their section. If any memory in the group
     was pinned, keep \`pinned: true\`. Write and check the kept file before
     removing the others.
   - Move up while merging: if the global memory already has the rule, merge
     into that file. Otherwise move the project memory with the most content
     to \`profiles/default/docs/\` and generalize wording that was tied to one
     project.
   - Move: move the file to the target folder's \`docs/\`, creating it if
     needed. Check right before writing that the destination is still free.
   - Links: write what the plan says.
   - Create no memory file except at an approved move or rename destination.
4. If any write, move or delete fails, or the run is interrupted, go to
   **Restore**.

### 6. Verify

Build the expected final state from the backup and the approved plan items,
and compare the live memory folder with it.

1. File set: added, removed and changed paths, compared both ways, match the
   expected state exactly — no unplanned new file, no unplanned change.
2. Contents: every changed file has its approved content; every other file
   equals the backup.
3. Paths: every changed or new memory is exactly \`docs/<name>.md\` with
   \`name\` equal to the file name, and no name appears twice across the
   global memory and any one project. Pre-existing exceptions equal the backup.
4. Format: every changed or new memory starts with the header; \`name\` is
   valid; \`description\` is one line of at most 150 characters; \`type\` is one
   of the four; the body is not empty; \`feedback\` and \`project\` bodies have
   \`**Why:**\` and \`**How to apply:**\`.
5. Pins: every memory pinned at the start is still pinned, or the file it was
   merged, moved or renamed into is — except a pinned memory whose deletion
   was approved. Count the pins at the start; a check that finds nothing to
   check when there were pins has failed.
6. Links: no \`[[<name>]]\` points to a missing memory.
7. Budget: each folder's estimated index is within 9,000 bytes, or the plan
   recorded why not.
8. Non-memory files — \`workspaces.json\` and \`profile.json\`, where present —
   equal the backup. Leave \`index.md\` out of this check: the app rebuilds it.
9. Questions: every Question memory is in the format and its open point is
   unchanged — same scope, not deleted or merged.

If any check fails, go to **Restore**. Do not patch your way through: a fix
outside the plan is a change the user never approved.

### 7. Finish

1. Delete the backup and the staging folder, and confirm they are gone.
2. Report: memories rewritten, refreshed, deleted, merged (groups), moved and
   renamed; links fixed; each index's estimated size; how many remain per
   scope; that the backup was deleted. Tell the user the panel can be used
   again and that the indexes update at the next session launch.

## Restore

- Restore only the paths in the run log: put each changed file back to its
  state before, and remove each file this run created. Leave every path not in
  the log alone — it may have been changed elsewhere during cleanup.
- Confirm that every path in the run log now equals the backup.
- When that is confirmed, delete the backup, confirm it is gone, and report
  which step or check failed and that the memory is back to its starting
  state.
- If you cannot confirm the restore, do not delete the backup. It is then the
  only copy of the original memory. Report the paths you could not restore and
  where the backup is.
- If the user drops cleanup at any point — says to stop, or moves on to
  something else — delete the backup and the staging folder, confirm they are
  gone, and say so. If step
  5 has already written something, restore its run log first as above.
`;
}
