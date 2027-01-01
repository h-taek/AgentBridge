// 새 세션 화면(spec/02 6.2절, 목업 03). 폴더를 고르고 하니스·모델·추론 강도를 골라 첫 지시를 보내 세션을 시작한다.
// 열린 워크스페이스가 없을 때 가운데에 오는 시작 화면이기도 하다. 탭바가 없다.
import { For, Show, createComputed, createEffect, createMemo, createRoot, createSignal, onCleanup, onMount, untrack } from 'solid-js';
import { unwrap } from 'solid-js/store';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { readAppSettings } from '../../app_store/api';
import { on } from '../../core/client';
import { online } from '../../core/devices';
import { readRef, deviceOf, LOCAL } from '../../core/ref';
import { uploadTemp } from '../../core/upload';
import { isNoFolder, scratchpadPath } from '../../shell/scratchpad';
import { t } from '../../i18n';
import { toast } from '../../overlays';
import { basename } from '../../state/actions';
import { clearNewSessionDraft, openWorkspace, setCenter, setNewSessionFolder, startSession, state } from '../../state/store';
import { Chevron } from '../../ui/chevron';
import { StatusDot } from '../../ui/dot';
import type { NewSessionDraft } from '../../state/model';
import { HostMark } from '../../ui/HostMark';
import { Icon } from '../../ui/icons';
import { loadCatalog, stillMissing } from './catalog';
import { canRestoreInto, composerEmpty, noteSubmission, watchCreate, watching, whenFree } from './created';
import {
  attach,
  busy,
  clearDraft,
  detach,
  files,
  harness,
  prompt,
  replacePrompt,
  setBusy,
  setEffortPick,
  setHarness,
  setModelPick,
  setPrompt,
} from './draft';
import { Floor } from './Floor';
import { formatSize, harnessName, runSubmit, type SubmitDeps } from './model';
import { currentPick, effortLabel, openFolderPicker, openModelPicker, pickedDevice } from './Pickers';
import { Snow } from './Snow';
import './new-session.css';

/** 워크스페이스 id가 정해질 때까지 기다린다. 막혀서 닫혔거나(목록에서 사라짐) 시한을 넘기면 null. */
const WORKSPACE_WAIT_MS = 30_000;
function waitWorkspaceId(path: string): Promise<string | null> {
  return new Promise((resolve) => {
    createRoot((dispose) => {
      const done = (id: string | null) => {
        clearTimeout(timer);
        dispose();
        resolve(id);
      };
      const timer = setTimeout(() => done(null), WORKSPACE_WAIT_MS);
      createEffect(() => {
        const w = state.workspaces.find((x) => x.path === path);
        if (!w) done(null);
        else if (w.workspaceId) done(w.workspaceId);
      });
    });
  });
}

const deps: SubmitDeps = {
  isOpen: (path) => state.workspaces.some((w) => w.path === path),
  // 새 폴더도 세션 탭이 생길 때까지 이 화면에 남는다(실패하면 글과 파일이 그대로 있다). 열어 둔 폴더는 실패해도 닫지 않는다.
  openWorkspace: (path) => openWorkspace(path, { stay: true }),
  workspaceId: waitWorkspaceId,
  startSession,
};

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/**
 * 쓰는 폴더: 고른 폴더(store가 쥐고 있다), 고르지 않았으면 '폴더 없음'(spec/02 2.9·6.2절). 새 작성(openNewSession)이 고른 폴더를
 * 비우므로 앞서 쓴 폴더가 따라오지 않는다.
 */
const folder = () => state.newSessionFolder ?? scratchpadPath();
/** 폴더 칸·제목에 쓸 이름. '폴더 없음'은 제목에 넣지 않는다. */
const folderName = (path: string) => (isNoFolder(path) ? t('shell.noFolder') : basename(path));

/**
 * 작성 중인 폴더. 받아 둔 초안이 없을 때의 `state.newSessionFolder`를 늘 따라 둔다. 늦게 온 생성 실패의 되돌림이
 * openNewSession으로 폴더를 바꿔 놓았을 때, 쓰던 글을 지키기로 하면 이 폴더로 돌려놓는다.
 */
let writingFolder: string | null = null;
createRoot(() => {
  createComputed(() => {
    const f = state.newSessionFolder;
    if (state.newSessionDraft === null) writingFolder = f;
  });
});

const MAX_INPUT_HEIGHT = 240;
/** 한 줄일 때 입력 칸 높이(new-session.css `.ns .box textarea`의 height). */
const ONE_LINE_HEIGHT = 38;

export function NewSession() {
  let col!: HTMLDivElement;
  let box!: HTMLDivElement;
  let text!: HTMLTextAreaElement;
  let filesEl!: HTMLDivElement;
  const [snow, setSnow] = createSignal(false);
  const [filesH, setFilesH] = createSignal(0);
  const [grow, setGrow] = createSignal(0);

  const canSend = () => !busy() && !watching() && folder() !== null && online(pickedDevice()) && (prompt().trim() !== '' || files().length > 0);

  // 고른 폴더의 기기가 바뀌면 그 기기의 하니스와 모델을 받는다.
  const ready = createMemo(() => (online(pickedDevice()) ? pickedDevice() : null));
  createEffect(() => {
    const device = ready();
    if (device !== null) void loadCatalog(device);
  });

  onMount(() => {
    text.focus();
    void readAppSettings()
      .then((s) => setSnow(s.appearance.snow))
      .catch(() => undefined);
    const off = on('settings.changed', (_p, _epoch, device = LOCAL) => {
      if (device === pickedDevice()) void loadCatalog(device);
    });
    const ro = new ResizeObserver(() => setFilesH(filesEl.offsetHeight));
    ro.observe(filesEl);
    onCleanup(() => {
      off();
      ro.disconnect();
    });
  });

  // 세션 만들기 실패의 되돌림: 하니스·모델·effort와 첫 지시를 채운다. 첫 지시에는 이미 저장한 파일의 @경로가 들어 있어 파일 이름표는 비운다.
  const restore = (d: NewSessionDraft) => {
    if (d.harness !== undefined) setHarness(d.harness);
    setModelPick(d.model ?? null);
    setEffortPick(d.effort ?? null);
    if (d.prompt !== undefined) replacePrompt(d.prompt, d.files);
    if (d.workspacePath !== undefined) setNewSessionFolder(d.workspacePath);
  };

  /** 지금 쓰는 글을 지키고 되돌리기를 알림 동작으로 남긴다. */
  const askRestore = (draft: NewSessionDraft) => {
    void toast({
      kind: 'warn',
      message: t('newSession.restore.message'),
      actions: [{ id: 'restore', label: t('newSession.restore.action') }],
    }).then((id) => {
      if (id === 'restore') pressRestore(draft);
    });
  };

  // '지시 되돌리기'를 눌렀다. 제출 중이면(잠금 동안) 그 제출의 글·첨부를 바꾸지 않도록 끝난 뒤로 미룬다. 끝나고 칸이 비었으면
  // (제출이 성공했다) 그때 채우고, 글이 남아 있으면(제출이 실패했다) 그 글을 지키고 다시 알린다.
  const pressRestore = (draft: NewSessionDraft) => {
    if (!busy() && !watching()) {
      restore(draft);
      return;
    }
    whenFree(
      () => busy() || watching(),
      () => {
        if (composerEmpty({ prompt: prompt(), files: files().map((f) => f.id) })) restore(draft);
        else askRestore(draft);
      },
    );
  };

  // 이슈 작업 시작·세션 만들기 실패의 되돌림 등이 넘긴 내용을 입력 칸과 고르기에 채운다(폴더는 openNewSession이 정했다).
  // 받은 뒤에는 비워 같은 내용을 다시 채울 수 있게 한다.
  createEffect(() => {
    const d = state.newSessionDraft;
    if (!d) return;
    untrack(() => {
      const draft = { ...unwrap(d) };
      if (draft.harness === undefined) {
        if (draft.prompt !== undefined) setPrompt(draft.prompt);
      } else if (canRestoreInto({ prompt: prompt(), files: files().map((f) => f.id) })) {
        restore(draft);
      } else {
        // 늦게 온 실패: 지금 다른 글을 쓰는 중이라 덮지 않는다. 폴더도 쓰던 폴더로 돌려놓고, 되돌리기는 알림 동작으로 남긴다.
        setNewSessionFolder(writingFolder);
        askRestore(draft);
      }
      queueMicrotask(clearNewSessionDraft);
    });
  });

  // 여러 줄이면 입력 칸이 아래로 늘어나고, 늘어난 만큼 고르기 줄을 내린다(.box-wrap은 위 끝을 고정).
  createEffect(() => {
    prompt();
    text.style.height = 'auto';
    const full = text.scrollHeight;
    const h = Math.min(full, MAX_INPUT_HEIGHT);
    text.style.height = `${h}px`;
    // 배율 때문에 생기는 소수점 차이로 막대가 뜨지 않게, 최대 높이를 넘을 때만 스크롤한다.
    text.style.overflowY = full > MAX_INPUT_HEIGHT ? 'auto' : 'hidden';
    setGrow(Math.max(0, h - ONE_LINE_HEIGHT));
  });

  const submit = async () => {
    const target = folder();
    if (!target || !canSend()) return;
    // 첫 await 전에 잠그고 그때의 값을 잡는다: 설치 재조회 중 다시 눌러도 같은 첫 지시로 탭이 둘 열리지 않는다.
    setBusy(true);
    const chosen = harness();
    const device = deviceOf(target);
    const pick = currentPick();
    const submitted = prompt();
    const sent = files();
    const sentIds = sent.map((f) => f.id).join();
    try {
      if (await stillMissing(chosen, device)) {
        void toast({ kind: 'error', message: t('newSession.err.missingHarness', [harnessName(chosen)]) });
        return;
      }
      // 이 기기의 파일은 그 기기의 임시 폴더로 올린 뒤 그 경로로 붙인다.
      const paths = await Promise.all(
        sent.map((f) => (deviceOf(f.path) === device ? f.path : uploadTemp(device, f.path))),
      );
      const result = await runSubmit(deps, {
        folder: target,
        text: submitted,
        files: paths,
        harness: chosen,
        model: pick.model?.id,
        effort: pick.effort,
      });
      if (result.ok) {
        // 글과 파일은 이 제출의 session.create가 성공한 뒤에만, 그 사이 바뀌지 않았을 때 비운다.
        // 실패하면 세션 탭이 닫히고 되돌림이 이 화면을 다시 채운다.
        noteSubmission({ prompt: submitted, files: sent.map((f) => f.id) });
        watchCreate(result.tabId, () => {
          if (prompt() === submitted && files().map((f) => f.id).join() === sentIds) clearDraft();
          if (state.newSessionFolder === target) setNewSessionFolder(null);
        });
      } else {
        void toast({ kind: 'error', message: t('newSession.err.workspace', [result.message]) });
      }
    } catch (e) {
      void toast({ kind: 'error', message: errorText(e) });
    } finally {
      setBusy(false);
    }
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== 'Enter' || e.shiftKey || e.isComposing || e.keyCode === 229) return;
    e.preventDefault();
    void submit();
  };

  // '+': 시스템 파일 고르기 창. 원래 경로를 받는다(spec/02 6.2절).
  const pickFiles = async () => {
    try {
      const picked = await openDialog({ multiple: true, directory: false });
      if (picked && picked.length > 0) await attach(picked.map(readRef));
    } catch (e) {
      void toast({ kind: 'error', message: errorText(e) });
    }
  };

  return (
    <div ref={col} class="ns-col" data-probe="new-session.root">
      {/* 보드는 탭 화면의 홈 탭에 있다. 홈은 열린 워크스페이스가 있어야 보이므로 그때만 단추를 둔다. */}
      <Show when={state.workspaces.length > 0}>
        <button type="button" class="ns-board-btn" data-probe="new-session.board" onClick={() => setCenter('home')}>
          {t('newSession.board')}
        </button>
      </Show>
      <main class="ns" style={{ '--ns-grow': `${grow()}px` }}>
        <h2>{folder() && !isNoFolder(folder()!) ? t('newSession.title', [basename(folder()!)]) : t('newSession.titleNone')}</h2>
        <div class="box-wrap" style={{ height: `${58 + filesH()}px` }}>
          <div ref={box} class="box" classList={{ 'has-files': files().length > 0 }} data-probe="new-session.input">
            <div class="row1">
              <button type="button" class="ib" title={t('newSession.attach')} onClick={() => void pickFiles()}>
                <Icon name="plus" />
              </button>
              <textarea
                ref={text}
                rows={1}
                spellcheck={false}
                placeholder={t('newSession.input.placeholder')}
                value={prompt()}
                onInput={(e) => setPrompt(e.currentTarget.value)}
                onKeyDown={onKeyDown}
                data-probe="new-session.input.text"
              />
              <button type="button" class="send" title={t('newSession.send')} disabled={!canSend()} onClick={() => void submit()} data-probe="new-session.send">
                <svg class="i" width="18" height="18" viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M12 19V5M6 11l6-6 6 6" />
                </svg>
              </button>
            </div>
            <div ref={filesEl} class="files">
              <For each={files()}>
                {(f) => (
                  <span class="chip" data-probe="new-session.chip">
                    <Show when={f.preview} fallback={<span class="fic"><Icon name="file" /></span>}>
                      <img class="thumb" src={f.preview} alt="" />
                    </Show>
                    <span class="t">
                      <b>{f.name}</b>
                      <em>
                        {f.preview ? t('newSession.attach.image') : t('newSession.attach.file')}
                        {f.size !== null ? ` · ${formatSize(f.size)}` : ''}
                      </em>
                    </span>
                    <button type="button" class="x" title={t('newSession.attach.remove')} onClick={() => detach(f.id)}>
                      <Icon name="x" />
                    </button>
                  </span>
                )}
              </For>
            </div>
          </div>
        </div>
        <div class="opts" data-probe="new-session.opts">
          <button
            type="button"
            class="pick"
            title={t('newSession.folder')}
            data-probe="new-session.pick"
            onClick={(e) => openFolderPicker(e.currentTarget.getBoundingClientRect(), setNewSessionFolder)}
          >
            <Icon name="folder" />
            <span>{folder() ? folderName(folder()!) : t('newSession.folder.none')}</span>
            <HostMark at={folder() ?? ''} />
            <Chevron dir="down" kind="dropdown" />
          </button>
          <span class="sp" />
          <button
            type="button"
            class="pick"
            title={t('newSession.model.title')}
            data-probe="new-session.pick"
            onClick={(e) => openModelPicker(e.currentTarget.getBoundingClientRect())}
          >
            <StatusDot harness={harness()} activity="idle" size={14} />
            <span>
              {harnessName(harness())}
              <Show when={currentPick().model}>{(m) => ` ${m().id}`}</Show>
            </span>
            <Show when={currentPick().model} fallback={<em>{t('newSession.model.default')}</em>}>
              <Show when={currentPick().effort}>{(e) => <em>{effortLabel(e())}</em>}</Show>
            </Show>
            <Chevron dir="down" kind="dropdown" />
          </button>
        </div>
      </main>
      <Show when={snow()}>
        <Snow host={() => col} box={() => box} />
      </Show>
      <Floor />
    </div>
  );
}
