import { strict as assert } from 'assert';
import { promises as fsp } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  readStatus,
  uninstallGlobal,
  inspectGlobalHooks,
  removeGlobalHooks,
  createSkillInstaller,
  skillFilePath,
  SKILL_DIR_NAME,
  LEGACY_SKILL_DIR_NAME,
  CLEANUP_SKILL_DIR_NAME,
  ORCHESTRATION_SKILL_DIR_NAME,
} from '@agentbridge/core';

// status와 uninstall (0.5.0 3단계 W7, B-5).
// 조회와 제거가 같은 지식을 쓴다. 남의 설정 키는 보존해야 한다 — 대상 여섯 중 절반이
// 남의 파일 안의 키 하나다.
describe('status·uninstall — 전역 설치 조회와 제거 (0.5.0 W7)', () => {
  let tmp: string;
  let home: string;
  let storageRoot: string;
  let wsDir: string;

  beforeEach(async () => {
    tmp = await fsp.mkdtemp(join(tmpdir(), 'ab-status-'));
    home = join(tmp, 'home');
    storageRoot = join(tmp, 'storage');
    wsDir = join(storageRoot, 'workspaces', 'ws-1');
    await fsp.mkdir(wsDir, { recursive: true });
  });

  afterEach(async () => {
    if (tmp) await fsp.rm(tmp, { recursive: true, force: true });
  });

  // 사용자 항목이 섞인 전역 설정 — 우리 것만 골라내는지 보려면 남의 것이 있어야 한다.
  async function seedHooks(): Promise<void> {
    await fsp.mkdir(join(home, '.claude'), { recursive: true });
    await fsp.writeFile(
      join(home, '.claude', 'settings.json'),
      JSON.stringify({
        model: 'opus',
        hooks: {
          UserPromptSubmit: [
            { hooks: [{ type: 'command', command: 'echo 사용자 훅' }] },
            { hooks: [{ type: 'command', command: "sh -c '/x/agentbridge-memory.js inject'" }] },
          ],
          Stop: [{ hooks: [{ type: 'command', command: '/x/agentbridge-memory.js inject' }] }],
        },
      }),
    );
    await fsp.mkdir(join(home, '.codex'), { recursive: true });
    await fsp.writeFile(
      join(home, '.codex', 'hooks.json'),
      JSON.stringify({
        hooks: {
          SessionStart: [
            { hooks: [{ type: 'command', command: 'echo 사용자 훅' }] },
            { hooks: [{ type: 'command', command: 'ours' }], _agentbridge_managed: true },
          ],
        },
      }),
    );
    await fsp.mkdir(join(home, '.gemini', 'config'), { recursive: true });
    await fsp.writeFile(
      join(home, '.gemini', 'config', 'hooks.json'),
      JSON.stringify({
        'user-group': { enabled: true },
        'agentbridge-memory': { enabled: true, _agentbridge_managed: true },
      }),
    );
  }

  async function seedSkills(): Promise<void> {
    const inst = createSkillInstaller({
      execPath: '/x/node',
      cliPath: join(storageRoot, 'bin', 'agentbridge.js'),
      homeDir: home,
    });
    for (const agent of ['claude', 'codex', 'agy'] as const) await inst.install(agent);
  }

  it('status — 미설치와 정상을 구분한다', async () => {
    const before = await readStatus(storageRoot, wsDir, { homeDir: home });
    assert.match(before, /안 깔림/);

    await seedHooks();
    await seedSkills();
    const after = await readStatus(storageRoot, wsDir, { homeDir: home });
    assert.doesNotMatch(after, /안 깔림/);
    assert.match(after, /깔림 \d+\.\d+\.\d+/); // 스킬 버전 — 값이 아니라 읽히는지를 본다
  });

  // 0.10.0 spec/04 §1 — status는 agentbridge-cli 스킬을 본다.
  it('status — agentbridge-cli 스킬의 경로를 보인다', async () => {
    await seedSkills();
    const out = await readStatus(storageRoot, wsDir, { homeDir: home });
    for (const root of [
      join(home, '.claude', 'skills'),
      join(home, '.agents', 'skills'),
      join(home, '.gemini', 'config', 'skills'),
    ]) {
      assert.ok(out.includes(`${join(root, 'agentbridge-cli', 'SKILL.md')}  깔림 `), out);
    }
  });

  it('status — 설치된 CLI가 없으면 없다고 말한다', async () => {
    const out = await readStatus(storageRoot, wsDir, { homeDir: home });
    assert.match(out, /agentbridge\.js {2}없음/);
  });

  it('status — 호스트가 안 답하면 그 사실을 말하고 시한 안에 끝난다', async () => {
    const sessionDir = join(wsDir, 'sessions', 'sid-1');
    await fsp.mkdir(sessionDir, { recursive: true });
    const started = Date.now();
    const out = await readStatus(storageRoot, wsDir, { homeDir: home, sessionDir, timeoutMs: 150 });
    assert.match(out, /응답 없음/);
    assert.ok(Date.now() - started < 5000, '시한 안에 끝나야 한다');
  });

  it('uninstall — 우리 것만 걷어내고 남의 키는 보존한다', async () => {
    await seedHooks();
    await seedSkills();

    const out = await uninstallGlobal(home);
    assert.match(out, /걷어냈다/);

    const claude = JSON.parse(await fsp.readFile(join(home, '.claude', 'settings.json'), 'utf8'));
    assert.equal(claude.model, 'opus', '남의 설정 키는 그대로');
    assert.equal(claude.hooks.UserPromptSubmit.length, 1, '사용자 훅 하나만 남는다');
    assert.equal(claude.hooks.Stop, undefined, '우리 것뿐이던 이벤트는 사라진다');

    const codex = JSON.parse(await fsp.readFile(join(home, '.codex', 'hooks.json'), 'utf8'));
    assert.equal(codex.hooks.SessionStart.length, 1);

    const agy = JSON.parse(await fsp.readFile(join(home, '.gemini', 'config', 'hooks.json'), 'utf8'));
    assert.ok(agy['user-group'], '남의 그룹은 그대로');
    assert.equal(agy['agentbridge-memory'], undefined);

    for (const agent of ['claude', 'codex', 'agy'] as const) {
      await assert.rejects(fsp.access(skillFilePath(agent, home)));
    }
  });

  it('uninstall이 정리 스킬도 걷어낸다', async () => {
    await seedSkills();
    for (const agent of ['claude', 'codex', 'agy'] as const) {
      await fsp.access(skillFilePath(agent, home, CLEANUP_SKILL_DIR_NAME));
    }

    await uninstallGlobal(home);

    for (const agent of ['claude', 'codex', 'agy'] as const) {
      const file = skillFilePath(agent, home, CLEANUP_SKILL_DIR_NAME);
      await assert.rejects(fsp.access(file));
      await assert.rejects(fsp.access(join(file, '..')), '비게 된 폴더도 없다');
    }
  });

  it('남의 파일이 든 정리 스킬 폴더는 남긴다', async () => {
    await seedSkills();
    const claudeDir = join(skillFilePath('claude', home, CLEANUP_SKILL_DIR_NAME), '..');
    await fsp.writeFile(join(claudeDir, 'other.txt'), '남의 것');

    await uninstallGlobal(home);

    await assert.rejects(fsp.access(skillFilePath('claude', home, CLEANUP_SKILL_DIR_NAME)));
    await fsp.access(join(claudeDir, 'other.txt'));
    // 남의 파일이 없는 하니스는 폴더까지 사라진다.
    await assert.rejects(fsp.access(join(skillFilePath('codex', home, CLEANUP_SKILL_DIR_NAME), '..')));
  });

  // 0.10.0 spec/04 §1 — 새 세 이름을 걷고, 옛 이름은 우리 표지가 있을 때만 걷는다.
  describe('스킬 셋과 옛 agentbridge 스킬 (0.10.0 spec/04 §1)', () => {
    const AGENTS = ['claude', 'codex', 'agy'] as const;
    const NEW_DIRS = [SKILL_DIR_NAME, ORCHESTRATION_SKILL_DIR_NAME, CLEANUP_SKILL_DIR_NAME];

    // seedSkills()의 install이 옛 폴더를 걷으므로 옛 파일은 그 뒤에 둔다.
    async function seedLegacy(agent: (typeof AGENTS)[number], body: string): Promise<string> {
      const file = skillFilePath(agent, home, LEGACY_SKILL_DIR_NAME);
      await fsp.mkdir(join(file, '..'), { recursive: true });
      await fsp.writeFile(file, body, 'utf8');
      return file;
    }

    it('uninstall이 새 셋과 표지 있는 옛 스킬을 걷어낸다', async () => {
      await seedSkills();
      const legacy: string[] = [];
      for (const agent of AGENTS) {
        legacy.push(await seedLegacy(agent, '# AgentBridge\n\n<!-- @agentbridge-skill-version 0.6.4 -->\n'));
      }
      for (const file of legacy) await fsp.access(file);
      for (const agent of AGENTS) {
        for (const dir of NEW_DIRS) await fsp.access(skillFilePath(agent, home, dir));
      }

      const out = await uninstallGlobal(home);

      for (const agent of AGENTS) {
        for (const dir of NEW_DIRS) {
          const file = skillFilePath(agent, home, dir);
          await assert.rejects(fsp.access(file), `${agent} ${dir}`);
          await assert.rejects(fsp.access(join(file, '..')), '비게 된 폴더도 없다');
        }
      }
      for (const file of legacy) {
        await assert.rejects(fsp.access(file));
        await assert.rejects(fsp.access(join(file, '..')), '비게 된 옛 폴더도 없다');
        assert.ok(out.includes(`- ${file}`), '걷어낸 목록에 옛 경로가 있다');
      }
      assert.match(out, /전역에서 12개를 걷어냈다\./); // 하니스 셋 × (새 셋 + 옛 하나)
    });

    it('표지 없는 옛 agentbridge/SKILL.md는 바이트 그대로 남긴다', async () => {
      await seedSkills();
      const body = '---\nname: agentbridge\n---\n\n남이 만든 같은 이름의 스킬\n';
      const file = await seedLegacy('claude', body);
      const before = await fsp.readFile(file);

      const out = await uninstallGlobal(home);

      assert.ok((await fsp.readFile(file)).equals(before));
      assert.ok(!out.includes(file), '걷어낸 목록에 없다');
      // 우리 것은 걷혔다.
      await assert.rejects(fsp.access(skillFilePath('claude', home)));
    });

    // 옛 폴더 걷기는 링크를 따라가지 않는다(설치와 같은 removeLegacySkill).
    it('옛 폴더가 스킬 루트 밖을 가리키는 링크면 그 폴더의 파일을 지우지 않는다', async () => {
      await seedSkills();
      const outside = join(tmp, 'elsewhere');
      await fsp.mkdir(outside, { recursive: true });
      const body = '# AgentBridge\n\n<!-- @agentbridge-skill-version 0.6.4 -->\n';
      await fsp.writeFile(join(outside, 'SKILL.md'), body, 'utf8');
      const link = join(skillFilePath('claude', home, LEGACY_SKILL_DIR_NAME), '..');
      await fsp.symlink(outside, link, 'dir');

      const out = await uninstallGlobal(home);

      assert.equal(await fsp.readFile(join(outside, 'SKILL.md'), 'utf8'), body);
      assert.ok((await fsp.lstat(link)).isSymbolicLink(), '링크는 그대로다');
      assert.ok(!out.includes(join(link, 'SKILL.md')), '걷어낸 목록에 없다');
      // 우리 것은 걷혔다.
      await assert.rejects(fsp.access(skillFilePath('claude', home)));
    });

    it('옛 SKILL.md가 링크면 링크도 가리키는 파일도 그대로 둔다', async () => {
      await seedSkills();
      const body = '# AgentBridge\n\n<!-- @agentbridge-skill-version 0.6.4 -->\n';
      const target = join(tmp, 'elsewhere.md');
      await fsp.writeFile(target, body, 'utf8');
      const file = skillFilePath('codex', home, LEGACY_SKILL_DIR_NAME);
      await fsp.mkdir(join(file, '..'), { recursive: true });
      await fsp.symlink(target, file, 'file');

      const out = await uninstallGlobal(home);

      assert.ok((await fsp.lstat(file)).isSymbolicLink(), '링크는 그대로다');
      assert.equal(await fsp.readFile(target, 'utf8'), body);
      assert.ok(!out.includes(file), '걷어낸 목록에 없다');
    });

    it('옛 스킬만 남은 상태에서도 걷어낸다', async () => {
      const file = await seedLegacy('agy', '<!-- @agentbridge-skill-version 0.6.4 -->\n');
      const out = await uninstallGlobal(home);
      assert.match(out, /걷어냈다/);
      await assert.rejects(fsp.access(file));
      assert.match(await uninstallGlobal(home), /걷어낼 것이 없다/);
    });
  });

  it('uninstall — 두 번 불러도 같은 결과다', async () => {
    await seedHooks();
    await seedSkills();
    await uninstallGlobal(home);
    const second = await uninstallGlobal(home);
    assert.match(second, /걷어낼 것이 없다/);
  });

  it('uninstall — 저장소는 건드리지 않는다', async () => {
    await seedSkills();
    await fsp.writeFile(join(wsDir, 'turns.jsonl'), '{}\n');
    await uninstallGlobal(home);
    await fsp.access(join(wsDir, 'turns.jsonl'));
  });

  it('조회와 제거가 같은 지식을 쓴다', async () => {
    await seedHooks();
    assert.deepEqual(
      (await inspectGlobalHooks(home)).map((h) => h.installed),
      [true, true, true],
    );
    await removeGlobalHooks(home);
    assert.deepEqual(
      (await inspectGlobalHooks(home)).map((h) => h.installed),
      [false, false, false],
    );
  });
});
