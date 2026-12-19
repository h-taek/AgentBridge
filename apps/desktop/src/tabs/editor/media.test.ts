// 편집기 탭이 웹 엔진으로 보일 파일 종류(spec/02 6.3절, VS Code 기본 형식 — research/15 표).
import { describe, expect, it } from 'vitest';
import { mediaKind } from './media';

describe('media kind', () => {
  // 잡는 결함: VS Code가 기본으로 보이는 형식을 글 편집기로 열어 이진 안내만 보이거나, 대문자 확장자 · 점으로 시작하는 이름 ·
  // 폴더 이름의 점에 속아 글 파일을 미디어로 연다.
  it('picks the web view by extension, ignoring case, dotfiles and dots in folder names', () => {
    expect(['a.JPG', 'b.avif', 'c.svg', 'd.webm', 'e.oga', 'f.pdf'].map(mediaKind)).toEqual(['image', 'image', 'image', 'video', 'audio', 'pdf']);
    expect(mediaKind('/w/.png')).toBeNull();
    expect(mediaKind('/w/img.png/notes')).toBeNull();
    expect(mediaKind('/w/a.ts')).toBeNull();
  });
});
