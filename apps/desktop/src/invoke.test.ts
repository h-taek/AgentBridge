import { describe, expect, it } from 'vitest';
import { AppError, toAppError } from './invoke';

describe('toAppError', () => {
  // 잡는 결함: 백엔드 오류의 종류(kind)가 사라져 화면이 '도구 없음'·'충돌' 같은 분기를 못 한다.
  it('keeps kind and data of a backend error', () => {
    const e = toAppError({ kind: 'conflict', message: '파일이 바뀌었다', data: { diskVersion: 'v2' } });
    expect(e).toBeInstanceOf(AppError);
    expect([e.kind, e.data]).toEqual(['conflict', { diskVersion: 'v2' }]);
  });

  // 잡는 결함: 영어 화면에 백엔드의 국문이 그대로 뜨거나, 에이전트가 읽을 원문까지 화면 문장으로 바뀐다.
  it('says the error in the display language and keeps the original', () => {
    const coded = toAppError({ kind: 'invalid', message: '파일이 아니다: /a', text: { code: 'fs.not-file', args: { path: '/a' } } });
    expect([coded.message, coded.raw]).toEqual(['This isn’t a file: /a', '파일이 아니다: /a']);
    expect(toAppError({ kind: 'io', message: '안쪽 사정' }).message).toBe('Couldn’t complete the request. See the log for details.');
  });

  // 잡는 결함: Tauri가 보내는 문자열 오류('command not found' 등)가 undefined kind로 화면에 번진다.
  it('turns errors outside the backend format into unavailable', () => {
    expect(toAppError('Command nope not found').kind).toBe('unavailable');
    expect(toAppError(new Error('boom')).message).toBe('boom');
    expect(toAppError({ kind: 1, message: 'x' }).kind).toBe('unavailable');
  });
});
