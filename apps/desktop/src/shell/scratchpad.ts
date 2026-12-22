// '폴더 없음' 워크스페이스(spec/02 2.9절)의 화면 이름. 판정은 packages/ui의 함수 하나를 익스텐션과 같이 쓴다. 기기마다 하나씩 있다.
import { isScratchpad, workspaceTitle } from '@agentbridge/ui/scratchpad'
import { connOf } from '../core/client'
import { deviceOf, LOCAL, refOf, type Device } from '../core/ref'
import { t } from '../i18n'

const last = new Map<Device, string>()
/**
 * 그 기기의 '폴더 없음' 워크스페이스 폴더. core가 hello로 준 값이고, 다시 붙는 사이(연결 상태가 ready가 아닐 때)에는 마지막으로 받은
 * 값을 쓴다. 한 번도 붙지 않았으면 null.
 */
export function scratchpadPath(device: Device = LOCAL): string | null {
  const p = connOf(device).scratchpadPath
  if (p) last.set(device, refOf(device, p))
  return last.get(device) ?? null
}

/** 그 경로가 '폴더 없음' 워크스페이스인가. */
export const isNoFolder = (path: string): boolean => isScratchpad(path, scratchpadPath(deviceOf(path)))

/** 워크스페이스 이름표에 쓸 글. '폴더 없음' 워크스페이스의 기본 제목만 '폴더 없음'으로 바꾼다. */
export const workspaceName = (title: string, path: string): string =>
  workspaceTitle(title, path, scratchpadPath(deviceOf(path)), t('shell.noFolder'))
