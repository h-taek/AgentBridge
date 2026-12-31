import { describe, expect, it } from 'vitest';
import { blockFilePath } from './path';

describe('diff.blockFilePath', () => {
  it('워크스페이스가 저장소 뿌리면 저장소 기준 경로 그대로다', () => {
    expect(blockFilePath('/repo', '/repo', 'x/a.ts')).toBe('x/a.ts');
  });

  it('하위 폴더 워크스페이스는 그 폴더 기준 상대 경로로 바꾼다', () => {
    expect(blockFilePath('/repo', '/repo/sub', 'sub/x/a.ts')).toBe('x/a.ts');
    expect(blockFilePath('/repo', '/repo/sub', 'other/b.ts')).toBe('../other/b.ts');
  });

  it('워크스페이스가 저장소 밖이거나 이름만 같은 폴더면 저장소 기준 그대로다', () => {
    expect(blockFilePath('/repo', '/elsewhere', 'sub/x/a.ts')).toBe('sub/x/a.ts');
    expect(blockFilePath('/repo', '/repo-old/sub', 'sub/x/a.ts')).toBe('sub/x/a.ts');
  });

  it('워크스페이스 경로가 없으면 저장소 기준 그대로다', () => {
    expect(blockFilePath('/repo', null, 'a.ts')).toBe('a.ts');
  });
});
