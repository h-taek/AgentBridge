// 세션 · 터미널 탭에 경로를 넣을 때의 표기(spec/02 6.3절 '파일 끌어 놓기'). 끌어 놓기의 판정과 표시는 shell/fileDrop.ts다.
//   - 세션 탭: `@경로`(익스텐션 quoteMentionPath와 같은 표기 — 세션 작업 폴더 안이면 상대 경로). Finder 파일은 core
//     `attachment.import`가 첨부 저장소로 복사한 경로를 넣는다. 폴더는 복사하지 않고 그 경로를 넣는다.
//   - 터미널 탭: VS Code 터미널처럼 셸 인용한 경로를 그대로 넣는다.

/** @ 멘션 표기 — 공백이 있는 경로만 큰따옴표로 감싼다(익스텐션 quoteMentionPath와 같다). */
export function mentionPath(p: string): string {
  return /\s/.test(p) ? `"${p.replace(/"/g, '\\"')}"` : p;
}

/** 셸에 넣을 경로. 특수 문자가 있으면 작은따옴표로 감싼다. */
export function shellQuote(p: string): string {
  return /^[\w@%+=:,./-]+$/.test(p) ? p : `'${p.replace(/'/g, `'\\''`)}'`;
}

/** 세션 작업 폴더 안이면 상대 경로, 아니면 절대 경로. */
export function relativeTo(cwd: string | undefined, abs: string): string {
  if (!cwd) return abs;
  const base = cwd.replace(/\/+$/, '') + '/';
  return abs.startsWith(base) && abs.length > base.length ? abs.slice(base.length) : abs;
}
