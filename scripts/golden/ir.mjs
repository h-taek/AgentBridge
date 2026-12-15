// Generate the IR fixtures with the built TypeScript reference from batch 0.
// After pnpm install --offline --frozen-lockfile && pnpm -r build:
//   node scripts/golden/ir.mjs
// In the Codex sandbox, set AB_TS_ROOT to the main checkout with a built core.
import { createRequire } from 'node:module';
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const tsRoot = process.env.AB_TS_ROOT || root;
const require = createRequire(import.meta.url);
const dist = join(tsRoot, 'packages/core/dist/irModule');
const { buildCompactionPrompt } = require(join(dist, 'prompt.js'));
const { assembleIR, parseRefineOutput } = require(join(dist, 'parse.js'));

const fixed = '2026-01-02T03:04:05.000Z';
const RealDate = Date;
globalThis.Date = class extends RealDate {
  constructor(...args) {
    super(...(args.length ? args : [fixed]));
  }
  static now() {
    return new RealDate(fixed).getTime();
  }
};

const path = '/golden/project';
const turn = {
  id: 't-1',
  workspaceId: 'golden',
  sessionId: 'session',
  model: 'codex',
  startedAt: fixed,
  completedAt: fixed,
  user: '시험을 실행해 주세요',
  userBytes: 27,
  assistantBody: '',
  assistantBodyBytes: 0,
  toolCalls: [
    { tool: 'exec', arg: 'cargo test', summary: 'passed' },
    { tool: 'read', arg: 'Cargo.toml' },
  ],
};
const cases = [
  'Intro\n```JSON\n{"intent":{"goal":"문자열 속 }와 \\"따옴표\\""},"tests":[{"name":"check","status":"passed"}]}\n```\nAfter',
  'Before {"intent":{"role":"review","constraints":["offline",123]},"files":[{"path":" Cargo.toml ","status":"unexpected"}],"commands":[{"cmd":"cargo test","exitCode":0}]} after',
  JSON.stringify({
    intent: { goal: 'cap' },
    decisions: Array.from({ length: 7 }, (_, i) => ({ topic: `d${i}`, choice: 'done' })),
    files: Array.from({ length: 7 }, (_, i) => ({ path: `f${i}`, status: 'read' })),
    commands: Array.from({ length: 5 }, (_, i) => ({ cmd: `cmd${i}` })),
    tests: Array.from({ length: 5 }, (_, i) => ({ name: `test${i}`, status: 'passed' })),
    pending: Array.from({ length: 5 }, (_, i) => ({ task: `task${i}` })),
  }),
  '{"intent":{"goal":"unfinished"',
];
const parsed = cases.map((output) => {
  const result = parseRefineOutput(output);
  return { output, body: result.ok ? result.body : null };
});
const previous = assembleIR({
  contextId: 'golden',
  body: parsed[0].body,
  fromModel: 'claude',
  workspacePath: path,
  previousIR: null,
});
const prompts = [
  { fromModel: 'codex', workspacePath: path, turns: [turn], currentIR: previous },
  { fromModel: 'claude', workspacePath: path, turns: [], currentIR: null },
].map((input) => ({ ...input, prompt: buildCompactionPrompt(input) }));

const outDir = join(root, 'crates/core/tests/golden/ir');
mkdirSync(outDir, { recursive: true });
writeFileSync(join(outDir, 'reference.json'), JSON.stringify({ prompts, parsed }, null, 2) + '\n');
