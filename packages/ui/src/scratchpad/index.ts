// '폴더 없음' 워크스페이스(spec/02 2.9절). 폴더는 core가 hello로 알려 준 scratchpad이고, 화면은 그 이름을 '폴더 없음'으로 보인다.
// 사용자가 제목을 고쳤으면(폴더 이름과 다르면) 고친 제목을 그대로 쓴다.

const trimEnd = (p: string): string => p.replace(/\/+$/, '')

/** 그 경로가 '폴더 없음' 워크스페이스의 폴더인가. scratchpad 경로를 모르면(아직 붙지 않음) 아니다. */
export function isScratchpad(path: string, scratchpadPath: string | null | undefined): boolean {
  return !!scratchpadPath && trimEnd(path) === trimEnd(scratchpadPath)
}

/** 워크스페이스 이름표에 쓸 글. '폴더 없음' 워크스페이스의 기본 제목(폴더 이름)만 `noFolder`로 바꾼다. */
export function workspaceTitle(
  title: string,
  path: string,
  scratchpadPath: string | null | undefined,
  noFolder: string
): string {
  if (!isScratchpad(path, scratchpadPath)) return title
  const base = trimEnd(path).split('/').pop() ?? ''
  return title === base ? noFolder : title
}
