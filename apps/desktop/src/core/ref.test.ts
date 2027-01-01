import { describe, expect, it } from 'vitest';
import { refOf, splitRef, unwrapOut, wrapIn } from './ref';

describe('원격 경로', () => {
  it('Windows 드라이브 문자가 호스트 이름과 섞이지 않고 요청과 응답에서 왕복한다', () => {
    const value = { path: 'C:/x', paths: ['//server/share/docs', 'relative.txt'] };
    const wrapped = wrapIn('pc', value);
    expect(wrapped).toEqual({ path: 'ssh://pc/C:/x', paths: ['ssh://pc//server/share/docs', 'relative.txt'] });
    expect(splitRef(refOf('pc', 'c:\\x'))).toEqual({ device: 'pc', path: 'C:/x' });
    expect(unwrapOut(wrapped)).toEqual({ device: 'pc', value });
  });
});
