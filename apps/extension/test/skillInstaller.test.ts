import { strict as assert } from 'assert';
import { promises as fsp } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import {
  createSkillInstaller,
  skillFilePath,
  skillsRootPath,
  removeLegacySkill,
  renderSkillMarkdown,
  SKILL_DIR_NAME,
  LEGACY_SKILL_DIR_NAME,
  CLEANUP_SKILL_DIR_NAME,
  renderCleanupSkillMarkdown,
  ORCHESTRATION_SKILL_DIR_NAME,
  renderOrchestrationSkillMarkdown,
} from '@agentbridge/core';

// 전역 스킬 설치 (0.5.0 3단계 W4) — 자리 셋은 실측으로 확정한 값이다(research 06 §3).
// 임시 홈에 대고 확인한다. 실제 홈의 전역 설정을 건드리지 않는다.
// 스킬 파일 경로에서 위로 n칸 올라간 폴더 — <루트>/<스킬>/SKILL.md의 <루트>를 얻는다.
function dirnameOf(p: string, n: number): string {
  let cur = p;
  for (let i = 0; i < n; i++) cur = join(cur, '..');
  return cur;
}

describe('skillInstaller — 전역 스킬 3종 (0.5.0 W4)', () => {
  let home: string;
  const execPath = '/Applications/Some IDE.app/Contents/MacOS/Electron';
  const cliPath = '/Users/x/agentbridge/bin/agentbridge.js';

  beforeEach(async () => {
    home = await fsp.mkdtemp(join(tmpdir(), 'ab-skill-'));
  });

  afterEach(async () => {
    if (home) await fsp.rm(home, { recursive: true, force: true });
  });

  function installer(logger?: { log: (m: string) => void; warn: (m: string) => void }) {
    return createSkillInstaller({ execPath, cliPath, homeDir: home, logger });
  }

  it('하니스별 자리가 실측과 같다', () => {
    assert.equal(skillFilePath('claude', home), join(home, '.claude', 'skills', 'agentbridge-cli', 'SKILL.md'));
    assert.equal(skillFilePath('codex', home), join(home, '.agents', 'skills', 'agentbridge-cli', 'SKILL.md'));
    assert.equal(skillFilePath('agy', home), join(home, '.gemini', 'config', 'skills', 'agentbridge-cli', 'SKILL.md'));
    assert.equal(skillsRootPath('claude', home), join(home, '.claude', 'skills'));
    assert.equal(skillsRootPath('codex', home), join(home, '.agents', 'skills'));
    assert.equal(skillsRootPath('agy', home), join(home, '.gemini', 'config', 'skills'));
  });

  it('세션 하나를 열면 그 하니스에만 깔린다', async () => {
    await installer().install('codex');
    await fsp.access(skillFilePath('codex', home));
    await assert.rejects(fsp.access(skillFilePath('claude', home)));
    await assert.rejects(fsp.access(skillFilePath('agy', home)));
  });

  it('본문에 런타임과 CLI 절대경로가 박히고 node로 시작하는 줄이 없다', async () => {
    const file = await installer().install('claude');
    const body = await fsp.readFile(file, 'utf8');
    assert.ok(body.includes(cliPath), 'CLI 절대경로가 있어야 한다');
    assert.ok(body.includes(execPath), '런타임 절대경로가 있어야 한다');
    for (const line of body.split('\n')) {
      assert.doesNotMatch(line.trim(), /^node\s/, `node로 시작하는 줄: ${line}`);
    }
  });

  it('사용자 명령인 uninstall은 싣지 않는다', () => {
    assert.doesNotMatch(renderSkillMarkdown({ execPath, cliPath }), /uninstall/);
  });

  it('내용이 같으면 다시 쓰지 않는다', async () => {
    const file = await installer().install('agy');
    const first = (await fsp.stat(file)).mtimeMs;
    await new Promise((r) => setTimeout(r, 20));
    await installer().install('agy');
    assert.equal((await fsp.stat(file)).mtimeMs, first);
  });

  it('경로가 바뀌면 다시 쓴다', async () => {
    const file = await installer().install('agy');
    await createSkillInstaller({
      execPath,
      cliPath: '/Users/x/moved/agentbridge.js',
      homeDir: home,
    }).install('agy');
    assert.match(await fsp.readFile(file, 'utf8'), /moved\/agentbridge\.js/);
  });

  it('공백이 든 경로는 셸에서 쓸 수 있게 감싼다', () => {
    const body = renderSkillMarkdown({ execPath, cliPath });
    assert.match(body, /'\/Applications\/Some IDE\.app\/Contents\/MacOS\/Electron'/);
  });

  // 장기 기억 정리 스킬(0.9.0 spec/04 §1) — agentbridge-cli 스킬과 같은 자리, 같은 시점에 깐다.
  describe('정리 스킬 (0.9.0 spec/04)', () => {
    it('정리 스킬을 같은 하니스 자리에 함께 깐다', async () => {
      for (const agent of ['claude', 'codex', 'agy'] as const) {
        await installer().install(agent);
        const file = skillFilePath(agent, home, CLEANUP_SKILL_DIR_NAME);
        assert.equal(
          file,
          join(dirnameOf(skillFilePath(agent, home), 2), CLEANUP_SKILL_DIR_NAME, 'SKILL.md'),
        );
        assert.equal(await fsp.readFile(file, 'utf8'), renderCleanupSkillMarkdown({ execPath, cliPath }));
      }
    });

    it('정리 스킬의 frontmatter', () => {
      const body = renderCleanupSkillMarkdown({ execPath, cliPath });
      assert.ok(body.startsWith('---\nname: agentbridge-memory-cleanup\n'), body.slice(0, 80));
      const front = body.slice(0, body.indexOf('\n---\n', 4));
      assert.match(front, /description:/);
      assert.ok(front.includes('기억 정리해'));
      assert.ok(front.includes('clean up memory'));
    });

    it('기억 폴더 경로를 박는다', () => {
      const body = renderCleanupSkillMarkdown({ execPath, cliPath });
      assert.ok(body.includes('The memory folder is `/Users/x/agentbridge/global`.'));
    });

    it('공백 든 경로도 그대로 넣는다', () => {
      const body = renderCleanupSkillMarkdown({ execPath, cliPath: '/Users/x y/agentbridge/bin/agentbridge.js' });
      assert.ok(body.includes('The memory folder is `/Users/x y/agentbridge/global`.'));
    });

    it('새 절차의 표지', () => {
      const body = renderCleanupSkillMarkdown({ execPath, cliPath });
      assert.ok(body.includes('### 2. Settle every proposal'));
      assert.ok(body.includes('workspaces.json'));
      assert.ok(body.includes('## Restore'));
      assert.ok(body.includes('기억 최신화해'));
    });

    it('기존 agentbridge-cli 스킬은 내용이 같으면 다시 쓰지 않는다', async () => {
      // 다른 스킬이 생기기 전 설치 상태 — agentbridge-cli 스킬만 있다.
      const file = skillFilePath('claude', home);
      await fsp.mkdir(join(file, '..'), { recursive: true });
      await fsp.writeFile(file, renderSkillMarkdown({ execPath, cliPath }), 'utf8');
      const before = (await fsp.stat(file)).mtimeMs;
      await new Promise((r) => setTimeout(r, 20));

      const returned = await installer().install('claude');
      assert.equal(returned, file, 'install은 agentbridge-cli 스킬의 경로를 돌려준다');
      assert.equal((await fsp.stat(file)).mtimeMs, before);
      await fsp.access(skillFilePath('claude', home, CLEANUP_SKILL_DIR_NAME));
    });
  });

  // 0.10.0 spec/04 §1 — 스킬은 셋이고, 가리킴을 받는 쪽부터 깔며, 옛 `agentbridge` 폴더를 걷는다.
  describe('스킬 셋과 옛 폴더 (0.10.0 spec/04 §1)', () => {
    const AGENTS = ['claude', 'codex', 'agy'] as const;
    const LEGACY_BODY = '---\nname: agentbridge\n---\n\n# AgentBridge\n\n<!-- @agentbridge-skill-version 0.6.4 -->\n';
    const FOREIGN_BODY = '---\nname: agentbridge\n---\n\n남이 만든 같은 이름의 스킬\n';

    function legacyFile(agent: (typeof AGENTS)[number]): string {
      return skillFilePath(agent, home, LEGACY_SKILL_DIR_NAME);
    }

    async function seedLegacy(agent: (typeof AGENTS)[number], body: string): Promise<string> {
      const file = legacyFile(agent);
      await fsp.mkdir(join(file, '..'), { recursive: true });
      await fsp.writeFile(file, body, 'utf8');
      return file;
    }

    it('이름 셋', () => {
      assert.equal(SKILL_DIR_NAME, 'agentbridge-cli');
      assert.equal(ORCHESTRATION_SKILL_DIR_NAME, 'agentbridge-orchestration');
      assert.equal(CLEANUP_SKILL_DIR_NAME, 'agentbridge-memory-cleanup');
      assert.equal(LEGACY_SKILL_DIR_NAME, 'agentbridge');
    });

    it('세 스킬을 같은 하니스 자리에 깐다', async () => {
      for (const agent of AGENTS) {
        const returned = await installer().install(agent);
        const root = skillsRootPath(agent, home);
        assert.equal(returned, join(root, 'agentbridge-cli', 'SKILL.md'), 'install은 agentbridge-cli 경로를 돌려준다');
        assert.equal(
          await fsp.readFile(join(root, 'agentbridge-cli', 'SKILL.md'), 'utf8'),
          renderSkillMarkdown({ execPath, cliPath }),
        );
        assert.equal(
          await fsp.readFile(join(root, 'agentbridge-orchestration', 'SKILL.md'), 'utf8'),
          renderOrchestrationSkillMarkdown(),
        );
        assert.equal(
          await fsp.readFile(join(root, 'agentbridge-memory-cleanup', 'SKILL.md'), 'utf8'),
          renderCleanupSkillMarkdown({ execPath, cliPath }),
        );
        assert.deepEqual((await fsp.readdir(root)).sort(), [
          'agentbridge-cli',
          'agentbridge-memory-cleanup',
          'agentbridge-orchestration',
        ]);
      }
    });

    it('옛 agentbridge 폴더를 걷는다', async () => {
      for (const agent of AGENTS) {
        const file = await seedLegacy(agent, LEGACY_BODY);
        await installer().install(agent);
        await assert.rejects(fsp.access(file), '표지 있는 옛 SKILL.md는 사라진다');
        await assert.rejects(fsp.access(join(file, '..')), '비게 된 옛 폴더도 사라진다');
        await fsp.access(skillFilePath(agent, home));
      }
    });

    it('옛 폴더에 남의 파일이 있으면 그 파일과 폴더는 남긴다', async () => {
      const file = await seedLegacy('claude', LEGACY_BODY);
      const other = join(file, '..', 'other.txt');
      await fsp.writeFile(other, '남의 것', 'utf8');

      await installer().install('claude');

      await assert.rejects(fsp.access(file), '우리 SKILL.md는 사라진다');
      assert.equal(await fsp.readFile(other, 'utf8'), '남의 것');
    });

    it('표지가 없는 옛 agentbridge/SKILL.md는 그대로 둔다', async () => {
      const file = await seedLegacy('claude', FOREIGN_BODY);
      await installer().install('claude');
      assert.equal(await fsp.readFile(file, 'utf8'), FOREIGN_BODY);
      await fsp.access(skillFilePath('claude', home));
    });

    it('removeLegacySkill — 지운 경로를 돌려주고, 지울 것이 없으면 null이다', async () => {
      const root = skillsRootPath('codex', home);
      assert.equal(await removeLegacySkill(root), null, '폴더가 없다');

      const foreign = await seedLegacy('codex', FOREIGN_BODY);
      assert.equal(await removeLegacySkill(root), null, '표지가 없다');
      assert.equal(await fsp.readFile(foreign, 'utf8'), FOREIGN_BODY);

      const ours = await seedLegacy('codex', LEGACY_BODY);
      assert.equal(await removeLegacySkill(root), ours);
      await assert.rejects(fsp.access(join(ours, '..')));
      assert.equal(await removeLegacySkill(root), null, '두 번째는 지울 것이 없다');
    });

    // 옛 폴더 걷기는 링크를 따라가지 않는다 — `agentbridge`가 실제 폴더이고 그 SKILL.md가 보통
    // 파일일 때만 손댄다. 링크를 따라가면 방금 깐 스킬이나 스킬 루트 밖의 파일을 지운다.
    describe('옛 폴더 걷기는 링크를 따라가지 않는다', () => {
      async function isSymlink(p: string): Promise<boolean> {
        return (await fsp.lstat(p)).isSymbolicLink();
      }

      it('옛 폴더가 agentbridge-cli를 가리키는 링크면 방금 깐 스킬이 남는다', async () => {
        const root = skillsRootPath('claude', home);
        await fsp.mkdir(root, { recursive: true });
        const link = join(root, LEGACY_SKILL_DIR_NAME);
        await fsp.symlink('agentbridge-cli', link, 'dir');

        // 세션을 열 때마다 설치가 돈다 — 두 번 돌려도 같다.
        for (let i = 0; i < 2; i++) {
          const file = await installer().install('claude');
          assert.equal(await fsp.readFile(file, 'utf8'), renderSkillMarkdown({ execPath, cliPath }));
          assert.ok(await isSymlink(link), '링크는 그대로다');
        }
        assert.equal(await removeLegacySkill(root), null);
        await fsp.access(skillFilePath('claude', home));
      });

      it('옛 폴더가 스킬 루트 밖을 가리키는 링크면 그 폴더의 파일을 지우지 않는다', async () => {
        const outside = join(home, 'elsewhere');
        await fsp.mkdir(outside, { recursive: true });
        await fsp.writeFile(join(outside, 'SKILL.md'), LEGACY_BODY, 'utf8');
        const root = skillsRootPath('codex', home);
        await fsp.mkdir(root, { recursive: true });
        const link = join(root, LEGACY_SKILL_DIR_NAME);
        await fsp.symlink(outside, link, 'dir');

        await installer().install('codex');

        assert.equal(await fsp.readFile(join(outside, 'SKILL.md'), 'utf8'), LEGACY_BODY);
        assert.ok(await isSymlink(link));
        assert.equal(await removeLegacySkill(root), null);
      });

      it('옛 SKILL.md가 링크면 링크도 가리키는 파일도 그대로 둔다', async () => {
        const target = join(home, 'elsewhere.md');
        await fsp.writeFile(target, LEGACY_BODY, 'utf8');
        const file = legacyFile('agy');
        await fsp.mkdir(join(file, '..'), { recursive: true });
        await fsp.symlink(target, file, 'file');

        await installer().install('agy');

        assert.ok(await isSymlink(file), '링크는 그대로다');
        assert.equal(await fsp.readFile(target, 'utf8'), LEGACY_BODY);
        assert.equal(await removeLegacySkill(skillsRootPath('agy', home)), null);
      });

      it('옛 SKILL.md 자리에 폴더가 있으면 손대지 않는다', async () => {
        const file = legacyFile('claude');
        await fsp.mkdir(file, { recursive: true });
        assert.equal(await removeLegacySkill(skillsRootPath('claude', home)), null);
        await fsp.access(file);
      });
    });

    // 설치가 어느 단계에서 실패해도 agentbridge-cli가 없는 스킬을 가리키는 상태는 생기지 않는다.
    describe('가리킴을 받는 쪽을 먼저 깐다', () => {
      const STEPS = [
        ORCHESTRATION_SKILL_DIR_NAME,
        CLEANUP_SKILL_DIR_NAME,
        SKILL_DIR_NAME,
      ];

      for (const [index, failing] of STEPS.entries()) {
        it(`${index + 1}단계(${failing})가 실패하면 agentbridge-cli는 생기지 않고 옛 스킬이 남는다`, async () => {
          const legacy = await seedLegacy('claude', LEGACY_BODY);
          const root = skillsRootPath('claude', home);
          // 그 스킬의 폴더 자리에 파일을 둬 mkdir이 실패하게 한다.
          const blocker = join(root, failing);
          await fsp.writeFile(blocker, '폴더 자리를 막는 파일', 'utf8');

          await assert.rejects(installer().install('claude'));

          // agentbridge-cli는 새로 생기지 않는다.
          await assert.rejects(fsp.access(skillFilePath('claude', home)));
          // 옛 스킬은 그대로다.
          assert.equal(await fsp.readFile(legacy, 'utf8'), LEGACY_BODY);
          // 앞 단계까지만 깔렸다.
          const installed = (await fsp.readdir(root)).sort();
          const expected = [LEGACY_SKILL_DIR_NAME, failing, ...STEPS.slice(0, index)].sort();
          assert.deepEqual(installed, expected, '뒤 단계의 폴더도, 쓰다 만 파일도 없다');
          assert.equal(await fsp.readFile(blocker, 'utf8'), '폴더 자리를 막는 파일');
        });
      }
    });
  });
});
