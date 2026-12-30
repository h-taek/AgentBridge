// 첨부 보기(spec/02 6.5절, 목업 11 '첨부 보기 — 그림' · '첨부 보기 — 글 파일'). 창 전체를 덮고, 내용은 창 가로 · 세로 80% 상자 안
// 가운데에 보인다(원본이 작으면 원본 크기). 그림 · 영상 · PDF는 그대로, 글 파일은 편집기 탭과 같은 모양의 읽기 전용 편집기,
// UTF-8이 아니면 편집기 탭의 이진 파일 안내. 닫기는 X · Esc · 내용 바깥 바탕 누르기. ⌥⌘R · ⌘⌫는 보고 있는 첨부에 동작한다.
// 공통 틀(OverlayHost)은 건드리지 않고 업데이트 안내처럼 body에 스스로 붙으며, 떠 있는 동안 holdOverlay로 잡는다.
import { Match, Show, Switch, createSignal, onCleanup, onMount } from 'solid-js';
import { render } from 'solid-js/web';
import { mediaSrc } from '../../core/mediaSrc';
import { t } from '../../i18n';
import { fsReadText } from '../../panels/files/api';
import { basename } from '../../state/actions';
import { mediaKind } from '../../tabs/editor/media';
import { loadMonaco } from '../../tabs/editor/monaco/load';
import { wrapsLines } from '../../tabs/editor/monaco/wrap';
import { decode } from '../../tabs/editor/text';
import { Icon } from '../../ui/icons';
import { holdOverlay } from '..';
import './viewer.css';

export interface AttachmentActions {
  reveal(): void;
  remove(): void;
}

const [shown, setShown] = createSignal<{ path: string; actions: AttachmentActions } | null>(null);
let host: HTMLElement | null = null;

export function openAttachment(path: string, actions: AttachmentActions): void {
  if (!host) {
    host = document.createElement('div');
    document.body.appendChild(host);
    render(() => (
      <Show when={shown()} keyed>
        {(s) => <Sheet path={s.path} actions={s.actions} />}
      </Show>
    ), host);
  }
  setShown({ path, actions });
}

function Sheet(props: { path: string; actions: AttachmentActions }) {
  const release = holdOverlay();
  const close = () => setShown(null);
  const kind = mediaKind(props.path);
  const src = mediaSrc(props.path);
  const onKey = (e: KeyboardEvent) => {
    if (e.key === 'Escape') close();
    else if (e.metaKey && e.altKey && !e.shiftKey && e.code === 'KeyR') props.actions.reveal();
    else if (e.metaKey && !e.altKey && !e.shiftKey && e.code === 'Backspace') {
      props.actions.remove();
      close();
    } else return;
    e.preventDefault();
    e.stopPropagation();
  };
  onMount(() => window.addEventListener('keydown', onKey, true));
  onCleanup(() => {
    window.removeEventListener('keydown', onKey, true);
    release();
  });
  return (
    <div
      class="ov fv"
      role="dialog"
      aria-modal="true"
      data-probe="overlay.attachment"
      onClick={(e) => {
        // 내용(그림 · 영상 · PDF · 글 상자)과 머리 줄의 이름 · X가 아닌 바탕을 누르면 닫는다.
        if (e.target === e.currentTarget || (e.target as Element).classList.contains('fvh')) close();
      }}
    >
      <div class="fvh">
        <span class="fvn">{basename(props.path)}</span>
        <button type="button" class="x" title={t('attachments.viewer.close')} onClick={close}>
          <Icon name="x" />
        </button>
      </div>
      <Switch fallback={<TextView path={props.path} />}>
        <Match when={kind === 'image'}>
          <img class="fvi" src={src} alt="" draggable={false} />
        </Match>
        <Match when={kind === 'video'}>
          <video class="fvi" src={src} controls />
        </Match>
        <Match when={kind === 'pdf'}>
          <iframe class="fvp" src={src} title="" />
        </Match>
      </Switch>
    </div>
  );
}

function TextView(props: { path: string }) {
  const [notice, setNotice] = createSignal<'binary' | 'noMemory' | null>(null);
  let el!: HTMLDivElement;
  let dispose: (() => void) | null = null;
  let closed = false;
  const open = async () => {
    const [read, s] = await Promise.all([fsReadText(props.path, { force: true }), loadMonaco()]);
    if (closed) return;
    if (read.content === null) return void setNotice(read.noMemory ? 'noMemory' : 'binary');
    const model = s.createModel(decode(read.content).text);
    const editor = s.createEditor(el, { model, wrap: wrapsLines(props.path), readOnly: true });
    s.onKeys(editor, s.createFind(editor, el).keys);
    dispose = () => {
      editor.dispose();
      model.dispose();
    };
    await s.applyLanguage(s.monaco, model, props.path);
  };
  onMount(() => void open().catch(() => setNotice('binary')));
  onCleanup(() => {
    closed = true;
    dispose?.();
  });
  return (
    <div class="fvt" data-probe="overlay.attachment.text">
      <div ref={el} class="fve" hidden={!!notice()} />
      <Show when={notice()}>{(kind) => <div class="fvb">{t(`editor.${kind()}`)}</div>}</Show>
    </div>
  );
}
