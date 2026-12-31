// 터미널 탭(spec/02 6.3절): 셸 PTY(`kind: 'shell'`, 셸은 앱 설정 terminal.shell, 없으면 core 기본). ⌃`(shell.newTerminal)가
// startSession(path, { shell: true })로 여는 탭이다. 붙기·그리기는 세션 탭과 같다.
import { defineSessionKind } from '../session/kind';

export default defineSessionKind('terminal');
