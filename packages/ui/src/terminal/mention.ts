// 세션 입력에 넣는 @ 멘션 경로 표기. 익스텐션 세션 탭과 데스크톱 세션 탭이 함께 쓴다.

/** 공백이 있는 경로만 큰따옴표로 감싸고 안의 큰따옴표는 이스케이프한다. 없으면 그대로 쓴다. */
export function mentionPath(p: string): string {
  return /\s/.test(p) ? `"${p.replace(/"/g, '\\"')}"` : p;
}
