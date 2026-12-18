// md 미리보기(VS Code 마크다운 미리보기처럼 렌더한 문서). 읽기 전용이고, 고치기는 머리 줄 단추로 원문 편집기로 가서 한다.
// 렌더는 markdown-it(spec/02 6.5절: 외부 렌더러)이고 문서 안 HTML도 그린다(<p align="center"> 같은 README 머리).
// HTML은 DOMPurify로 걸러 스크립트·이벤트 속성·javascript: 주소를 없앤다. <style>은 앱 전체 생김새를 바꾸므로 뺀다.
// 링크를 누르면 웹·메일 주소는 시스템 브라우저로 열고, 그 밖의 링크는 아무 일도 하지 않는다(ui/external).
import DOMPurify from 'dompurify';
import MarkdownIt from 'markdown-it';
import { createMemo } from 'solid-js';
import { openLinkInSystemBrowser } from '../../ui/external';

/** md 파일인가(미리보기를 기본으로 연다). */
export function isMarkdownFile(path: string): boolean {
  return /\.(md|markdown|mdx)$/i.test(path);
}

const md = new MarkdownIt({ html: true, linkify: true });

export function renderPreview(source: string): string {
  return DOMPurify.sanitize(md.render(source), { FORBID_TAGS: ['style', 'form', 'input', 'button', 'textarea', 'select'] });
}

export function MdPreview(props: { source: string; onScroll: (top: number) => void; ref?: (el: HTMLDivElement) => void }) {
  const html = createMemo(() => renderPreview(props.source));
  return (
    <div
      class="md-preview"
      data-probe="tab.editor.preview"
      ref={(el) => props.ref?.(el)}
      // eslint-disable-next-line solid/no-innerhtml -- DOMPurify로 거른 HTML이다.
      innerHTML={html()}
      onClick={openLinkInSystemBrowser}
      onScroll={(e) => props.onScroll(e.currentTarget.scrollTop)}
    />
  );
}
