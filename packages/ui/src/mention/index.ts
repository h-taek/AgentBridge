// 세션 입력에 넣는 `@경로` 표기. 익스텐션 세션 탭(호스트)과 데스크톱 세션 탭이 함께 쓴다(spec/02 6.3절 '파일 끌어 놓기').

/**
 * 절대 경로 `abs`를 세션 입력의 `@경로`로 만든다. 세션 작업 폴더 `cwd` 안이면 상대 경로로 줄이고, 공백이 있으면 큰따옴표로
 * 감싸 안의 큰따옴표를 이스케이프한다.
 */
export function mention(abs: string, cwd: string | undefined): string {
  const base = cwd ? cwd.replace(/\/+$/, '') + '/' : null;
  const p = base && abs.startsWith(base) && abs.length > base.length ? abs.slice(base.length) : abs;
  return '@' + (/\s/.test(p) ? `"${p.replace(/"/g, '\\"')}"` : p);
}
