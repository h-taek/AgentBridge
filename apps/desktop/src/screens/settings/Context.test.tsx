// 컨텍스트 페이지의 잠금. core 연결·앱 저장소만 가짜다.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';
import { setCoreErrors, setCoreValues } from './data';

vi.mock('../../core/client', () => ({
  request: vi.fn(async () => null),
  on: () => () => {},
  onReady: () => () => {},
}));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => ({}),
  writeAppSettings: async () => {},
}));

import { Context } from './pages/Context';

const values = {
  'refine.policy': 'active',
  'refine.priorityOrder': ['agy', 'codex', 'claude'],
  'refine.fixedCli': 'agy',
  'refine.model': 'light',
  'turns.assistantDetail': 'compact',
  'memory.maxArchiveSnapshots': 15,
  'launchArgs.claude': [],
  'launchArgs.codex': [],
  'launchArgs.agy': [],
} as const;

let dispose: (() => void) | undefined;
afterEach(() => dispose?.());

describe('context page locks', () => {
  // 잡는 결함: 파일이 통째로 깨졌는데 입력이 열려 있어 틀린 파일 위에 값을 쓴다(명세 7절 •2).
  it('disables every core setting input when the whole file is broken', () => {
    setCoreValues(values as never);
    setCoreErrors([{ message: '깨졌다' }]);
    dispose = render(() => <Context />, document.body);
    const controls = [...document.querySelectorAll<HTMLButtonElement | HTMLInputElement>('button.ui-sel, input.num')];
    expect(controls.length).toBeGreaterThan(0);
    for (const c of controls) expect(c.disabled, c.outerHTML).toBe(true);
  });

  // 잡는 결함: 키 하나만 틀린 것을 파일 전체 깨짐으로 보아 멀쩡한 입력까지 막는다.
  it('keeps the inputs open when only one key is wrong', () => {
    setCoreValues(values as never);
    setCoreErrors([{ key: 'memory.maxArchiveSnapshots', message: '범위 밖' }]);
    dispose = render(() => <Context />, document.body);
    const controls = [...document.querySelectorAll<HTMLButtonElement | HTMLInputElement>('button.ui-sel, input.num')];
    expect(controls.length).toBeGreaterThan(0);
    for (const c of controls) expect(c.disabled, c.outerHTML).toBe(false);
  });
});
