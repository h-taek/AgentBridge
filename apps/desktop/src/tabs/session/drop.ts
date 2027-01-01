// 세션 · 터미널 탭에 경로를 넣을 때의 표기(spec/02 6.3절 '파일 끌어 놓기'). 끌어 놓기의 판정과 표시는 shell/fileDrop.ts다.
//   - 세션 탭: 익스텐션과 함께 쓰는 @ergane/ui/mention `insertion`이 정한다. 그림은 opencode·hermes·codex에서 붙여넣기, 그 밖은
//     `@경로`(세션 작업 폴더 안이면 상대 경로). Finder 파일은 core
//     `attachment.import`가 첨부 저장소로 복사한 경로를 넣는다. 폴더는 복사하지 않고 그 경로를 넣는다.
//   - 터미널 탭: VS Code 터미널처럼 셸 인용한 경로를 그대로 넣는다.
import { path as paths, type Os } from '@ergane/ui/platform';

type ShellSyntax = 'posix' | 'powershell' | 'cmd';

export function shellSyntax(os: Os, executable?: string | null): ShellSyntax {
  if (os !== 'windows') return 'posix';
  const name = executable ? paths.name(executable.replaceAll('\\', '/')).toLowerCase().replace(/\.exe$/, '') : '';
  if (name === 'cmd') return 'cmd';
  return name === 'bash' || name === 'sh' ? 'posix' : 'powershell';
}

/** 셸에 넣을 경로. 특수 문자가 있으면 작은따옴표로 감싼다. */
export function shellQuote(p: string, shell: ShellSyntax = 'posix'): string {
  if (shell === 'powershell') return `'${paths.show(p, 'windows').replace(/['‘’]/g, '$&$&')}'`;
  if (shell === 'cmd') return `"${paths.show(p, 'windows')}"`;
  return /^[\w@%+=:,./-]+$/.test(p) ? p : `'${p.replace(/'/g, `'\\''`)}'`;
}
