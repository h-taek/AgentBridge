import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('./api', () => ({ setEmulation: vi.fn() }));

import * as api from './api';
import { presetViewport, setViewport, viewportOf } from './viewport';

describe('viewport', () => {
  beforeEach(() => vi.clearAllMocks());

  // 잡는 결함: emulation 호출이 실패했는데 화면 상태만 성공한 값으로 바뀐다.
  it('does not change the stored viewport when emulation fails', async () => {
    vi.mocked(api.setEmulation).mockRejectedValueOnce(new Error('failed'));
    await expect(setViewport('v-fail', { kind: 'size', width: 375, height: 812, mobile: true })).rejects.toThrow('failed');
    expect(viewportOf('v-fail')).toEqual({ kind: 'responsive' });
  });

  // 잡는 결함: 768px 경계에서 mobile 여부가 잘못 정해진다.
  it('sets mobile only below 768 pixels', () => {
    expect(presetViewport(767, 900)).toEqual({ kind: 'size', width: 767, height: 900, mobile: true });
    expect(presetViewport(768, 900)).toEqual({ kind: 'size', width: 768, height: 900, mobile: false });
  });
});
