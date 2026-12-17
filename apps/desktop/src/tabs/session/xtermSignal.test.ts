// xterm 내부 신호 확인: 세션 탭은 `_core.coreService.onUserInput`으로 사용자 입력과 터미널 응답을 가른다(term.ts).
// xterm을 올려 이 신호가 사라지거나 뜻이 바뀌면 이 시험이 먼저 깨진다. 진짜 xterm을 쓴다(가짜 아님).
import { Terminal } from '@xterm/xterm';
import { describe, expect, it } from 'vitest';

type Core = { onUserInput?: (fn: () => void) => unknown; triggerDataEvent?: (data: string, wasUserInput?: boolean) => void };

describe('xterm 사용자 입력 신호', () => {
  // 잡는 결함: xterm 업그레이드로 내부 신호가 사라지면 조용히 시간 창 방식으로 돌아가 IME·키 반복에서 응답이 오분류된다.
  it('fires onUserInput right before onData for user input and not for terminal replies', async () => {
    const term = new Terminal({ allowProposedApi: true });
    const core = (term as unknown as { _core?: { coreService?: Core } })._core?.coreService;
    expect(typeof core?.onUserInput).toBe('function');
    const events: string[] = [];
    core!.onUserInput!(() => events.push('user'));
    term.onData((d) => events.push(`data ${JSON.stringify(d)}`));
    core!.triggerDataEvent!('abc', true); // 사용자 입력(키·붙여넣기가 xterm 안에서 이 길로 나온다)
    await new Promise<void>((r) => term.write('\x1b[5n', r)); // 장치 상태 질의 — xterm이 응답한다
    term.dispose();
    expect(events).toEqual(['user', 'data "abc"', 'data "\\u001b[0n"']);
  });
});
