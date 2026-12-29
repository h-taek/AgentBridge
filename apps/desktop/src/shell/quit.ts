// 창 닫기 확인(spec/02 2.2절)의 화면 쪽. 백엔드 종료 훅(src-tauri/src/quit.rs)의 규약을 쓴다.
// - 뜨면 quit_generation으로 이 문서의 세대를 받아 quit_set_guard(true, 세대)로 가드를 건다. 문서 load 뒤 세대를 다시 읽어
//   달라졌으면(커밋 처리보다 앞서 받은 세대) 다시 건다.
// - quit:requested {id, reason}을 받으면 곧바로 quit_ack. false(마감 지남)면 확인 창 없이 가드만 다시 건다.
// - 앱 설정 '닫기 전 확인'이 켜져 있고 모은 quitItem이 있거나, 저장 못 한 수정(discardItem)이 있으면(설정과 상관없이)
//   확인 창. 취소면 quit_cancel, 닫기면 beforeQuit 처리기와 미뤄 둔 창 상태 저장을 마친 뒤 quit_continue. 설정이 꺼져 있어도 가드는 건다(세션 탭 detach를 마친 뒤 끝내야 한다, spec/03 7.4절).
import { listen } from '@tauri-apps/api/event';
import { readAppSettings } from '../app_store/api';
import { documentGeneration, rememberGeneration } from '../documentGeneration';
import { call } from '../invoke';
import { flushSave, state } from '../state/store';
import { collectDiscardLines, collectQuitLines, confirmClosing, settleBeforeClose } from './actions';

/**
 * 끝내기 전에 기다릴 처리기(세션 탭의 detach 등)에 주는 시간. 넘으면 기다리지 않고 끝낸다.
 * core는 detach 뒤 PTY를 SIGTERM하고 3초까지 기다려 정리하므로 그보다 넉넉히 둔다.
 */
export const BEFORE_QUIT_LIMIT_MS = 10_000;

const handlers = new Set<() => Promise<void>>();

/** 앱이 끝나기 전에 마칠 일을 건다(세션 탭이 detach를 건다). 돌려받은 함수로 뗀다. */
export function beforeQuit(fn: () => Promise<void>): () => void {
  handlers.add(fn);
  return () => handlers.delete(fn);
}

export async function runBeforeQuit(): Promise<void> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const all = Promise.allSettled([...handlers].map((fn) => fn()));
  await Promise.race([all, new Promise((r) => (timer = setTimeout(r, BEFORE_QUIT_LIMIT_MS)))]);
  clearTimeout(timer);
}

export interface QuitBackend {
  generation(): Promise<number>;
  setGuard(enabled: boolean, generation: number): Promise<boolean>;
  ack(id: number): Promise<boolean>;
  cancel(id: number): Promise<void>;
  proceed(id: number): Promise<void>;
  onRequested(fn: (id: number) => void): Promise<() => void>;
}

const tauriBackend: QuitBackend = {
  generation: () => call<number>('quit_generation'),
  setGuard: (enabled, generation) => call<boolean>('quit_set_guard', { enabled, generation }),
  ack: (id) => call<boolean>('quit_ack', { id }),
  cancel: (id) => call('quit_cancel', { id }),
  proceed: (id) => call('quit_continue', { id }),
  onRequested: (fn) => listen<{ id: number }>('quit:requested', (e) => fn(e.payload.id)),
};

/** 확인할지와 무엇을 물을지. 기본은 앱 설정과 열린 탭 전부의 quitItem. */
export interface QuitPrompt {
  ask(): Promise<boolean>;
}

const defaultPrompt: QuitPrompt = {
  async ask() {
    let enabled = true;
    try {
      enabled = (await readAppSettings()).confirmClose;
    } catch {
      // 못 읽으면 켠 것으로 본다.
    }
    const tabs = state.workspaces.flatMap((w) => Object.values(w.groups).flatMap((g) => g.tabs));
    // 저장 못 한 수정은 설정과 상관없이 묻는다.
    const discards = await collectDiscardLines(tabs);
    if (!(await confirmClosing(enabled ? await collectQuitLines(tabs) : [], discards))) return false;
    return settleBeforeClose(tabs, discards, 'proceed');
  },
};

/** 가드를 걸고 종료 요청을 받는다. 공통 틀이 한 번 부른다. */
export function startQuitGuard(backend: QuitBackend = tauriBackend, prompt: QuitPrompt = defaultPrompt, doc: Document = document): () => void {
  // 웹 페이지 웹뷰·화면 스트림 시작이 싣는 이 문서의 세대를 앱 시작 때 읽어 둔다.
  void documentGeneration().catch(() => undefined);
  let generation = -1;
  let asking: number | null = null;
  let stopped = false;

  const arm = async (): Promise<void> => {
    for (let attempt = 0; attempt < 2; attempt++) {
      generation = await backend.generation();
      // 로드 뒤 다시 확인한 세대가 웹 페이지 웹뷰·화면 스트림 시작이 싣는 세대가 된다(커밋 전에 읽은 낡은 값을 고친다).
      rememberGeneration(generation);
      if (await backend.setGuard(true, generation)) return;
    }
  };
  const recheck = async () => {
    if ((await backend.generation()) !== generation) await arm();
  };

  const onRequested = async (id: number) => {
    if (stopped) return;
    if (!(await backend.ack(id))) {
      // 마감이 지나 백엔드가 대기를 버리고 가드를 껐다. 확인 창은 띄우지 않고 가드만 다시 건다.
      await arm();
      return;
    }
    // 확인 창이 떠 있는 동안 같은 요청이 다시 오면(같은 id) ack만 하고 둔다.
    if (asking === id) return;
    asking = id;
    try {
      if (!(await prompt.ask())) {
        await backend.cancel(id);
        return;
      }
      await runBeforeQuit();
      await flushSave();
      await backend.proceed(id);
    } finally {
      if (asking === id) asking = null;
    }
  };

  void arm().catch(() => undefined);
  const onLoad = () => void recheck().catch(() => undefined);
  if (doc.readyState === 'complete') queueMicrotask(onLoad);
  else doc.defaultView?.addEventListener('load', onLoad, { once: true });
  const unlisten = backend.onRequested((id) => void onRequested(id).catch(() => undefined));
  return () => {
    stopped = true;
    doc.defaultView?.removeEventListener('load', onLoad);
    void unlisten.then((off) => off());
  };
}
