// 실행 인자로 넣는 AgentBridge 지시문 (0.11.0 spec/02 §3).
//
// claude는 시스템 프롬프트(`--append-system-prompt-file`), codex는 developer 지시
// (`-c developer_instructions`), agy는 `--add-dir` 폴더의 GEMINI.md로 들어간다. 세 경로 모두
// 압축 뒤에도 남는다(research/02 §3). 목차는 claude·codex에는 내용을 넣고, agy에는 절대 경로로
// 끌어오는 줄을 넣는다 — agy는 매 턴 규칙을 다시 읽으므로 세션 도중 바뀐 목차도 보인다.

export type MemoryIndexRef = {
  // claude·codex: 목차 내용. agy: 목차 파일 절대 경로.
  content?: string;
  path?: string;
};

export type InstructionsInput = {
  isSub: boolean;
  // 이 창의 실행 명령(`renderRunPrefix`).
  run: string;
  globalIndex: MemoryIndexRef | null;
  projectIndex: MemoryIndexRef | null;
  // 'inline'은 목차 내용을, 'include'는 agy 끌어오기 줄을 싣는다.
  indexMode: 'inline' | 'include';
};

const HEAD = `# AgentBridge

AgentBridge keeps this project's conversations and working state across
sessions and across agents (claude, codex, agy), and runs other agents as
subagents. What it keeps is not in these instructions; you get it by running a
command. Which command to run and when is in the \`agentbridge-cli\` skill.`;

const MEMORY_INTRO = `You have a long-term memory kept by AgentBridge and shared by claude, codex and
agy. It takes the place of the memory feature of the agent program you are
running in (for example Claude Code's memory directory and MEMORY.md): do not
write there.`;

const MAIN_SAVE_REDIRECT = `Whenever that program's instructions tell you to save a memory,
save it here instead.`;

const SUB_NO_WRITE = `This session is a subagent: do not save, change or delete memories. Put
anything that should be saved, changed or deleted at the end of your report
under 'To remember'; the main session decides.`;

const WRITING_GUIDE = `### Where a memory goes

- global: what holds across projects — who the user is and how they work
- project: what holds only for this repository

### One memory

A memory holds one fact. It has:

- name: a short kebab-case name. It is the memory's id.
- description: one line. The index shows it, and it decides later whether the
  memory gets opened, so say when it is needed.
- type: one of the four below.
- body: the fact. For feedback and project, follow it with a \`**Why:**\` line
  and a \`**How to apply:**\` line. Link related memories with \`[[name]]\`; a name
  that does not exist yet is fine.

### Types

- user: who the user is — role, expertise, preferences
- feedback: guidance the user has given on how to work — both corrections and
  approaches they confirmed. Include why.
- project: ongoing work, goals or constraints that the code and git history do
  not show. Turn relative dates into absolute ones.
- reference: where things are outside — URLs, dashboards, tickets

### Saving, changing, deleting

- Before saving, look in the index below for a memory that already covers it.
  If one does, change it with \`memory update\`; otherwise use \`memory add\`.
- Delete a memory that turned out wrong or no longer holds, with
  \`memory delete\`.
- Do not save what the repository already records (code structure, past fixes,
  git history, CLAUDE.md, AGENTS.md, GEMINI.md) or what matters only to this
  conversation. If asked to remember one of those, ask what was not obvious
  about it and save that.
- Do not save what a connector or MCP server returned; save only where it is
  (a URL, a ticket id). When the user decides or confirms something about it,
  save that decision, with only as much of the rest as it needs to make sense.
  A request to save it is not by itself such a decision.`;

const READING = `### Reading

- Entries under \`Pinned\` are rules the user fixed for every task. Read their
  bodies before your first answer. The description in the index does not
  stand in for the body.
- Read other memories when they bear on the request.
- Before an action — editing a document, committing, saving a memory, starting
  a subagent — look in the index for memories about that action and read them.
- A memory is what was true when it was written. If it names a file, function
  or flag, check that it still exists before you rely on it.`;

const SUBAGENTS_MAIN = `## Subagents

When the user asks you to start a subagent, start another agent session with
\`agent start\`. Handing work to another agent or model, getting a second opinion,
and running several in parallel count as this too. In that case do not use the
subagent tool built into the agent program you are running in. How to use it is
in the \`Subagents\` section of the \`agentbridge-cli\` skill. When you split up
work on your own without the user asking, you may use the built-in tool. A
subagent's report may end with 'To remember'; decide those yourself and save,
change or delete memories accordingly.`;

const SUBAGENTS_SUB = `## Subagents

This session is a subagent that another agent session (the main session)
started. Do not start subagents or new sessions. Do not use the subagent tool
built into the agent program you are running in either. If the work needs more
hands, say so in your report; the main session decides whether to start more.`;

function commands(run: string, isSub: boolean): string {
  const lines = ['### Commands', '', `    ${run} memory read <name>`];
  if (!isSub) {
    lines.push(
      `    ${run} memory add --scope global|project --type user|feedback|project|reference \\`,
      '        --name "..." --description "..." --body "..."',
      `    ${run} memory update <name> [--type ...] [--name ...] [--description ...] [--body ...]`,
      `    ${run} memory delete <name>`,
    );
  }
  return lines.join('\n');
}

function indexSection(title: string, label: string, ref: MemoryIndexRef, mode: 'inline' | 'include'): string {
  if (mode === 'include') return `### ${title}\n\n@[${label}](${ref.path ?? ''})`;
  return `### ${title}\n\n${(ref.content ?? '').trim() || '(no entries yet)'}`;
}

export function buildAgentBridgeInstructions(input: InstructionsInput): string {
  const memory: string[] = [
    '## Memory',
    '',
    `${MEMORY_INTRO} ${input.isSub ? '' : MAIN_SAVE_REDIRECT}`.trimEnd(),
  ];
  if (input.isSub) memory.push('', SUB_NO_WRITE);
  else memory.push('', WRITING_GUIDE);
  memory.push('', READING, '', commands(input.run, input.isSub));
  if (input.globalIndex) {
    memory.push('', indexSection('Global memory index', 'Global memory index', input.globalIndex, input.indexMode));
  }
  if (input.projectIndex) {
    memory.push(
      '',
      indexSection("This project's memory index", "This project's memory index", input.projectIndex, input.indexMode),
    );
  }
  return [HEAD, '', memory.join('\n'), '', input.isSub ? SUBAGENTS_SUB : SUBAGENTS_MAIN, ''].join('\n');
}
