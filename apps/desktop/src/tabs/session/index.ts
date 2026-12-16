// 세션 탭(계획 6절 D3.1): 하니스(claude·codex·agy) PTY를 xterm으로 그리고 core 세션에 붙는다.
import { startSessionEvents } from './events';
import { defineSessionKind } from './kind';

startSessionEvents();

export default defineSessionKind('session');
