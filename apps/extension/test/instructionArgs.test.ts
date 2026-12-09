// 0.11.0 spec/02 §3 — AgentBridge 지시문은 띄울 때 실행 인자로 들어간다.
// claude는 파일, codex는 `-c developer_instructions=<TOML 문자열>`, agy는 `--add-dir` 폴더의 GEMINI.md.
import { strict as assert } from 'assert';
import { promises as fsp, realpathSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { parse as parseToml } from 'smol-toml';
import {
  createCliAdapters,
  getGlobalDir,
  addMemoryFile,
  ensureDefaultProfile,
  resolveProjectProfileId,
  profileIndexPath,
  projectsRoot,
} from '@agentbridge/core';

describe('AgentBridge 지시문 실행 인자 (0.11.0 spec/02 §3)', () => {
  let tmp: string;
  let storageRoot: string;
  let globalDir: string;
  let projDir: string;

  const envProbe = {
    probe: () => ({ available: true, resolvedPath: undefined }),
    getShellEnv: () => ({}),
  } as never;

  beforeEach(async () => {
    tmp = realpathSync(await fsp.mkdtemp(join(tmpdir(), 'ab-instr-')));
    storageRoot = join(tmp, 'storage');
    globalDir = getGlobalDir(storageRoot);
    projDir = join(tmp, 'repo');
    await fsp.mkdir(projDir, { recursive: true });
    const wsDir = join(storageRoot, 'workspaces', 'ws');
    await fsp.mkdir(wsDir, { recursive: true });
    await fsp.writeFile(join(wsDir, 'workspace.json'), JSON.stringify({ workspacePath: projDir, sessions: [] }));
    await ensureDefaultProfile(globalDir);
  });

  afterEach(async () => {
    if (tmp) await fsp.rm(tmp, { recursive: true, force: true });
  });

  function adapters() {
    return createCliAdapters({
      envProbe,
      workspaceDir: (id) => join(storageRoot, 'workspaces', id),
      storageRoot,
      cliPath: join(storageRoot, 'bin', 'agentbridge.js'),
      homeDir: tmp,
    });
  }

  async function claudeText(extras: { parentSessionId?: string } = {}): Promise<string> {
    const opts = await adapters().claude.buildSpawnOptions(projDir, 'ws', undefined, extras);
    const i = opts.args.indexOf('--append-system-prompt-file');
    assert.ok(i >= 0, opts.args.join(' '));
    return fsp.readFile(opts.args[i + 1]!, 'utf8');
  }

  async function addProjectMemory(): Promise<string> {
    const profileId = await resolveProjectProfileId(projDir);
    const side = { scope: 'project' as const, profileId };
    await addMemoryFile(globalDir, side, { name: 'p1', description: 'p1 설명', type: 'project', body: 'b' }, [side]);
    return profileId;
  }

  it('codex 인자를 TOML로 읽으면 claude에 넣은 지시문과 글자 그대로 같다 — 따옴표·역슬래시·줄바꿈', async () => {
    const G = { scope: 'global' as const, profileId: 'default' };
    await addMemoryFile(globalDir, G, {
      name: 'quoting', description: 'say "hi" with C:\\path', type: 'feedback', body: 'b',
    }, [G]);
    const codex = await adapters().codex.buildSpawnOptions(projDir, 'ws');
    const value = codex.args.find((a) => a.startsWith('developer_instructions='));
    assert.ok(value, codex.args.join(' '));
    const parsed = parseToml(value)['developer_instructions'] as string;
    const expected = await claudeText();
    assert.match(expected, /say "hi" with C:\\path/);
    assert.equal(parsed, expected);
  });

  it('agy GEMINI.md는 두 목차를 실제 파일의 절대 경로로 끌어온다', async () => {
    const projectId = await addProjectMemory();
    const opts = await adapters().agy.buildSpawnOptions(projDir, 'ws');
    const dir = opts.args[opts.args.lastIndexOf('--add-dir') + 1]!;
    const gemini = await fsp.readFile(join(dir, 'GEMINI.md'), 'utf8');
    const refs = [...gemini.matchAll(/^@\[[^\]]+\]\((.+)\)$/gm)].map((m) => m[1]);
    assert.deepEqual(refs, [
      profileIndexPath(globalDir, 'default', 'global'),
      profileIndexPath(globalDir, projectId, 'project'),
    ]);
    assert.match(await fsp.readFile(refs[1]!, 'utf8'), /^- p1 — p1 설명$/m);
  });

  it('서브 지시문에는 쓰기 지침과 쓰기 명령이 없고 읽기 명령은 있다', async () => {
    const sub = await claudeText({ parentSessionId: 'main-1' });
    assert.match(sub, /memory read <name>/);
    assert.match(sub, /do not save, change or delete memories/);
    assert.doesNotMatch(sub, /memory (add|update|delete)\b/);
    assert.doesNotMatch(sub, /### One memory/);
  });

  it('프로젝트 기억 폴더가 없으면 프로젝트 목차 절도 폴더도 만들지 않는다', async () => {
    const main = await claudeText();
    assert.match(main, /### Global memory index/);
    assert.doesNotMatch(main, /This project's memory index/);
    assert.equal(await fsp.stat(projectsRoot(globalDir)).catch(() => null), null);
  });
});
