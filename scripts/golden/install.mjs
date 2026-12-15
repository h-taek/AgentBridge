#!/usr/bin/env node
// B2-4(설치·문안·훅 상태) 차등 대조(golden) 생성 스크립트 (plan 3.2절).
//
// 실행 전제: `pnpm install --offline --frozen-lockfile && pnpm -r build`
// 시각은 Node 내장 fake timer(`mock.timers`)로 Date 전체를 1765843200000에 고정한다.
// 순수 출력(`pure.json`), spec 원문 코드 블록(`spec_blocks.json`), 파일 부작용 바이트(`fs_effects.json`)를 따로 기록한다.

import { mock } from 'node:test';
import { promises as fsp, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const FIXED_NOW_MS = 1765843200000;
mock.timers.enable({ apis: ['Date'], now: FIXED_NOW_MS });

const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const tsRoot = process.env.AB_TS_ROOT || repoRoot;
const outDir = join(repoRoot, 'crates/core/tests/golden/install');

const core = await import(join(tsRoot, 'packages/core/dist/index.js'));

const FIXED_HOME = '/fixed/home';
const FIXED_CLI = '/fixed/home/agentbridge/bin/agentbridge';
const FIXED_GLOBAL_INDEX = '/fixed/home/agentbridge/global/profiles/default/index.md';
const FIXED_PROJECT_INDEX = '/fixed/home/agentbridge/global/projects/repo-1a2b/index.md';

function buildPureGolden() {
  const launchCases = [
    {
      name: 'claude_mixed',
      harness: 'claude',
      args: [
        '--remote-control',
        '--add-dir',
        '/workspace/extra',
        '--fallback-model',
        'sonnet',
        '--session-id',
        '1111',
        '--model',
        'opus',
        '--model=haiku',
        '--effort',
        'high',
        '-r',
        'prev-id',
        '--resume',
        '--worktree',
        'wt-1',
        '-w',
        '-c',
        '--continue',
        '--fork-session',
        '--no-session-persistence',
        '-p',
        '--print',
        '--desktop',
        '--bg',
        '--background',
        'stray-positional',
        '--',
        ' trailing prompt ',
        '--ignored-after-dashdash',
      ],
    },
    {
      name: 'codex_mixed',
      harness: 'codex',
      args: [
        'resume',
        '--search',
        '-s',
        'workspace-write',
        '-m',
        'o3',
        '--model=gpt-5',
        '--local-provider',
        'ollama',
        '-C',
        '/other',
        '--cd=/other2',
        '--remote',
        'r1',
        '--oss',
        '--worktree',
        '-c',
        'model="o3"',
        '-cmodel_provider=openai',
        '--config',
        'model_reasoning_effort="high"',
        '--config=sandbox_workspace_write.writable_roots=["/a"]',
        '-c',
        'model_verbosity="low"',
        '-cshell_environment_policy.inherit=all',
        '--config',
        'approval_policy="on-request"',
        '--config=notify=["say"]',
        '-c',
      ],
    },
    {
      name: 'agy_mixed',
      harness: 'agy',
      args: [
        '--remote-control',
        '--sandbox',
        '--add-dir',
        '/extra',
        '--conversation',
        'conv-1',
        '--conversation=conv-2',
        '-p',
        'one',
        '--print',
        'two',
        '--prompt',
        'three',
        '-i',
        'four',
        '--prompt-interactive',
        'five',
        '--model',
        'gemini',
        '--effort',
        'high',
        '-c',
        '--continue',
        '--remote-agent',
        'positional',
        '--',
        'rest',
      ],
    },
  ];

  const launchArgs = launchCases.map((c) => ({
    ...c,
    result: core.filterLaunchArgs(c.harness, c.args),
  }));

  const runs = [
    { label: 'plain', run: FIXED_CLI },
    { label: 'quoted', run: "'/fixed/O'\"'\"'Brien/my home/agentbridge/bin/agentbridge'" },
  ];
  const indexCombos = [
    { label: 'both', globalIndexPath: FIXED_GLOBAL_INDEX, projectIndexPath: FIXED_PROJECT_INDEX },
    { label: 'global_only', globalIndexPath: FIXED_GLOBAL_INDEX, projectIndexPath: null },
    { label: 'project_only', globalIndexPath: null, projectIndexPath: FIXED_PROJECT_INDEX },
    { label: 'none', globalIndexPath: null, projectIndexPath: null },
  ];

  const instructions = [];
  for (const r of runs) {
    for (const isSub of [false, true]) {
      for (const idx of indexCombos) {
        instructions.push({
          name: `${r.label}_${isSub ? 'sub' : 'main'}_${idx.label}`,
          isSub,
          run: r.run,
          globalIndexPath: idx.globalIndexPath,
          projectIndexPath: idx.projectIndexPath,
          markdown: core.buildAgentBridgeInstructions({
            isSub,
            run: r.run,
            globalIndexPath: idx.globalIndexPath,
            projectIndexPath: idx.projectIndexPath,
          }),
        });
      }
    }
  }

  const skills = {
    skillVersion: core.SKILL_VERSION,
    orchestration: core.renderOrchestrationSkillMarkdown(),
    cleanupPlain: core.renderCleanupSkillMarkdown({
      execPath: '/unused',
      cliPath: FIXED_CLI,
    }),
    cleanupSpaced: core.renderCleanupSkillMarkdown({
      execPath: '/unused',
      cliPath: '/fixed/my home/agentbridge/bin/agentbridge',
    }),
  };

  return { fixedNowMs: FIXED_NOW_MS, launchArgs, instructions, skills };
}

async function collectTreeBytes(rootDir) {
  const out = {};
  async function walk(dir) {
    let entries;
    try {
      entries = await fsp.readdir(dir, { withFileTypes: true });
    } catch {
      return;
    }
    entries.sort((a, b) => a.name.localeCompare(b.name));
    for (const e of entries) {
      const full = join(dir, e.name);
      if (e.isDirectory()) {
        await walk(full);
      } else if (e.isFile()) {
        const rel = relative(rootDir, full).split('\\').join('/');
        out[rel] = await fsp.readFile(full, 'utf8');
      }
    }
  }
  await walk(rootDir);
  return out;
}

async function withTempDir(fn) {
  const dir = await fsp.mkdtemp(join(tmpdir(), 'ab-golden-install-'));
  try {
    return await fn(dir);
  } finally {
    await fsp.rm(dir, { recursive: true, force: true });
  }
}

async function buildFsEffectsGolden() {
  // 1. agyTrust & claudeTrust
  const trustFresh = await withTempDir(async (home) => {
    await core.trustWorkspace('/fixed/trees/MixedCase-Bridge', home);
    await core.trustFolder('/fixed/trees/MixedCase-Bridge', home);
    return collectTreeBytes(home);
  });

  const trustPreserved = await withTempDir(async (home) => {
    await fsp.mkdir(join(home, '.gemini/antigravity-cli'), { recursive: true });
    await fsp.writeFile(
      join(home, '.gemini/antigravity-cli/settings.json'),
      JSON.stringify({
        theme: 'dark',
        nested: { keep: [1, 2] },
        trustedWorkspaces: ['/existing/ws'],
      }),
      'utf8',
    );
    await fsp.writeFile(
      join(home, '.claude.json'),
      JSON.stringify({
        numStartups: 12,
        projects: {
          '/existing/proj': { hasTrustDialogAccepted: false, allowedTools: ['Read'] },
          '/fixed/trees/Tower-Bridge': { lastSessionId: 'abc' },
        },
      }),
      'utf8',
    );
    await core.trustWorkspace('/fixed/trees/Tower-Bridge', home);
    await core.trustFolder('/fixed/trees/Tower-Bridge', home);
    return collectTreeBytes(home);
  });

  // 2. codex config.toml 네 경우
  async function runCodexTomlCase(initialToml) {
    return withTempDir(async (home) => {
      if (initialToml !== null) {
        await fsp.mkdir(join(home, '.codex'), { recursive: true });
        await fsp.writeFile(join(home, '.codex/config.toml'), initialToml, 'utf8');
      }
      const inst = core.createHookInstaller({
        execPath: '/unused/exec',
        helperPath: '/unused/agentbridge-memory.js',
        homeDir: home,
      });
      await inst.installCodexHooks();
      try {
        return await fsp.readFile(join(home, '.codex/config.toml'), 'utf8');
      } catch {
        return null;
      }
    });
  }

  const codexConfigToml = {
    fresh: await runCodexTomlCase(null),
    preserveUserSection: await runCodexTomlCase(
      '# user comment\n[user_section]\nmy_setting = "preserved"\n',
    ),
    migrateLegacyMarker: await runCodexTomlCase(
      '[model]\nname = "o3"\n\n# AgentBridge:start\n[features]\nhooks = true\n# AgentBridge:end\n',
    ),
    userAlreadyHasFeaturesWithStaleBlock: await runCodexTomlCase(
      '[features]\nhooks = true\nweb_search = true\n\n# AgentBridge BEGIN\n[features]\nhooks = true\n# AgentBridge END\n',
    ),
    userAlreadyHasFeaturesNoBlock: await runCodexTomlCase('[features]\nhooks = false\n'),
  };

  // 3. 깨진 JSON 백업 파일 이름과 백업 바이트 보존
  const brokenJsonBackup = await withTempDir(async (home) => {
    await fsp.mkdir(join(home, '.codex'), { recursive: true });
    await fsp.writeFile(join(home, '.codex/hooks.json'), '{not valid json', 'utf8');
    const inst = core.createHookInstaller({
      execPath: '/unused/exec',
      helperPath: '/unused/agentbridge-memory.js',
      homeDir: home,
    });
    await inst.installCodexHooks();
    const files = await collectTreeBytes(home);
    return {
      backupKey: '.codex/hooks.json.broken.1765843200000.bak',
      backupBytes: files['.codex/hooks.json.broken.1765843200000.bak'],
    };
  });

  // 4. 구버전 잔재 정리 (남의 항목 보존 + 빈 껍데기 완전 삭제)
  const legacyCleanupKeepForeign = await withTempDir(async (root) => {
    const home = join(root, 'home');
    const cwd = join(root, 'project');
    await fsp.mkdir(join(cwd, '.codex'), { recursive: true });
    await fsp.writeFile(
      join(cwd, '.codex/hooks.json'),
      JSON.stringify({
        hooks: {
          UserPromptSubmit: [
            { hooks: [{ type: 'command', command: 'mine' }], _agentbridge_managed: true },
            { hooks: [{ type: 'command', command: 'theirs' }] },
          ],
          SessionStart: [
            { hooks: [{ type: 'command', command: 'mine2' }], _agentbridge_managed: true },
          ],
        },
      }),
      'utf8',
    );
    await fsp.writeFile(
      join(cwd, '.codex/config.toml'),
      '[user]\nkeep = 1\n\n# AgentBridge BEGIN\n[features]\nhooks = true\n# AgentBridge END\n',
      'utf8',
    );
    await fsp.mkdir(join(cwd, '.agents'), { recursive: true });
    await fsp.writeFile(
      join(cwd, '.agents/hooks.json'),
      JSON.stringify({
        'agentbridge-memory': { enabled: true },
        'someone-else': { enabled: true },
      }),
      'utf8',
    );
    await fsp.mkdir(join(home, '.agents'), { recursive: true });
    await fsp.writeFile(
      join(home, '.agents/hooks.json'),
      JSON.stringify({
        'agentbridge-memory': { enabled: true },
        'orca-status': { enabled: true },
      }),
      'utf8',
    );

    const inst = core.createHookInstaller({
      execPath: '/unused/exec',
      helperPath: '/unused/agentbridge-memory.js',
      homeDir: home,
    });
    await inst.cleanupLegacyHooks(cwd);
    return collectTreeBytes(root);
  });

  const legacyCleanupEmptyShells = await withTempDir(async (root) => {
    const home = join(root, 'home');
    const cwd = join(root, 'project');
    await fsp.mkdir(join(cwd, '.codex'), { recursive: true });
    await fsp.writeFile(
      join(cwd, '.codex/hooks.json'),
      JSON.stringify({
        hooks: {
          Stop: [{ hooks: [{ type: 'command', command: 'mine' }], _agentbridge_managed: true }],
        },
      }),
      'utf8',
    );
    await fsp.writeFile(
      join(cwd, '.codex/config.toml'),
      '# AgentBridge BEGIN\n[features]\nhooks = true\n# AgentBridge END\n',
      'utf8',
    );
    await fsp.mkdir(join(cwd, '.agents'), { recursive: true });
    await fsp.writeFile(
      join(cwd, '.agents/hooks.json'),
      JSON.stringify({ 'agentbridge-memory': { enabled: true } }),
      'utf8',
    );

    const inst = core.createHookInstaller({
      execPath: '/unused/exec',
      helperPath: '/unused/agentbridge-memory.js',
      homeDir: home,
    });
    await inst.cleanupLegacyHooks(cwd);
    return {
      remainingProjectEntries: await fsp.readdir(cwd),
      files: await collectTreeBytes(root),
    };
  });

  return {
    fixedNowMs: FIXED_NOW_MS,
    trustFresh,
    trustPreserved,
    codexConfigToml,
    brokenJsonBackup,
    legacyCleanupKeepForeign,
    legacyCleanupEmptyShells,
  };
}

async function buildSpecBlocksIfPresent() {
  const candidates = [
    process.env.AGENTBRIDGE_SPEC_DIR,
    join(repoRoot, 'docs/spec'),
    '/Users/imhyeongtaeg/Developer/01_AgentBridge/docs/spec',
  ].filter(Boolean);

  const specDir = candidates.find(
    (d) => existsSync(join(d, '04_skills.md')) && existsSync(join(d, '05_agent_instructions.md')),
  );
  if (!specDir) return null;

  const spec04 = await fsp.readFile(join(specDir, '04_skills.md'), 'utf8');
  const blocks04 = [...spec04.matchAll(/```markdown\n([\s\S]*?\n)```/g)].map((m) => m[1]);
  if (blocks04.length !== 3) {
    throw new Error(`04_skills.md expected 3 markdown blocks, got ${blocks04.length}`);
  }

  const spec05 = await fsp.readFile(join(specDir, '05_agent_instructions.md'), 'utf8');
  const mdBlocks05 = [...spec05.matchAll(/```markdown\n([\s\S]*?\n)```/g)].map((m) => m[1]);
  // 1.3 메인 전문(index 0), 1.4 서브 전문(index 1)
  const plainBlocks05 = [...spec05.matchAll(/```\n(- The memory index[\s\S]*?)\n```/g)].map(
    (m) => m[1],
  );
  if (mdBlocks05.length < 2 || plainBlocks05.length !== 3) {
    throw new Error(
      `05_agent_instructions.md blocks mismatch: md=${mdBlocks05.length}, plain=${plainBlocks05.length}`,
    );
  }

  return {
    skills: {
      cli: blocks04[0],
      orchestration: blocks04[1],
      cleanup: blocks04[2],
    },
    instructions: {
      mainBoth: mdBlocks05[0],
      subBoth: mdBlocks05[1],
      bulletBoth: plainBlocks05[0],
      bulletGlobalOnly: plainBlocks05[1],
      bulletProjectOnly: plainBlocks05[2],
    },
  };
}

await fsp.mkdir(outDir, { recursive: true });

const pure = buildPureGolden();
await fsp.writeFile(join(outDir, 'pure.json'), JSON.stringify(pure, null, 2) + '\n', 'utf8');

const fsEffects = await buildFsEffectsGolden();
await fsp.writeFile(
  join(outDir, 'fs_effects.json'),
  JSON.stringify(fsEffects, null, 2) + '\n',
  'utf8',
);

const specBlocks = await buildSpecBlocksIfPresent();
if (specBlocks) {
  await fsp.writeFile(
    join(outDir, 'spec_blocks.json'),
    JSON.stringify(specBlocks, null, 2) + '\n',
    'utf8',
  );
}

const readme = `# install golden

생성 스크립트: \`node scripts/golden/install.mjs\`

- 고정 시각: \`1765843200000\` (\`2025-12-16T00:00:00.000Z\`, Node 내장 fake timer로 \`Date\` 전체 고정)
- 고정 경로: \`/fixed/home\`, \`/fixed/trees/*\` 등 존재하지 않는 합성 절대 경로
- 가린 칸: 없음 (원자 쓰기 임시 파일 \`<파일>.<pid>.<ms>.tmp\`는 rename 뒤 남지 않는다)
- 파일 구성:
  - \`pure.json\`: TS \`filterLaunchArgs\`, \`buildAgentBridgeInstructions\`(메인·서브 × 목차 4조합 × 경로 2종), \`renderOrchestrationSkillMarkdown\`, \`renderCleanupSkillMarkdown\` 순수 출력
  - \`fs_effects.json\`: TS \`trustWorkspace\`, \`trustFolder\`, \`installCodexHooks\`(\`config.toml\` 5경우와 깨진 JSON 백업), \`cleanupLegacyHooks\`(남의 항목 보존과 빈 껍데기 삭제)가 디스크에 남긴 실제 파일 바이트
  - \`spec_blocks.json\`: \`docs/spec/04_skills.md\`와 \`docs/spec/05_agent_instructions.md\`에서 추출한 원문 코드 블록
- spec/03·04 변경으로 TS 0.12.2와 의도적으로 달라진 자리(이 항목들은 \`spec_blocks.json\` 및 명세 시험으로 대조):
  - 훅 커맨드: Electron + \`agentbridge-memory.js\` 대신 단일 바이너리 \`if [ -x <CLI> ]; then <CLI> hook --agent <h> --event <e>; fi\`(spec/03 10.1절)
  - \`agentbridge-cli\` 스킬: 단일 바이너리 \`<run>\` 및 \`monitor\` 명령·절 추가(spec/04 2절)
  - codex 허용 규칙: \`~/.codex/rules/agentbridge.rules\` 추가(spec/03 12.2절)
  - \`uninstall\`: claude \`permissions.allow\`, codex \`config.toml\` 마커 블록, codex 규칙 파일까지 제거(spec/03 12.2절)
`;
await fsp.writeFile(join(outDir, 'README.md'), readme, 'utf8');

mock.timers.reset();
console.log('generated golden files in', outDir);
