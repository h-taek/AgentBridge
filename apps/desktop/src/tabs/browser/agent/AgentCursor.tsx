// 에이전트 마우스(spec/02 6.10절, 목업 10 '에이전트 마우스'). 페이지 안이 아니라 그 위 앱 화면에 그려 페이지와 화면 사진에 들어가지 않는다.
import { createEffect, onCleanup, Show } from 'solid-js';
import { state } from '../../../state/store';
import { harnessColor } from '../../../ui/dot';
import { cursorOf, hideCursor, MOVE_MS, setCursorShown } from './cursor';
import { ownerOf } from './owners';

/** `at`은 페이지가 무대 안에 놓인 곳과 배율(퍼센트)이다. */
export function AgentCursor(props: { tabId: string; visible: boolean; at: () => { frame: { left: number; top: number }; zoom: number } }) {
  const cursor = () => cursorOf(props.tabId);
  const model = () => Object.values(state.sessions).flat().find((s) => s.sessionId === ownerOf(props.tabId)?.sessionId)?.model;
  const color = () => {
    const h = model();
    return h ? harnessColor(h) : 'var(--dim)';
  };
  // 흰색과 밝은 노란색 화살표는 흰 테두리로 보이지 않는다.
  const edge = () => (model() === 'opencode' || model() === 'hermes' ? '#17181c' : undefined);
  createEffect(() => setCursorShown(props.tabId, props.visible));
  onCleanup(() => {
    setCursorShown(props.tabId, false);
    hideCursor(props.tabId);
  });
  const left = () => props.at().frame.left + ((cursor()?.x ?? 0) * props.at().zoom) / 100;
  const top = () => props.at().frame.top + ((cursor()?.y ?? 0) * props.at().zoom) / 100;
  return (
    <Show when={props.visible && cursor()}>
      <div
        class="agent-cursor"
        data-probe="browser.agent.cursor"
        style={{ '--h': color(), '--edge': edge(), transform: `translate(${left()}px, ${top()}px)`, 'transition-duration': `${MOVE_MS}ms` }}
      >
        <Ripple presses={cursor()?.presses ?? 0} />
        <svg viewBox="0 0 22 22" aria-hidden="true">
          <path d="M2 2 L2 17.2 L6.2 13.4 L8.9 19.6 L11.9 18.3 L9.2 12.2 L14.9 12.2 Z" />
        </svg>
      </div>
    </Show>
  );
}

/** 누를 때마다 처음부터 다시 퍼지는 원. */
function Ripple(props: { presses: number }) {
  return <Show when={props.presses} keyed>{(_n) => <span class="agent-cursor-ripple" />}</Show>;
}
