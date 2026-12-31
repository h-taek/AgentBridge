// md 미리보기(VS Code 마크다운 미리보기처럼 렌더한 문서). 읽기 전용이고, 고치기는 머리 줄 단추로 원문 편집기로 가서 한다.
// 렌더는 markdown-it(spec/02 6.5절: 외부 렌더러)이고 문서 안 HTML도 그린다(<p align="center"> 같은 README 머리).
// HTML은 DOMPurify로 걸러 스크립트·이벤트 속성·javascript: 주소를 없앤다. <style>은 앱 전체 생김새를 바꾸므로 뺀다.
// 링크를 누르면 웹·메일 주소는 시스템 브라우저로 열고, 그 밖의 링크는 아무 일도 하지 않는다(ui/external).
// 그림: 웹 주소(https)는 그대로 그리고(VS Code와 같다), 상대 경로는 문서 폴더 기준으로 풀어 미디어 프로토콜로 디스크에서 읽는다
// (core/mediaSrc, spec/03 14절).
import DOMPurify from 'dompurify';
import MarkdownIt from 'markdown-it';
import { createMemo, createRenderEffect, onCleanup, Show } from 'solid-js';
import { mediaSrc } from '../../core/mediaSrc';
import { refOf, splitRef } from '../../core/ref';
import { onFsChanges } from '../../panels/files/api';
import { openLinkInSystemBrowser } from '../../ui/external';
import { Measured, Virtual } from '../../ui/virtual';
import { definitionsIn, splitMarkdown } from './mdChunks';
import { joined, lengthOf, type Text } from './text';

/** md 파일인가(미리보기를 기본으로 연다). */
export function isMarkdownFile(path: string): boolean {
  return /\.(md|markdown|mdx)$/i.test(path);
}

const md = new MarkdownIt({ html: true, linkify: true });

/** `env`: 다른 토막에 적힌 링크의 뜻(markdown-it의 references). */
export function renderPreview(source: string, env: object = {}): string {
  return DOMPurify.sanitize(md.render(source, env), { FORBID_TAGS: ['style', 'form', 'input', 'button', 'textarea', 'select'] });
}

/** 문서 안 그림 주소를 디스크 경로로 푼다. 웹·data 주소는 null(그대로 둔다). 쿼리·조각은 떼고 %xx를 푼다. */
export function localImagePath(src: string, docPath: string): string | null {
  if (/^[a-z][a-z0-9+.-]*:/i.test(src) || src.startsWith('//')) return null;
  let rel = src.replace(/[?#].*$/, '');
  try {
    rel = decodeURIComponent(rel);
  } catch {
    // 잘못된 %는 그대로 둔다.
  }
  if (!rel) return null;
  const doc = splitRef(docPath);
  const base = rel.startsWith('/') ? [] : doc.path.split('/').slice(0, -1);
  for (const part of rel.split('/')) {
    if (part === '' || part === '.') continue;
    if (part === '..') base.pop();
    else base.push(part);
  }
  return refOf(doc.device, `/${base.filter(Boolean).join('/')}`);
}

/** 이보다 긴 글은 토막으로 나눠 보이는 것만 그린다. */
const WHOLE = 1_000_000;

export function MdPreview(props: { source: Text; path: string; onScroll: (top: number) => void; ref?: (el: HTMLDivElement) => void }) {
  let el!: HTMLDivElement;
  const chunks = createMemo(() => (lengthOf(props.source) <= WHOLE ? [joined(props.source)] : splitMarkdown(props.source)));
  const env = createMemo(() => {
    const out = {};
    if (chunks().length > 1) md.parse(chunks().map(definitionsIn).filter(Boolean).join('\n'), out);
    return out;
  });
  const layout = createMemo(() => new Measured(chunks().length, (i) => Math.max(40, chunks()[i].length / 4)));
  return (
    <div
      class="md-preview"
      data-probe="tab.editor.preview"
      ref={(e) => {
        el = e;
        props.ref?.(e);
      }}
      onClick={openLinkInSystemBrowser}
      onScroll={(e) => props.onScroll(e.currentTarget.scrollTop)}
    >
      <Show when={chunks().length > 1} fallback={<Chunk source={chunks()[0]} env={{}} path={props.path} />}>
        <Virtual scroller={el} layout={layout()} whole={false} measure={(i, height) => layout().set(i, height)}>
          {(i) => <Chunk source={chunks()[i] ?? ''} env={env()} path={props.path} />}
        </Virtual>
      </Show>
    </div>
  );
}

/** 렌더한 글 한 토막. */
function Chunk(props: { source: string; env: object; path: string }) {
  /** 디스크에서 읽는 그림과 그 경로. 그림 파일이 바뀌면 그 그림만 다시 받는다. */
  let images: [HTMLImageElement, string][] = [];
  onCleanup(
    onFsChanges((c) => {
      for (const [img, file] of images) {
        if (!c.changes.some((x) => file === x.path || file.startsWith(`${x.path}/`))) continue;
        img.removeAttribute('data-missing');
        img.setAttribute('src', mediaSrc(file));
      }
    }),
  );
  // 글을 넣는 일과 그림 주소를 바꾸는 일을 한 걸음에 한다(넣은 뒤 따로 도는 효과는 처음 그릴 때 순서가 어긋날 수 있다).
  const fill = (el: HTMLDivElement) =>
    createRenderEffect(() => {
      // 넘긴 뜻을 토막이 고치지 못하게 겹쳐 준다.
      const env = props.env as { references?: object };
      el.innerHTML = renderPreview(props.source, { references: { ...env.references } }); // DOMPurify로 거른 HTML이다.
      images = [];
      for (const img of el.querySelectorAll<HTMLImageElement>('img[src]')) {
        const file = localImagePath(img.getAttribute('src')!, props.path);
        if (!file) continue;
        img.addEventListener('error', () => img.setAttribute('data-missing', ''));
        images.push([img, file]);
        img.setAttribute('src', mediaSrc(file));
      }
    });
  return <div class="md-chunk" ref={fill} />;
}
