// 떼어 낸 새 창(spec/02 6.1절, 목업 18). 상태의 `windows`를 따라 창을 열고 닫고, 창마다 제목 줄 · 탭 줄 · 내용을 그린다.
// 창은 이 문서가 `window.open`으로 연 빈 문서이고(ui/windows.ts), 만들고 없애는 일은 백엔드가 한다(src-tauri/src/windows.rs).
import { listen } from '@tauri-apps/api/event';
import { hostOs } from '@ergane/ui/platform';
import { Show, createEffect, createRoot, on, onCleanup } from 'solid-js';
import { render } from 'solid-js/web';
import { AppError, call } from '../invoke';
import { t } from '../i18n';
import { toast } from '../overlays';
import { OverlayHost } from '../overlays/host';
import { findWorkspace, viewAt, type ViewRef } from '../state/actions';
import type { WindowBounds } from '../state/model';
import { closeWindow, setFocusWindow, setWindowBounds, state } from '../state/store';
import { getTabKind } from '../tabs/registry';
import { WindowContext, addWindow, everyWindow, removeWindow, type AppWindow, type WindowId } from '../ui/windows';
import { raiseWindow } from './raise';
import { Area, LayoutView } from './Stage';
import { prepareDocument } from './windowDocument';
import { applyZoomTo } from './zoom';
import { WindowControls } from './WindowControls';

/** 앞서 닫힌 같은 이름의 창이 아직 남아 있으면 기다린다(창을 다시 불러온 직후). */
const RETRY_MS = 100;
const RETRIES = 30;
/** 끄는 동안 쏟아지는 창 자리 알림을 묶는 시간. */
const BOUNDS_QUIET = 200;

interface Open {
  /** 지금 그린 문서. */
  doc?: Document;
  dispose?: () => void;
}
const open = new Map<string, Open>();
/** 표가 하나뿐이라 창은 차례로 연다. */
let opening: Promise<void> = Promise.resolve();

const label = (id: string) => `win-${id}`;

async function prepare(id: string, bounds: WindowBounds | null): Promise<string> {
  for (let n = 0; ; n++) {
    try {
      return await call<string>('window_prepare', { id, bounds });
    } catch (e) {
      if (n >= RETRIES || !(e instanceof AppError) || e.kind !== 'conflict') throw e;
      await new Promise((r) => setTimeout(r, RETRY_MS));
    }
  }
}

const handles = new Map<string, AppWindow>();

async function openOne(id: string, bounds: WindowBounds | null): Promise<void> {
  if (!open.has(id)) return;
  try {
    const token = await prepare(id, bounds);
    // 그 사이 탭이 돌아가 창이 필요 없어졌다.
    if (!open.has(id)) return;
    const w = window.open(`about:blank#${token}`) as AppWindow | null;
    if (!w) throw new Error('window.open');
    handles.set(id, w);
  } catch (e) {
    console.warn('[새 창]', e);
    void toast({ kind: 'error', message: t('shell.window.openFailed') });
    closeWindow(id);
  }
}

/** 새 창의 문서가 다 떴다. 여는 동안 빈 문서가 한 번 바뀔 수 있어, 그린 문서가 지금 문서가 아니면 다시 그린다. */
async function mount(id: string): Promise<void> {
  const entry = open.get(id);
  const w = handles.get(id);
  if (!entry || !w || entry.doc === w.document) return;
  entry.dispose?.();
  entry.dispose = undefined;
  const doc = (entry.doc = w.document);
  const page = prepareDocument(w);
  // 스타일과 배율을 맞춘 뒤 탭을 들인다. 들인 뒤에 바뀌면 터미널이 글자 그림을 다시 만들어 크기와 굵기가 튄다.
  await Promise.all([page.styled, applyZoomTo(label(id))]);
  if (open.get(id) !== entry || entry.doc !== doc || w.document !== doc) return page.dispose();
  addWindow(id, w);
  const off = createRoot((dispose) => {
    const undo = render(
      () => (
        <WindowContext.Provider value={() => w}>
          <Root id={id} />
        </WindowContext.Provider>
      ),
      page.root,
    );
    onCleanup(undo);
    return dispose;
  });
  entry.dispose = () => {
    off();
    removeWindow(id);
    page.dispose();
  };
  if (state.focusWindow === id) raiseWindow(id);
}

function close(id: string): void {
  open.get(id)?.dispose?.();
  open.delete(id);
  handles.delete(id);
  void call('window_close', { id }).catch(() => undefined);
}

/** 상태의 새 창을 따라간다. 공통 틀이 한 번 부른다. */
export function startWindows(): () => void {
  return createRoot((dispose) => {
    /** macOS가 마지막으로 알린 초점 창. */
    let native: WindowId = null;
    // 닫힌 창은 탭 몸체가 다른 창으로 옮겨진 뒤(렌더 효과가 모두 돈 뒤)에 치운다.
    createEffect(() => {
      const ids = state.windows.map((w) => w.id);
      for (const id of [...open.keys()]) if (!ids.includes(id)) close(id);
      for (const id of ids) {
        if (open.has(id)) continue;
        open.set(id, {});
        const bounds = state.windows.find((w) => w.id === id)!.bounds;
        opening = opening.then(() => openOne(id, bounds && { ...bounds }));
      }
    });
    // 다른 창의 탭이나 화면을 골랐으면 그 창을 앞에 둔다. 초점이 있던 창이 닫힌 것이면 다음 창은 macOS가 고른다.
    createEffect(
      on(
        () => state.focusWindow,
        (id, prev) => {
          if (id === native || (id === null && prev && !open.has(prev))) return;
          native = id;
          raiseWindow(id);
        },
        { defer: true },
      ),
    );
    // 누른 창이 곧 초점 창이다. macOS의 알림보다 먼저 와야 누른 자리에서 연 메뉴가 그 창에 뜬다.
    const offPointer = everyWindow((w, id) => {
      const onDown = () => {
        if (state.focusWindow === id) return;
        native = id;
        setFocusWindow(id);
      };
      w.addEventListener('pointerdown', onDown, true);
      return () => w.removeEventListener('pointerdown', onDown, true);
    });

    const moved = new Map<string, WindowBounds>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const keep = () => {
      timer = undefined;
      for (const [id, bounds] of moved) setWindowBounds(id, bounds);
      moved.clear();
    };
    const offs = [
      listen<{ id: string }>('window:loaded', (e) => void mount(e.payload.id)),
      listen<{ id: WindowId }>('window:focused', (e) => {
        native = e.payload.id;
        setFocusWindow(native);
      }),
      listen<{ id: string }>('window:close-requested', (e) => closeWindow(e.payload.id)),
      listen<{ id: string } & WindowBounds>('window:bounds', ({ payload: { id, x, y, width, height } }) => {
        moved.set(id, { x, y, width, height });
        timer ??= setTimeout(keep, BOUNDS_QUIET);
      }),
    ];
    onCleanup(() => {
      clearTimeout(timer);
      offPointer();
      for (const off of offs) void off.then((f) => f()).catch(() => undefined);
    });
    return dispose;
  });
}

// ─── 새 창의 화면 ───

function Root(props: { id: string }) {
  // 창이 상태에서 빠지는 갱신에서도 읽을 수 있게 처음 값을 쥔다. 새 창이 묶인 프로젝트는 바뀌지 않는다.
  const view: ViewRef = { path: state.windows.find((w) => w.id === props.id)?.path ?? '', window: props.id };
  const w = () => viewAt(state, view);
  const title = () => {
    const x = w();
    const g = x?.groups[x.focusGroupId];
    const tab = g?.tabs.find((y) => y.id === g.activeTabId);
    const name = tab && (getTabKind(tab.kind)?.title(tab as never) ?? tab.title);
    return [findWorkspace(state, view.path)?.title, name].filter(Boolean).join(' — ');
  };
  createEffect(() => void call('window_set_title', { id: props.id, title: title() }).catch(() => undefined));
  return (
    <div class="shell detached" data-probe="shell.window" data-window={props.id}>
      <div
        class="wtitle"
        data-probe="shell.window.title"
        data-tauri-drag-region={hostOs === 'windows' ? '' : undefined}
        onMouseDown={(e) => {
          if (hostOs === 'windows' || e.button !== 0 || e.detail !== 1) return;
          e.preventDefault();
          void call('window_drag', { id: props.id }).catch(() => undefined);
        }}
        onDblClick={() => {
          if (hostOs === 'macos') void call('window_toggle_zoom', { id: props.id }).catch(() => undefined);
        }}
      >
        <span data-tauri-drag-region={hostOs === 'windows' ? '' : undefined}>{title()}</span>
        <WindowControls window={props.id} />
      </div>
      <div class="center">
        <div class="layer">
          <Area window={props.id}>
            <div class="stage" data-probe="shell.stage">
              <section class="card" data-probe="shell.card" data-workspace={view.path}>
                <div class="groups">
                  <Show when={w()}>
                    <LayoutView view={view} node={w()!.layout} at={[]} />
                  </Show>
                </div>
              </section>
            </div>
          </Area>
        </div>
      </div>
      <OverlayHost window={props.id} />
    </div>
  );
}
