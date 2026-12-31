// 노트북 셀 출력(spec/02 6.3절 노트북 탭). VS Code 기본 렌더러(notebook-renderers)와 같은 형식을 그린다: 스트림 · 오류 추적(색
// 코드 포함), 그림(png · jpeg · gif · svg), 마크다운, JSON, 글. HTML · JS는 격리된 틀(frames.ts)에서 그린다. 대화형 위젯(ipywidgets)은
// 그리지 않고 같은 출력의 글 대체 출력을 보인다.
import { createRenderEffect, createSignal, For, Match, onCleanup, onMount, Show, Switch, untrack, createEffect } from 'solid-js';
import { openLinkInSystemBrowser } from '../../../ui/external';
import { onWindow, useWindow } from '../../../ui/windows';
import { renderPreview } from '../mdPreview';
import { loadMonaco } from '../monaco/load';
import { parseAnsi } from './ansi';
import type { FrameHost } from './frames';
import { joinText, type Json } from './model';

type Picked =
  | { kind: 'text'; text: string; error?: boolean }
  | { kind: 'image'; src: string }
  | { kind: 'markdown'; html: string }
  | { kind: 'frame'; html: string; fallback: string }
  | { kind: 'json'; text: string };

const IMAGES = ['image/png', 'image/jpeg', 'image/gif'];

/** 출력 하나에서 그릴 것을 고른다(VS Code 기본 우선순위와 같은 순서). */
export function pickOutput(o: Json): Picked | null {
  const type = o.output_type;
  if (type === 'stream') return { kind: 'text', text: joinText(o.text), error: o.name === 'stderr' };
  if (type === 'error') {
    const trace = Array.isArray(o.traceback) ? (o.traceback as unknown[]).filter((x) => typeof x === 'string').join('\n') : '';
    return { kind: 'text', text: trace || `${String(o.ename ?? '')}: ${String(o.evalue ?? '')}`, error: true };
  }
  const data = (o.data ?? {}) as Json;
  const plain = joinText(data['text/plain']);
  if ('application/vnd.jupyter.widget-view+json' in data) return plain ? { kind: 'text', text: plain } : null;
  const js = joinText(data['application/javascript']);
  const html = joinText(data['text/html']);
  if (html || js) return { kind: 'frame', html: html + (js ? `<script>${js.replace(/<\/script/gi, '<\\/script')}</script>` : ''), fallback: plain };
  for (const mime of IMAGES) {
    const b64 = joinText(data[mime]).replace(/\s/g, '');
    if (b64) return { kind: 'image', src: `data:${mime};base64,${b64}` };
  }
  const svg = joinText(data['image/svg+xml']);
  if (svg) return { kind: 'image', src: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}` };
  const md = joinText(data['text/markdown']);
  if (md) return { kind: 'markdown', html: renderPreview(md) };
  if (data['application/json'] !== undefined) return { kind: 'json', text: JSON.stringify(data['application/json'], null, 2) };
  if (plain) return { kind: 'text', text: plain };
  const latex = joinText(data['text/latex']);
  return latex ? { kind: 'text', text: latex } : null;
}

/** renderPreview(DOMPurify)로 거른 HTML을 넣는다(mdPreview와 같은 방식 — JSX innerHTML을 쓰지 않는다). */
export function SanitizedHtml(props: { html: string; class: string; probe?: string; onDblClick?: () => void }) {
  return (
    <div
      class={props.class}
      data-probe={props.probe}
      ref={(el) => createRenderEffect(() => (el.innerHTML = props.html))}
      onClick={openLinkInSystemBrowser}
      onDblClick={() => props.onDblClick?.()}
    />
  );
}

/** 이보다 긴 글 출력은 편집기로 그린다. 글을 통째로 문서에 넣으면 화면이 멈춘다. */
const LONG = 1_000_000;

/** 긴 글 출력: 보이는 줄만 그리는 읽기 전용 편집기. 끝까지 스크롤하고 찾을 수 있다. 색 코드는 뗀다. */
function LongText(props: { text: string }) {
  let host!: HTMLDivElement;
  const win = useWindow();
  const [setup, setSetup] = createSignal<Awaited<ReturnType<typeof loadMonaco>>>();
  onMount(() => void loadMonaco().then((s) => setSetup(() => s)));
  createEffect(() => {
    const s = setup();
    if (!s) return;
    const model = s.createModel([untrack(() => props.text).replace(/\x1b\[[0-9;]*[A-Za-z]/g, '').replace(/\r\n?/g, '\n')]);
    onCleanup(() => model.dispose());
    let seen: ReturnType<ReturnType<typeof s.createEditor>['saveViewState']> = null;
    // 다른 창으로 옮겨지면 편집기만 새로 만든다.
    createEffect(() => {
      win();
      const editor = s.createEditor(host, { model, wrap: true, readOnly: true });
      editor.restoreViewState(seen);
      s.onKeys(editor, s.createFind(editor, host).keys);
      onCleanup(() => {
        seen = editor.saveViewState();
        editor.dispose();
      });
    });
  });
  return <div class="nb-long" ref={host} data-probe="notebook.longText" />;
}

function PlainText(props: { text: string; error?: boolean }) {
  return (
    <Show when={props.text.length > LONG} fallback={<AnsiText text={props.text} error={props.error} />}>
      <LongText text={props.text} />
    </Show>
  );
}

function AnsiText(props: { text: string; error?: boolean }) {
  return (
    <pre class="nb-text" classList={{ err: props.error }}>
      <For each={parseAnsi(props.text)}>
        {(s) => (
          <span style={{ color: s.fg, 'background-color': s.bg, 'font-weight': s.bold ? 600 : undefined }}>{s.text}</span>
        )}
      </For>
    </pre>
  );
}

/** 틀 하나. 틀이 알린 높이로 늘어난다. 틀을 못 열면 글 대체 출력을 보인다. */
function Frame(props: { html: string; fallback: string; frames: FrameHost }) {
  const [src, setSrc] = createSignal<string | null>(null);
  const [failed, setFailed] = createSignal(false);
  const [height, setHeight] = createSignal(24);
  let name = '';
  let el: HTMLIFrameElement | undefined;
  untrack(() => props.frames.url(props.html)).then(
    (r) => {
      name = r.name;
      setSrc(r.url);
    },
    () => setFailed(true),
  );
  const onMessage = (e: MessageEvent) => {
    const d = e.data as { abNbHeight?: unknown; name?: unknown } | null;
    if (e.source !== el?.contentWindow || d?.name !== name || typeof d.abNbHeight !== 'number') return;
    setHeight(Math.min(Math.max(d.abNbHeight, 16), 4000));
  };
  onWindow('message', onMessage);
  return (
    <Show when={!failed()} fallback={<PlainText text={props.fallback} />}>
      <Show when={src()}>
        {(u) => <iframe ref={el} class="nb-frame" src={u()} style={{ height: `${height()}px` }} title="" data-probe="notebook.frame" />}
      </Show>
    </Show>
  );
}

export function Outputs(props: { outputs: Json[]; frames: FrameHost }) {
  return (
    <For each={props.outputs}>
      {(o) => {
        const p = pickOutput(o);
        if (!p) return null;
        return (
          <div class="nb-out" data-probe="notebook.output">
            <Switch>
              <Match when={p.kind === 'text' && p}>{(x) => <PlainText text={x().text} error={x().error} />}</Match>
              <Match when={p.kind === 'image' && p}>{(x) => <img class="nb-img" src={x().src} alt="" />}</Match>
              <Match when={p.kind === 'markdown' && p}>{(x) => <SanitizedHtml class="md-preview nb-md" html={x().html} />}</Match>
              <Match when={p.kind === 'json' && p}>{(x) => <PlainText text={x().text} />}</Match>
              <Match when={p.kind === 'frame' && p}>{(x) => <Frame html={x().html} fallback={x().fallback} frames={props.frames} />}</Match>
            </Switch>
          </div>
        );
      }}
    </For>
  );
}
