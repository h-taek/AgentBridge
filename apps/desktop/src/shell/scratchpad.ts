// '폴더 없음' 워크스페이스(spec/02 2.9절)의 화면 이름. 판정은 packages/ui의 함수 하나를 익스텐션과 같이 쓴다.
import { isScratchpad, workspaceTitle } from '@agentbridge/ui/scratchpad'
import { conn } from '../core/client'
import { t } from '../i18n'

let lastScratchpad: string | null = null
/**
 * '폴더 없음' 워크스페이스 폴더. core가 hello로 준 값이고, 다시 붙는 사이(연결 상태가 ready가 아닐 때)에는 마지막으로 받은 값을
 * 쓴다. 한 번도 붙지 않았으면 null.
 */
export function scratchpadPath(): string | null {
  const p = conn().scratchpadPath
  if (p) lastScratchpad = p
  return p ?? lastScratchpad
}

/** 그 경로가 '폴더 없음' 워크스페이스인가. */
export const isNoFolder = (path: string): boolean => isScratchpad(path, scratchpadPath())

/** 워크스페이스 이름표에 쓸 글. '폴더 없음' 워크스페이스의 기본 제목만 '폴더 없음'으로 바꾼다. */
export const workspaceName = (title: string, path: string): string =>
  workspaceTitle(title, path, scratchpadPath(), t('shell.noFolder'))
