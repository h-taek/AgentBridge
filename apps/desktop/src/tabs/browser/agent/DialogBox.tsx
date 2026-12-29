import { createEffect, createSignal, Show } from 'solid-js';
import { t } from '../../../i18n';
import { answerDialog, dialogOf, type BrowserDialog } from './dialog';
import './agent.css';

/** 사용자가 앱 화면의 입력 칸에 글을 치고 있다. */
const typing = (): boolean => {
  const el = document.activeElement;
  return document.hasFocus() && (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || (el instanceof HTMLElement && el.isContentEditable));
};

function DialogPanel(props: { dialog: BrowserDialog; visible: boolean; focused: boolean }) {
  let panel!: HTMLDivElement;
  let input: HTMLInputElement | undefined;
  const [text, setText] = createSignal(props.dialog.defaultText ?? '');
  const [sending, setSending] = createSignal(false);
  createEffect(() => {
    // 에이전트의 탭에 뜬 경고창이 사용자가 다른 곳에 치던 글과 엔터를 받지 않게, 사용자가 보고 있는 탭에서만 초점을 가져온다.
    if (props.visible && props.focused && !typing()) queueMicrotask(() => (input ?? panel)?.focus());
  });
  const answer = (accept: boolean) => {
    if (sending()) return;
    setSending(true);
    void answerDialog(props.dialog.id, accept, accept && props.dialog.kind === 'prompt' ? text() : null)
      .catch(() => setSending(false));
  };
  return <div ref={panel} tabindex={-1} class="ovf dlg agent-dialog" data-probe="browser.dialog" role="dialog" aria-label={t('browser.dialog.title')}
    onKeyDown={(event) => {
      if (event.key === 'Enter') { event.preventDefault(); answer(true); }
      else if (event.key === 'Escape') { event.preventDefault(); answer(false); }
    }}>
    <h4>{props.dialog.origin}</h4>
    <p>{props.dialog.message}</p>
    <Show when={props.dialog.kind === 'prompt'}>
      <input ref={input} class="ovfield" value={text()} onInput={(event) => setText(event.currentTarget.value)} aria-label={t('browser.dialog.input')} />
    </Show>
    <div class="bt">
      <Show when={props.dialog.kind !== 'alert'}><button type="button" class="btn2" disabled={sending()} onClick={() => answer(false)}>{t('browser.dialog.cancel')}</button></Show>
      <button type="button" class="btn2 pri" disabled={sending()} onClick={() => answer(true)}>{t('browser.dialog.confirm')}</button>
    </div>
  </div>;
}

export function DialogBox(props: { tabId: string; visible: boolean; focused: boolean }) {
  return <Show when={dialogOf(props.tabId)} keyed>{(dialog) => <DialogPanel dialog={dialog} visible={props.visible} focused={props.focused} />}</Show>;
}
