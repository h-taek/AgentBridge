import { describe, expect, it } from 'vitest';
import { AppError, toAppError } from './invoke';

describe('toAppError', () => {
  // 잡는 결함: 백엔드 오류의 종류(kind)가 사라져 화면이 '도구 없음'·'충돌' 같은 분기를 못 한다.
  it('keeps kind, message and data of a backend error', () => {
    const e = toAppError({ kind: 'conflict', message: 'disk changed', data: { diskVersion: 'v2' } });
    expect(e).toBeInstanceOf(AppError);
    expect([e.kind, e.message, e.data]).toEqual(['conflict', 'disk changed', { diskVersion: 'v2' }]);
  });

  // 잡는 결함: Tauri가 보내는 문자열 오류('command not found' 등)가 undefined kind로 화면에 번진다.
  it('turns errors outside the backend format into unavailable', () => {
    expect(toAppError('Command nope not found').kind).toBe('unavailable');
    expect(toAppError(new Error('boom')).message).toBe('boom');
    expect(toAppError({ kind: 1, message: 'x' }).kind).toBe('unavailable');
  });
});
