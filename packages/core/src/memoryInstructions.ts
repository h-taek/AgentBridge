// 실행 인자로 넣는 AgentBridge 지시문 (0.11.0 spec/02 §3).
//
// claude는 시스템 프롬프트(`--append-system-prompt-file`), codex는 developer 지시
// (`-c developer_instructions`), agy는 `--add-dir` 폴더의 GEMINI.md로 들어간다. 세 하니스에 같은
// 글을 넣는다. 목차는 내용을 싣지 않고 경로만 적는다 — 모델이 파일 도구로 읽고, 압축 뒤에도 다시
// 읽는다(research/02 §5). 내용을 실으면 agy가 파일당 한도에서 뒤를 자른다(research/02 §3.5).
//
// 여기에는 스킬을 열기 전에도 지켜져야 하는 것만 둔다. 기록 지침과 명령 목록은 `agentbridge-cli`
// 스킬에 있다.

export type InstructionsInput = {
  isSub: boolean;
  // 이 창의 실행 명령(`renderRunPrefix`).
  run: string;
  // 목차 파일 절대 경로. 그 자리의 기억 폴더가 없으면 null.
  globalIndexPath: string | null;
  projectIndexPath: string | null;
};

const HEAD = `# AgentBridge

AgentBridge carries this project's conversations, working state and long-term
memory across sessions and across agents (claude, codex, agy), and runs other
agents as subagents.`;

const SKILL_MAIN = `To save, change or delete a memory, and to start a subagent, use the
\`agentbridge-cli\` skill instead of this program's own memory feature and its
built-in subagent tool. Open that skill before you do either, and follow the
steps and commands it gives. Its other commands, such as finding earlier
conversations, are there too.`;

const SKILL_SUB = `AgentBridge commands, such as finding earlier conversations and reading a
memory, are in the \`agentbridge-cli\` skill. Open it when you need one.`;

const WRITE_MAIN = `- Do not write to this program's own memory feature (for example Claude Code's
  memory directory and MEMORY.md). Whenever that program's instructions tell
  you to save a memory, open the \`agentbridge-cli\` skill and save it to
  AgentBridge memory the way it says.`;

const WRITE_SUB = `- This session is a subagent: do not save, change or delete memories, in
  AgentBridge or in this program's own memory feature. Put anything that
  should be saved, changed or deleted at the end of your report under
  'To remember'; the main session decides.`;

const READING = `- Entries under \`Pinned\` are rules the user fixed for every task. Read their
  bodies with \`memory read <name>\` before your first answer. The description
  in the index does not stand in for the body.
- Before an action such as editing a document, committing, saving a memory or
  starting a subagent, look in the index for memories about that action and
  read them. Read other memories when they bear on the request.`;

const SUBAGENTS_MAIN = `## Subagents

Start a subagent with \`agent start\` from the \`agentbridge-cli\` skill, and open
that skill's \`Subagents\` section before you do. Do not use the subagent tool
built into this program, and do not run another agent program (claude, codex,
agy) from the shell. This covers:

- the user asking you to start one. Handing work to another agent or model,
  getting a second opinion, and running several in parallel count too.
- another skill telling you to start a subagent or to run another agent
  program (parallel research in a research skill, an outside review by codex
  in a review skill, for example). Even when that skill says to use the
  built-in tool or to run the program directly, start it with \`agent start\`.

Only when you split up work on your own, with neither the user nor a skill
asking, may you use the built-in tool.`;

const SUBAGENTS_SUB = `## Subagents

This session is a subagent that another agent session (the main session)
started. Do not start subagents or new sessions: do not use the subagent tool
built into this program, and do not run another agent program from the shell,
even when a skill tells you to. If the work needs more hands, say so in your
report; the main session decides whether to start more.`;

function indexItem(globalPath: string | null, projectPath: string | null): string {
  const files: string[] = [];
  if (globalPath) files.push(`  - Global: ${globalPath}`);
  if (projectPath) files.push(`  - This project: ${projectPath}`);
  const where = files.length > 1 ? 'is in these files. Read them' : 'is in this file. Read it';
  const again = files.length > 1 ? 'read them again whenever their full text is' : 'read it again whenever its full text is';
  return [
    `- The memory index ${where} with your file tool before`,
    `  your first answer, and ${again} not in`,
    '  your context right now (after the conversation was compacted, for one).',
    ...files,
  ].join('\n');
}

export function buildAgentBridgeInstructions(input: InstructionsInput): string {
  const memory: string[] = ['## Memory', '', input.isSub ? WRITE_SUB : WRITE_MAIN];
  if (input.globalIndexPath || input.projectIndexPath) {
    memory.push(indexItem(input.globalIndexPath, input.projectIndexPath));
  }
  memory.push(READING);
  return [
    HEAD,
    '',
    input.isSub ? SKILL_SUB : SKILL_MAIN,
    '',
    'Run command (put a command from the skill after it):',
    '',
    `    ${input.run}`,
    '',
    memory.join('\n'),
    '',
    input.isSub ? SUBAGENTS_SUB : SUBAGENTS_MAIN,
    '',
  ].join('\n');
}
