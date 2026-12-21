// 요소 짚기의 상태와 흐름(spec/02 5.2절). 워크스페이스 HTML(iframe)과 일반 웹 페이지(자식 웹뷰)가 같이 쓴다. 익스텐션 `viewerPanel.ts` 웹뷰
// 스크립트의 에이전트 모드·세션 선택·인라인 패널·보내기 흐름을 그대로 옮겼다.
//
// - 에이전트 모드에 들어갈 때 보낼 세션을 고른다(없으면 선택 창). 고른 세션이 후보에서 빠지면 읽기 모드로 돌아간다.
// - 과녁(에이전트 모드)은 패널이 열린 동안 켜져 있고, 패널이 닫히면 함께 꺼진다. 켜진 과녁을 누르면 꺼지고 패널도 닫힌다(spec/02 6.3절).
// - 패널이 열린 채 다른 요소를 짚으면 패널이 그 요소로 옮겨 간다(쓰던 글은 남는다). 앞 요소의 보내기 답은 기다리지 않는다 — 늦게 온
//   그 답이 새 패널을 닫지 못하게 짚은 차례로 거른다.
import { createEffect, createSignal, on, type Accessor } from 'solid-js';
import type { PickedElement } from '@agentbridge/ui/payload';
import type { SessionListItem } from '@agentbridge/ui/protocol';
import { request } from '../../core/client';
import { t } from '../../i18n';
import { escapeTarget, type Rect } from './viewerModel';

export interface PickerOptions {
  /** 보낼 수 있는 세션(실행 중이고 이 페이지에 보낼 수 있는 것). */
  candidates: Accessor<SessionListItem[]>;
  /** 에이전트 모드를 켤 수 있는 때(호스트가 이 페이지를 확인했다). */
  ready: Accessor<boolean>;
  /** 모드가 바뀌었다. 페이지 쪽 짚기 스크립트에 알린다. */
  onMode: (agent: boolean) => void;
  /** 세션마다 달라지는 보낼 글(문서 경로가 세션 작업 디렉터리 기준). */
  build: (session: SessionListItem, el: PickedElement, note: string, picked: Picked) => string;
  onSent?: (session: SessionListItem) => void;
  /** 보내기 직전 검사. 오류 문구를 돌려주면 보내지 않고 패널에 보인다(확인되지 않은 이동의 요소 등). */
  check?: (picked: Picked) => string | null;
}

export interface Picked {
  el: PickedElement;
  rect: Rect;
  /** 짚은 때의 페이지 이동 번호(워크스페이스 HTML이 확인한 이동과 맞는지 보는 데 쓴다). 일반 페이지는 0. */
  nav: number;
  ref?: string;
}

export type PickerKind = '' | 'modal' | 'drop';

export function createPicker(o: PickerOptions) {
  const [agent, setAgentSignal] = createSignal(false);
  const [sessionId, setSessionId] = createSignal('');
  const [picked, setPicked] = createSignal<Picked | null>(null);
  const [picker, setPicker] = createSignal<PickerKind>('');
  const [warn, setWarn] = createSignal('');
  const [sending, setSending] = createSignal(false);
  const [detail, setDetail] = createSignal(false);
  /** 패널을 새로 짚거나 닫을 때마다 오른다. 늦게 온 보내기 답이 지금 패널에 닿는지 가른다. */
  let pickSeq = 0;

  const panelOpen = () => picked() !== null;
  const chosen = () => o.candidates().find((s) => s.sessionId === sessionId()) ?? null;
  /** 에이전트 모드 단추를 누를 수 없다: 후보가 없거나 페이지가 아직 확인되지 않았다. */
  const locked = () => o.candidates().length === 0 || !o.ready();

  /** 패널을 닫는다. 열려 있던 패널이면 과녁도 끈다. */
  function closePanel(): void {
    const wasOpen = picked() !== null;
    pickSeq += 1;
    setPicked(null);
    setWarn('');
    setSending(false);
    setDetail(false);
    setPicker('');
    if (wasOpen && agent()) {
      setAgentSignal(false);
      o.onMode(false);
    }
  }

  function setAgent(on: boolean): void {
    if (agent() === on) return;
    setAgentSignal(on);
    o.onMode(on);
    if (!on) closePanel();
  }

  function choose(id: string, enter: boolean): void {
    setSessionId(id);
    setPicker('');
    if (enter) setAgent(true);
  }

  function toggle(): void {
    if (locked()) return;
    if (agent()) setAgent(false);
    else if (sessionId()) setAgent(true);
    else setPicker('modal');
  }

  function openDrop(): void {
    setPicker(picker() === 'drop' ? '' : 'drop');
  }

  /** 짚은 요소를 받는다. 에이전트 모드가 아니거나 페이지가 확인되지 않았으면 버린다. */
  function pick(next: Picked): void {
    if (!agent() || !o.ready()) return;
    pickSeq += 1;
    setPicked(next);
    setSending(false);
    setWarn('');
    setDetail(false);
  }

  function moveRect(rect: Rect): void {
    const p = picked();
    if (p && agent()) setPicked({ ...p, rect });
  }

  /** Esc: 세션 선택 창, 인라인 패널, 에이전트 모드 순으로 열린 것 하나만 닫는다. */
  function escape(): void {
    const target = escapeTarget({ picker: picker() !== '', panel: panelOpen(), agent: agent() });
    if (target === 'picker') setPicker('');
    else if (target === 'panel') closePanel();
    else if (target === 'agent') setAgent(false);
  }

  /** 페이지가 바뀌었다. 옛 페이지에서 짚은 요소는 새 페이지로 보내지 않는다. */
  function pageChanged(): void {
    closePanel();
  }

  async function send(note: string): Promise<void> {
    const p = picked();
    const session = chosen();
    if (!p || !session || sending()) return;
    const refusal = o.check?.(p) ?? null;
    if (refusal) {
      setWarn(refusal);
      return;
    }
    if (!session.running) {
      setWarn(t('browser.sessionClosed'));
      return;
    }
    const seq = pickSeq;
    setSending(true);
    setWarn('');
    try {
      await request('session.sendPrompt', { sessionId: session.sessionId, text: o.build(session, p.el, note, p) });
      o.onSent?.(session);
      if (seq === pickSeq) closePanel();
    } catch {
      if (seq === pickSeq) {
        setSending(false);
        setWarn(t('browser.sendFailed'));
      }
    }
  }

  // 고른 세션이 후보에서 빠졌다(세션이 끝났다). 보낼 곳이 없으므로 읽기 모드로 돌아간다.
  createEffect(
    on(
      () => o.candidates().some((s) => s.sessionId === sessionId()),
      (present) => {
        if (present || !sessionId()) return;
        setSessionId('');
        if (agent()) setAgent(false);
        else closePanel();
      },
    ),
  );

  return {
    agent,
    sessionId,
    chosen,
    picked,
    picker,
    setPicker,
    warn,
    sending,
    detail,
    setDetail,
    panelOpen,
    locked,
    candidates: o.candidates,
    setAgent,
    choose,
    toggle,
    openDrop,
    pick,
    moveRect,
    closePanel,
    escape,
    pageChanged,
    send,
  };
}

export type Picker = ReturnType<typeof createPicker>;
