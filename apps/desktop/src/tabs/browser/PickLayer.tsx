// 요소 짚기의 세션 선택 창과 인라인 패널(spec/02 5.2절). 모양은 익스텐션 뷰어(docs/plan/mockups/extension/viewer_panel.html)를 데스크톱
// 색·글꼴로 옮긴 것이다. 무대(`.br-stage`) 안에 절대 위치로 놓인다.
import { createEffect, For, on, onCleanup, onMount, Show } from 'solid-js';
import { t } from '../../i18n';
import { sessionTitle } from '../../state/actions';
import { Chevron } from '../../ui/chevron';
import { StatusDot } from '../../ui/dot';
import { Icon } from '../../ui/icons';
import type { Picker } from './picker';
import { placePanel } from './viewerModel';

/** 패널을 놓을 때 재는 것: 요소 좌표계(iframe·웹뷰)가 무대 안 어디에 있고 얼마나 확대됐는가. */
export interface Placement {
  frame: { left: number; top: number };
  stage: { width: number; height: number };
  zoom: number;
}

export function PickLayer(props: { picker: Picker; placement: () => Placement | null }) {
  const p = () => props.picker;
  let panel!: HTMLDivElement;
  let note!: HTMLTextAreaElement;

  const place = () => {
    const picked = p().picked();
    const at = props.placement();
    if (!picked || !at || !panel) return;
    const pos = placePanel({
      rect: picked.rect,
      zoom: at.zoom,
      frame: at.frame,
      stage: at.stage,
      panel: { width: panel.offsetWidth || 296, height: panel.offsetHeight || 170 },
    });
    panel.style.left = `${pos.x}px`;
    panel.style.top = `${pos.y}px`;
  };

  // 요소를 짚으면 패널을 놓고 글칸에 초점을 준다(패널이 열린 채 다시 짚어도 쓰던 글은 남긴다). 패널이 닫히면 글을 비운다.
  createEffect(
    on(
      () => p().picked()?.el,
      (el) => {
        if (!el) return;
        queueMicrotask(() => {
          place();
          note.focus();
        });
      },
    ),
  );
  createEffect(
    on(
      () => p().panelOpen(),
      (open) => {
        if (!open) note.value = '';
      },
    ),
  );
  createEffect(() => {
    p().picked()?.rect;
    props.placement();
    p().detail();
    p().warn();
    queueMicrotask(place);
  });

  // 바깥을 누르면 패널과 목록을 닫는다. 목록은 열린 곳 바깥, 패널은 패널 바깥(모드 단추 제외)이다.
  const onDocClick = (e: MouseEvent) => {
    const target = e.target as Node | null;
    if (!target) return;
    const el = target as Element;
    if (p().picker() === 'drop' && !el.closest?.('[data-pk="drop"], [data-pk="who"]')) p().setPicker('');
    if (p().panelOpen() && !panel.contains(target) && !el.closest?.('[data-pk="mode"]')) p().closePanel();
  };
  onMount(() => document.addEventListener('click', onDocClick));
  onCleanup(() => document.removeEventListener('click', onDocClick));

  const options = (withModel: boolean, onChoose: (id: string) => void) => (
    <For each={p().candidates()}>
      {(s) => (
        <div class="pk-opt" classList={{ sel: s.sessionId === p().sessionId() }} onClick={() => onChoose(s.sessionId)}>
          <StatusDot harness={s.model!} activity={s.activity} size={12} />
          <span class="nm">{sessionTitle(s)}</span>
          <Show when={withModel}>
            <span class="sub">{s.model}</span>
          </Show>
        </div>
      )}
    </For>
  );

  const brief = () => {
    const el = p().picked()?.el;
    return el && el.line > 0 ? `${t('browser.line')} ${el.line}` : (el?.selector ?? '');
  };
  const detailText = () => {
    const el = p().picked()?.el;
    if (!el) return '';
    const head = el.line > 0 ? `${t('browser.line')} ${el.line}${el.lineIsAncestor ? ` ${t('browser.ancestor')}` : ''}` : null;
    return [head, el.selector, el.tag].filter((v) => v !== null).join('\n');
  };

  return (
    <>
      <Show when={p().picker() === 'modal'}>
        <div
          class="pk-scrim"
          data-layer-hit
          data-probe="browser.modal"
          onClick={(e) => {
            if (e.target === e.currentTarget) p().setPicker('');
          }}
        >
          <div class="pk-modal">
            <div class="hd">{t('browser.pick')}</div>
            <div class="pk-list" data-probe="browser.modal.list">
              {options(true, (id) => p().choose(id, true))}
            </div>
            <Show when={p().candidates().length === 0}>
              <div class="pk-none">{t('browser.noSessionHere')}</div>
            </Show>
          </div>
        </div>
      </Show>

      <div class="pk-panel ovf" ref={panel} hidden={!p().panelOpen()} data-probe="browser.panel">
        <div class="pk-nub" />
        <div class="pk-who" data-pk="who">
          <span class="pk-pickbtn" data-probe="browser.panel.session" onClick={() => p().openDrop()}>
            <Show when={p().chosen()}>{(s) => <StatusDot harness={s().model!} activity={s().activity} size={12} />}</Show>
            <span class="nm">{p().chosen() ? sessionTitle(p().chosen()!) : ''}</span>
            <Chevron dir="down" kind="dropdown" />
          </span>
          <span class="sp" />
          <span class="pk-x" title={t('browser.close')} onClick={() => p().closePanel()}>
            <Icon name="x" size={12} />
          </span>
          <Show when={p().picker() === 'drop'}>
            <div class="pk-drop" data-pk="drop" data-probe="browser.panel.drop">
              {options(false, (id) => p().choose(id, false))}
            </div>
          </Show>
        </div>
        <textarea
          class="pk-note ovfield"
          ref={note}
          placeholder={t('browser.note')}
          data-probe="browser.panel.note"
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
              e.preventDefault();
              void p().send(note.value);
            }
          }}
        />
        <div class="pk-foot">
          <span class="pk-more" classList={{ open: p().detail() }} onClick={() => p().setDetail(!p().detail())}>
            <Chevron dir={p().detail() ? 'down' : 'right'} kind="dropdown" />
            <span>{t('browser.info')}</span>
            <Show when={!p().detail()}>
              <span class="sep" />
              <b class="brief">{brief()}</b>
            </Show>
          </span>
          <span class="sp" />
          <button type="button" class="pk-send btn2 pri" disabled={p().sending()} data-probe="browser.panel.send" onClick={() => void p().send(note.value)}>
            {t('browser.send')}
          </button>
        </div>
        <Show when={p().detail()}>
          <div class="pk-detail" data-probe="browser.panel.detail">
            {detailText()}
          </div>
        </Show>
        <Show when={p().warn()}>
          <div class="pk-warn" role="alert" data-probe="browser.panel.warn">
            {p().warn()}
          </div>
        </Show>
      </div>
    </>
  );
}
