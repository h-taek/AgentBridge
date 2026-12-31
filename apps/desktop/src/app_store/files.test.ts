import { describe, expect, it } from 'vitest';
import { DEFAULT_APP_SETTINGS, withDefaults } from './files';

describe('withDefaults', () => {
  // 잡는 결함: 옛 설정 파일에 없는 중첩 칸(terminal.shell 등)이 통째로 사라져 undefined가 설정 화면에 번진다.
  it('fills missing nested settings from the defaults without losing stored ones', () => {
    const settings = withDefaults({ language: 'en', terminal: { fontSize: 15 } as never, mutedNotices: ['a'] });

    expect(settings).toEqual({
      ...DEFAULT_APP_SETTINGS,
      language: 'en',
      terminal: { shell: null, fontSize: 15, lineHeight: 1.1, gpu: true },
      mutedNotices: ['a'],
    });
    expect(withDefaults(null)).toEqual(DEFAULT_APP_SETTINGS);
  });
});
