// 전역 스킬 설치 (0.5.0 3단계 W4, B-5).
//
// 규칙은 하나다. 사용자의 전역 설정 폴더에 설치하고, 사용자의 프로젝트 폴더에는 쓰지 않는다.
// 훅과 같은 자리, 같은 규칙이다(A-3). 커밋할지 말지를 사용자가 정해야 하는 파일을 우리가
// 만들어 두는 것은 남의 diff를 더럽히는 일이다.
//
// 자리가 셋인 것은 실측 결과다(research 06 §3). codex는 `~/.agents/skills/`와
// `$CODEX_HOME/skills/` 둘 다 싣지만 agy는 `~/.agents/skills/`를 아예 안 읽고
// `~/.gemini/config/skills/`만 싣는다. agy의 `~/.gemini/antigravity-cli/skills/`는 조회
// 목록에는 뜨는데 모델 프롬프트에는 안 실리므로 쓰지 않는다.
//
// 설치 시점은 훅과 같다 — 그 하니스의 세션을 처음 열 때 그 하니스에만. 익스텐션이 켜질 때
// 셋에 한꺼번에 깔지 않는다.

import { promises as fsp } from 'fs';
import { homedir } from 'os';
import { dirname, join } from 'path';
import type { CliKind } from './shared/cli';
import type { Logger } from './interfaces';
import { noopLogger } from './interfaces';
import { LEGACY_SKILL_DIR_NAME, SKILL_DIR_NAME, renderSkillMarkdown } from './skillTemplate';
import { CLEANUP_SKILL_DIR_NAME, renderCleanupSkillMarkdown } from './cleanupSkillTemplate';
import {
  ORCHESTRATION_SKILL_DIR_NAME,
  renderOrchestrationSkillMarkdown,
} from './orchestrationSkillTemplate';

// 하니스별 스킬 루트 — 실측으로 확정한 자리(research 06 §3).
const SKILL_ROOTS: Record<CliKind, string[]> = {
  claude: ['.claude', 'skills'],
  codex: ['.agents', 'skills'],
  agy: ['.gemini', 'config', 'skills'],
};

// 그 하니스의 스킬 폴더들이 놓이는 자리.
export function skillsRootPath(agent: CliKind, homeDir?: string): string {
  return join(homeDir ?? homedir(), ...SKILL_ROOTS[agent]);
}

// status와 uninstall(W7)이 같은 지식을 쓴다 — 어디에 무엇이 깔렸는지 아는 자리와 걷어내는
// 자리가 갈리면 둘 중 하나가 먼저 틀린다.
export function skillFilePath(
  agent: CliKind,
  homeDir?: string,
  dirName: string = SKILL_DIR_NAME,
): string {
  return join(skillsRootPath(agent, homeDir), dirName, 'SKILL.md');
}

// 옛 `agentbridge` 스킬 폴더를 걷는다(0.10.0 spec/04 §1). 설치와 uninstall이 함께 쓴다.
// `agentbridge`는 남도 쓸 수 있는 이름이라 SKILL.md에 우리 버전 표지가 있을 때만 그 파일을
// 지운다. 폴더는 비었을 때만 사라진다 — 남의 파일이 있으면 rmdir이 실패하고 그대로 남는다.
// 지운 SKILL.md의 경로를 돌려주고, 지운 것이 없으면 null이다.
//
// 링크는 따라가지 않는다. `agentbridge`가 실제 폴더이고 그 SKILL.md가 보통 파일일 때만 손댄다.
// 폴더가 `agentbridge-cli`를 가리키는 링크면 따라가서 방금 깐 스킬을 지우게 되고, 스킬 루트 밖을
// 가리키는 링크면 거기의 파일을 지우게 된다.
export async function removeLegacySkill(skillsRoot: string): Promise<string | null> {
  const dir = join(skillsRoot, LEGACY_SKILL_DIR_NAME);
  const file = join(dir, 'SKILL.md');
  try {
    if (!(await fsp.lstat(dir)).isDirectory()) return null;
    if (!(await fsp.lstat(file)).isFile()) return null;
    if (!(await fsp.readFile(file, 'utf8')).includes('@agentbridge-skill-version')) return null;
    await fsp.unlink(file);
  } catch {
    return null; // 없거나 지울 수 없다
  }
  try {
    await fsp.rmdir(dir);
  } catch {
    /* 비어 있지 않다 */
  }
  return file;
}

export type SkillInstallerOptions = {
  // 스킬 본문에 박히는 런타임 절대경로. 훅과 같은 값이다(설치 시점의 process.execPath).
  execPath: string;
  // 설치된 agentbridge.js의 canonical 경로.
  cliPath: string;
  homeDir?: string;
  logger?: Logger;
};

export interface SkillInstaller {
  install(agent: CliKind): Promise<string>;
}

export function createSkillInstaller(opts: SkillInstallerOptions): SkillInstaller {
  const log = opts.logger ?? noopLogger;
  const home = opts.homeDir ?? homedir();

  // 스킬 하나를 쓴다. 내용이 같으면 안 쓴다 — 경로가 바뀌면 내용도 바뀌므로 버전 마커만 보는 것보다
  // 넓게 잡는다.
  async function installOne(
    agent: CliKind,
    dirName: string,
    render: (o: { execPath: string; cliPath: string }) => string,
  ): Promise<string> {
    const file = skillFilePath(agent, home, dirName);
    const content = render({ execPath: opts.execPath, cliPath: opts.cliPath });
    let existing: string | null = null;
    try {
      existing = await fsp.readFile(file, 'utf8');
    } catch {
      /* 미설치 */
    }
    if (existing === content) return file;

    const tmp = `${file}.${process.pid}.${Date.now()}.tmp`;
    await fsp.mkdir(dirname(file), { recursive: true });
    await fsp.writeFile(tmp, content, 'utf8');
    await fsp.rename(tmp, file);
    log.log(`skillInstaller: ${agent} 스킬 → ${file} (${existing ? '갱신' : '설치'})`);
    return file;
  }

  return {
    // 스킬 셋을 같은 하니스 자리에 깐다(0.10.0 spec/04 §1). 가리킴을 받는 쪽부터다 —
    // agentbridge-cli 본문이 오케스트레이션 스킬을 가리키므로 agentbridge-cli를 마지막에 깔아,
    // 어느 단계에서 실패해도 agentbridge-cli가 없는 스킬을 가리키는 상태가 생기지 않게 한다.
    // 옛 `agentbridge` 폴더는 셋이 다 깔린 뒤에 걷는다. 그 전에 실패하면 옛 스킬이 남아 동작한다.
    // 돌려주는 값은 agentbridge-cli 스킬의 경로다.
    async install(agent: CliKind): Promise<string> {
      await installOne(agent, ORCHESTRATION_SKILL_DIR_NAME, renderOrchestrationSkillMarkdown);
      await installOne(agent, CLEANUP_SKILL_DIR_NAME, renderCleanupSkillMarkdown);
      const file = await installOne(agent, SKILL_DIR_NAME, renderSkillMarkdown);
      const legacy = await removeLegacySkill(skillsRootPath(agent, home));
      if (legacy) log.log(`skillInstaller: ${agent} 옛 스킬을 걷음 → ${legacy}`);
      return file;
    },
  };
}
