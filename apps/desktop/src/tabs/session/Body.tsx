// 세션·터미널 탭 몸체(목업 10 세션·터미널 뷰). 붙기·떼기·다시 붙기·크기는 SessionController, 그리기는 term.ts다.
// - 되살린 탭은 처음 보일 때 붙고, session.openTab으로 생긴 탭과 고정된 세션의 탭은 보이지 않아도 바로 붙는다(계획 4.2절). pending 탭은 잰 크기로
//   처음 보일 때 만든다.
// - 되살린 탭의 세션이 이미 돌고 있으면(창을 다시 불러왔다) 보이지 않아도 붙는다. 붙지 않으면 앞 문서의 연결이 떠날 때 core가 그 세션을 끝낸다.
// - 앱이 끝나기 전에 뗀다(beforeQuit, spec/03 7.4절). 몸체가 사라질 때(탭 닫기) 뗀다.
import { isSfMono, loadSfMono, monoFamily } from '../../ui/monoFont';
import { onResize, useWindow } from '../../ui/windows';
import { listen } from '@tauri-apps/api/event';
import { createEffect, on as track, onCleanup, onMount, untrack, createSignal } from 'solid-js';
import { onAppSettings, readAppSettings } from '../../app_store/api';
import { DEFAULT_APP_SETTINGS } from '../../app_store/files';
import { insertion } from '@ergane/ui/mention';
import { hostOs, path as paths } from '@ergane/ui/platform';
import { attachSession, connOf, on, onReady, request } from '../../core/client';
import { nameOf, deviceOf, LOCAL, pathOf } from '../../core/ref';
import { uploadTemp } from '../../core/upload';
import { t } from '../../i18n';
import { toast } from '../../overlays';
import { beforeQuit } from '../../shell/quit';
import { findTab, isPinnedTab } from '../../state/actions';
import type { PendingSession, SessionTabData, Tab } from '../../state/model';
import { closeTab, focusTab, openedByUser, openNewSession, setTabData, state } from '../../state/store';
import { errorText, SessionController, type SessionSource } from './controller';
import { shellQuote, shellSyntax } from './drop';
import { attachNow, live, takeWaitingPaths } from './live';
import { claimSelectAll, releaseSelectAll } from './selectAll';
import { firstPrompt } from '../../screens/new-session/model';
import type { TermView } from './term';
import './session.css';

export type SessionKindId = 'session' | 'terminal';

function createSource(workspacePath: string, pending: PendingSession, shell: string | null): SessionSource {
  if ('shell' in pending) return { create: { workspacePath, kind: 'shell', ...(shell ? { shell } : {}) } };
  const { harness, model, effort, files } = pending;
  return {
    create: {
      workspacePath,
      kind: 'cli',
      harness,
      ...(model ? { model } : {}),
      ...(effort ? { effort } : {}),
      ...firstPrompt(harness, pending.prompt, (files ?? []).map(pathOf)),
    },
  };
}

export function SessionBody(props: {
  tab: Tab & { data: SessionTabData };
  visible: boolean;
  focused: boolean;
  kind: SessionKindId;
}) {
  let el!: HTMLDivElement;
  let pad!: HTMLDivElement;
  // 몸체는 탭 id마다 하나라 탭 id와 종류는 바뀌지 않는다.
  const tabId = untrack(() => props.tab.id);
  const kind = untrack(() => props.kind);
  let view: TermView | null = null;
  let ctl: SessionController | null = null;
  let disposed = false;
  const offs: (() => void)[] = [];

  const workspacePath = () => findTab(state, tabId)?.path ?? null;
  const pinned = () => isPinnedTab(state, props.tab);
  // 탭은 다른 기기의 워크스페이스로 옮기지 않는다.
  const device = untrack(() => deviceOf(workspacePath()));
  const platform = () => connOf(device).platform ?? {
    os: device === LOCAL ? hostOs : paths.isWindows(pathOf(workspacePath() ?? '')) ? 'windows' as const : 'macos' as const,
  };
  let startingShell: string | null | undefined;
  /** 이 기기에서 도는 세션이다. 다른 기기의 세션은 이 화면이 떠나도 끝나지 않는다(spec/03 7.4절). */
  const running = () => {
    const data = props.tab.data;
    if (device !== LOCAL || !('sessionId' in data)) return false;
    return !!state.sessions[workspacePath() ?? '']?.some((i) => i.sessionId === data.sessionId && i.running);
  };
  const sessionItem = () => {
    const path = workspacePath();
    const id = ctl?.sessionId;
    return path && id ? state.sessions[path]?.find((i) => i.sessionId === id) : undefined;
  };

  const win = useWindow();
  /** 터미널을 다 만들었다. 이때부터 자리의 크기를 따라간다. */
  const [built, setBuilt] = createSignal(false);
  onResize(
    () => (built() ? el : undefined),
    () => relayout(),
  );
  // 다른 창으로 옮겨졌다. 세션과의 연결은 그대로 두고 그리기만 새 창에 다시 건다.
  createEffect(
    track(
      win,
      () => {
        view?.moved();
        relayout();
      },
      { defer: true },
    ),
  );

  /** 설정 읽기·xterm 로딩이 끝나기 전에 사용자가 이 탭을 골랐다. 초기화가 끝나면 한 번 보낸다. */
  let selectPending = false;

  /** 그래픽 가속을 쓰는가(앱 설정, 바뀌면 열린 터미널도 따른다). */
  let gpu = true;

  /** 보이는지와 지금 창 크기를 컨트롤러에 알리고, 처음 보이면 붙는다. */
  const relayout = () => {
    if (!view || !ctl) return;
    const visible = props.visible;
    if (visible || !gpu) view.setWebgl(gpu);
    else view.parkWebgl();
    ctl.layout(visible, visible ? view.measure() : null);
    if (visible) ctl.start();
  };

  /**
   * Finder에서 Shift로 놓은 파일을 입력에 넣는다. 세션 탭은 파일마다 core가 첨부 저장소로 복사한 경로를(`attachment.import`), 폴더는
   * 그 경로를 `@경로`로 넣는다. 받는 즉시 입력 대기열에 자리를 잡아, 놓은 뒤 바로 친 키가 경로보다 먼저 들어가지 않게 한다.
   * 넣지 못한 파일이 있으면 그 안내를 돌려준다(끌어 놓기가 그 자리에 잠깐 띄운다).
   */
  async function dropFiles(dropped: string[], dirs: boolean[]): Promise<string | null> {
    if (!ctl) return null;
    // 원격 세션이면 이 기기의 파일을 그 기기로 올린 뒤 첨부로 넣는다(폴더와 터미널은 끌어 놓기가 거른다).
    const unique = [...new Set(dropped)];
    if (kind === 'terminal') {
      insertPaths(unique);
      return null;
    }
    const fill = ctl.reserve();
    const parts: string[] = [];
    let failed: string | null = null;
    try {
      const workspaceId = state.workspaces.find((w) => w.path === workspacePath())?.workspaceId;
      const cwd = sessionItem()?.cwd;
      for (const p of unique) {
        if (dirs[dropped.indexOf(p)]) {
          parts.push(insertion(p, cwd, sessionItem()?.model, true));
          continue;
        }
        try {
          if (!workspaceId) throw new Error(t('session.drop.noWorkspace'));
          const saved = (await request('attachment.import', { workspaceId, sessionId: ctl.sessionId ?? '', path: device === LOCAL ? p : await uploadTemp(device, p) })).path;
          parts.push(insertionOf(saved));
        } catch (e) {
          failed ??= t('session.drop.failed', [nameOf(p) || p, errorText(e)]);
        }
      }
    } finally {
      fill(parts.join(''));
    }
    focusTab(tabId);
    view?.focus();
    return failed;
  }

  /** 세션 입력에 넣는 경로는 그 기기 안의 경로다. */
  function insertionOf(path: string): string {
    const item = sessionItem();
    return insertion(pathOf(path), item?.cwd && pathOf(item.cwd), item?.model);
  }

  function insertPaths(paths: string[]): void {
    if (!ctl || !view) return;
    const unique = [...new Set(paths)];
    if (kind === 'terminal') {
      const syntax = shellSyntax(platform().os, sessionItem()?.shell ?? startingShell);
      ctl.input(unique.map((p) => shellQuote(pathOf(p), syntax)).join(' ') + ' ');
    }
    else {
      ctl.input(unique.map((p) => insertionOf(p)).join(''));
    }
    focusTab(tabId);
    view.focus();
  }

  /** 새 세션 화면에서 붙인 파일을 세션 id를 받은 뒤 그 세션의 첨부로 복사한다(spec/02 6.2절). 못 한 파일은 알리고 세션은 둔다. */
  async function importPicked(sessionId: string, paths: readonly string[]): Promise<void> {
    const workspaceId = state.workspaces.find((w) => w.path === workspacePath())?.workspaceId;
    for (const p of paths) {
      try {
        if (!workspaceId) throw new Error(t('session.drop.noWorkspace'));
        await request('attachment.import', { workspaceId, sessionId, path: p });
      } catch (e) {
        void toast({ kind: 'error', message: t('session.drop.failed', [nameOf(p) || p, errorText(e)]) });
      }
    }
  }

  onMount(() => {
    void (async () => {
      const settings = await readAppSettings().catch(() => DEFAULT_APP_SETTINGS);
      if (disposed) return;
      const data = props.tab.data;
      const path = workspacePath();
      let source: SessionSource;
      if ('sessionId' in data) source = { sessionId: data.sessionId };
      else if (path) {
        let shell = settings.terminal.shell;
        if ('shell' in data.pending && (device !== LOCAL || platform().os === 'windows')) {
          const list = await request('terminal.shells', {}, device).catch(() => undefined);
          if (disposed) return;
          if (list) {
            const selected = shell;
            const available = selected ? list.shells.find((s) => paths.equal(pathOf(s.path), selected)) : undefined;
            shell = available ? pathOf(available.path) : null;
            startingShell = shell ?? list.default;
          }
        }
        startingShell ??= shell;
        source = createSource(path, data.pending, shell);
      }
      else return;

      // xterm은 세션·터미널 탭이 처음 뜰 때 불러온다(앱 시작을 가볍게). 글꼴은 웹 글꼴을 다 건 뒤에 재야 칸 크기가 맞다.
      const { createTerm } = await import('./term');
      if (isSfMono(settings.font)) await loadSfMono();
      if (disposed) return;
      pad.style.fontSize = `${settings.terminal.fontSize}px`;
      pad.style.lineHeight = String(settings.terminal.lineHeight);
      gpu = settings.terminal.gpu !== false;
      const selectAll = () => view?.selectAll();
      offs.push(() => releaseSelectAll(selectAll));
      view = createTerm(el, {
        ptyPlatform: platform(),
        fontFamily: monoFamily(settings.font),
        fontSize: settings.terminal.fontSize,
        lineHeight: settings.terminal.lineHeight,
        onInput: (d) => ctl?.input(d),
        onReply: (d) => ctl?.reply(d),
        onKey: () => ctl?.keyFocus(),
        onFocus: () => claimSelectAll(selectAll),
        onBlur: () => {
          releaseSelectAll(selectAll);
          ctl?.blurred();
        },
        onRedraw: () => ctl?.redraw(),
      });
      offs.push(onReady((r) => {
        if (r.device === device) view?.setPtyPlatform(platform());
      }));
      // 앱 설정의 글꼴 크기·줄 높이가 바뀌면 열린 터미널도 다시 맞추고, 창 크기를 core에 다시 알린다.
      offs.push(
        onAppSettings((s) => {
          pad.style.fontSize = `${s.terminal.fontSize}px`;
          pad.style.lineHeight = String(s.terminal.lineHeight);
          view?.setFontSize(s.terminal.fontSize);
          view?.setLineHeight(s.terminal.lineHeight);
          const family = monoFamily(s.font);
          void (isSfMono(s.font) ? loadSfMono() : Promise.resolve(true)).then(() => {
            view?.setFontFamily(family);
            relayout();
          });
          gpu = s.terminal.gpu !== false;
          relayout();
        }),
      );
      ctl = new SessionController(
        {
          attachSession,
          input: (sessionId, dataBase64) => request('session.input', { sessionId, dataBase64 }),
          focus: (sessionId, cols, rows) => request('session.focus', { sessionId, cols, rows }),
          onReady: (fn) => onReady((r) => (r.device ?? LOCAL) === device && fn()),
          setTimeout: (fn, ms) => setTimeout(fn, ms),
          clearTimeout: (h) => clearTimeout(h as ReturnType<typeof setTimeout>),
        },
        view,
        source,
        {
          remote: device !== LOCAL,
          resume: 'sessionId' in data && openedByUser.delete(data.sessionId),
          assigned: (sessionId) => {
            // 탭 데이터를 바꾸면 pending이 사라지므로 붙인 파일을 먼저 잡는다.
            const picked = 'pending' in data && !('shell' in data.pending) ? data.pending.files : undefined;
            setTabData(tabId, { sessionId });
            if (picked) void importPicked(sessionId, [...picked]);
          },
          removed: () => closeTab(tabId),
          createFailed: (reason) => {
            // 첫 지시(첨부 경로 포함)를 잃지 않게 새 세션 화면에 그대로 돌려준다.
            closeTab(tabId);
            if ('pending' in data && !('shell' in data.pending)) {
              const { harness, model, effort, prompt, files } = data.pending;
              openNewSession({ workspacePath: path ?? undefined, prompt, harness, model, effort, files });
            }
            void toast({ kind: 'error', message: t('session.createFailed', [reason]) });
          },
        },
        {
          openFailed: (reason) => t('session.openFailed', [reason]),
          ended: t('session.ended'),
        },
      );
      const c = ctl;
      live.set(tabId, { tabId, kind, ctl: c, dropFiles, insertPaths });
      const waiting = c.sessionId ? takeWaitingPaths(c.sessionId) : undefined;
      if (waiting) insertPaths(waiting);
      offs.push(
        on('session.size', (p) => {
          if (p.sessionId === c.sessionId) c.onSize(p.cols, p.rows);
        }),
        beforeQuit(() => c.dispose()),
      );
      // 모니터가 바뀌었다(src-tauri/src/display.rs): 그래픽 가속 그림을 버리고 새로 만든다.
      const display = listen('display:changed', () => {
        view?.setWebgl(false);
        relayout();
      });
      offs.push(() => void display.then((f) => f()).catch(() => undefined));
      setBuilt(true);
      if ((c.sessionId && attachNow.delete(c.sessionId)) || pinned() || running()) c.start();
      relayout();
      if (props.focused) view.focus();
      // 초기화 중에 고른 탭이 아직 보이고 초점이 있으면 그 선택을 이제 보낸다(그 사이 떠났으면 버린다).
      if (selectPending && props.focused && props.visible) c.selected();
      selectPending = false;
    })();
  });

  createEffect(track(() => props.visible, () => relayout(), { defer: true }));
  // 되살린 탭은 세션 목록보다 먼저 뜬다. 고정된 세션임을 알게 되면 보이지 않아도 붙는다(spec/02 2.2절).
  createEffect(track(() => pinned() || running(), (on) => on && ctl?.start(), { defer: true }));
  // core 연결이 끊기면 다시 붙어 새 snapshot을 그릴 때까지 입력을 보내지 않는다.
  createEffect(
    track(
      () => connOf(device).state,
      (s) => {
        if (s !== 'ready') ctl?.connectionLost();
      },
    ),
  );
  createEffect(
    track(
      () => props.focused,
      (focused) => {
        if (!focused) {
          selectPending = false;
          return;
        }
        if (!view || !ctl) {
          selectPending = true;
          return;
        }
        view.focus();
        // 사용자가 탭을 골랐다: 크기를 잰 뒤 session.focus를 보내 미확인을 풀고 이 화면이 PTY 크기 주인이 되게 한다.
        relayout();
        ctl.selected();
      },
      { defer: true },
    ),
  );

  onCleanup(() => {
    disposed = true;
    offs.forEach((off) => off());
    if (live.get(tabId)?.ctl === ctl) live.delete(tabId);
    void ctl?.dispose();
    view?.dispose();
  });

  return (
    <div class="sterm" data-session-tab={tabId} onPointerDown={() => ctl?.pointerFocus()}>
      <div class="sterm-pad" ref={pad} data-probe={`tab.${kind}.term`}>
        <div class="sterm-xterm" ref={el} />
      </div>
    </div>
  );
}
