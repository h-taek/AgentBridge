// 편집기 탭이 웹 엔진으로 보일 파일 종류(spec/02 6.3절, VS Code 기본 형식 — research/15 표).
import { describe, expect, it } from 'vitest';
import { mediaKind, svgViewBoxSize } from './media';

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

describe('svg size', () => {
  // 잡는 결함: 폭과 높이가 없는 SVG의 100%를 웹 엔진이 준 값(300x150에 맞춘 크기)으로 잡거나, 크기가 있는 SVG까지 viewBox 크기로
  // 그린다.
  it('takes the viewBox only when the file gives no absolute size', () => {
    const svg = (attrs: string) => svgViewBoxSize(`<svg xmlns="http://www.w3.org/2000/svg" ${attrs}/>`);
    expect(svg('viewBox="0 0 1254 627"')).toEqual({ width: 1254, height: 627 });
    expect(svg('width="100%" height="100%" viewBox="0,0,20,10"')).toEqual({ width: 20, height: 10 });
    expect(svg('width="24" height="24" viewBox="0 0 512 512"')).toBeNull();
  });
});
