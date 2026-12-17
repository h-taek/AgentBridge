// 에이전트 페이지의 실행 인자 입력: core 설정을 읽기 전이나 읽기가 실패했을 때는 열려 있으면 안 된다.
import { afterEach, describe, expect, it, vi } from 'vitest';
import { render } from 'solid-js/web';

vi.mock('../../core/client', () => ({
  request: vi.fn(async () => null),
  on: () => () => {},
  onReady: () => () => {},
}));
vi.mock('../../app_store/api', () => ({
  isStoreBlocked: () => false,
  readAppSettings: async () => ({}),
  writeAppSettings: async () => {},
}));

import { setCoreFailure, setCoreValues } from './data';
import { Agents } from './pages/Agents';

const values = {
  'refine.policy': 'active',
  'refine.priorityOrder': ['agy', 'codex', 'claude'],
  'refine.fixedCli': 'agy',
  'turns.assistantDetail': 'compact',
  'memory.maxArchiveSnapshots': 15,
  'launchArgs.claude': [],
  'launchArgs.codex': [],
  'launchArgs.agy': [],
};

const argInput = () => document.querySelector<HTMLInputElement>('[data-probe="settings.args.claude"] input')!;
let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
});

describe('launch argument input', () => {
  // 잡는 결함: core 설정을 아직 못 읽었거나 읽기가 실패했는데 입력이 열려, 없는 값을 빈 배열로 보고 기존 인자를 덮어쓴다.
  it('stays closed until the core settings have been read', () => {
    setCoreFailure(null);
    setCoreValues(null);
    dispose = render(() => <Agents />, document.body);
    expect(argInput().disabled).toBe(true);
    dispose();

    setCoreFailure('no response');
    dispose = render(() => <Agents />, document.body);
    expect(argInput().disabled).toBe(true);
  });

  it('opens once the core settings have been read', () => {
    setCoreFailure(null);
    setCoreValues(values as never);
    dispose = render(() => <Agents />, document.body);
    expect(argInput().disabled).toBe(false);
  });
});
