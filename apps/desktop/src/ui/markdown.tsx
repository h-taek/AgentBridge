// 마크다운 문서(spec/02 6.5절: 외부 렌더러). markdown-it을 html: false로 써서 문서 안 HTML·스크립트는 글자로 남는다.
// 생김새는 목업 07·08의 .doc다.
import MarkdownIt from 'markdown-it';
import { createMemo } from 'solid-js';
import './ui.css';

const md = new MarkdownIt({ html: false, linkify: true });

export function renderMarkdown(source: string): string {
  return md.render(source);
}

export function MarkdownDoc(props: { source: string; class?: string }) {
  const html = createMemo(() => renderMarkdown(props.source));
  // eslint-disable-next-line solid/no-innerhtml -- html: false라 원문 HTML은 이스케이프된다.
  return <div class={`ui-doc ${props.class ?? ''}`} innerHTML={html()} />;
}
