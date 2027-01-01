// 작업 공간 구성(spec/02 6.1절). 워크스페이스마다 레포 폴더가 기본 뿌리이고, 더한 폴더와 섹션은 core 저장 폴더의
// `workspaces/<워크스페이스 id>/layout.json`(spec/03 6.3절)에 둔다. 사용자와 에이전트도 그 파일을 고치므로 바뀔 때마다 다시 읽고,
// 형식이 틀린 동안에는 마지막으로 읽은 구성을 쓴다. 열린 워크스페이스 전부의 뿌리 · 뿌리 밖 항목 · 구성 파일을 백엔드에 알린다
// (`fs_watch_set` — 감시 대상과 이름 찾기 범위).
import { createEffect, createRoot, onCleanup, untrack } from 'solid-js';
import { createStore, reconcile } from 'solid-js/store';
import { t } from '../../i18n';
import { AppError } from '../../invoke';
import { toast } from '../../overlays';
import { state } from '../../state/store';
import { onHostReady } from '../../core/devices';
import { joinRef, deviceOf, splitRef } from '../../core/ref';
import { scratchpadPath } from '../../shell/scratchpad';
import {
  fsCreate,
  fsRead,
  fsWatchSet,
  fsWrite,
  generationChanged,
  isGenerationError,
  onFsChanges,
  queueRegistration,
  rescan,
  resetGeneration,
} from './api';
import {
  EMPTY,
  EMPTY_TEXT,
  layoutText,
  parseLayout,
  resolveLayout,
  withFolders,
  withMoved,
  withoutFolder,
  type Layout,
  type Section,
} from './layout';
import { isUnder, parentOf } from './tree';

const [layouts, setLayouts] = createStore<Record<string, Layout | undefined>>({});
const layoutOf = (workspacePath: string): Layout => layouts[workspacePath] ?? EMPTY;

/** 워크스페이스의 뿌리. 레포 폴더가 늘 첫 뿌리다. */
export function rootsOf(workspacePath: string): string[] {
  return [workspacePath, ...layoutOf(workspacePath).folders];
}

export const sectionsOf = (workspacePath: string): readonly Section[] => layoutOf(workspacePath).sections;

/** 뿌리 밖에서 섹션에 넣은 항목. */
export function outsideItems(workspacePath: string): string[] {
  const roots = rootsOf(workspacePath);
  return sectionsOf(workspacePath).flatMap((s) => s.items.filter((i) => !roots.some((r) => isUnder(i, r))));
}

/** 구성 파일의 경로. core에 아직 붙지 않아 저장 폴더나 워크스페이스 id를 모르면 null. */
export function layoutPath(workspacePath: string): string | null {
  const id = state.workspaces.find((w) => w.path === workspacePath)?.workspaceId;
  const pad = scratchpadPath(deviceOf(workspacePath));
  return id && pad ? joinRef(parentOf(pad), 'workspaces', splitRef(id).path, 'layout.json') : null;
}

const text = (e: unknown) => (e instanceof Error ? e.message : String(e));
const kindOf = (e: unknown) => (e instanceof AppError ? e.kind : '');

/** 디스크의 구성 파일. 없으면 version이 null이고 글은 빈 구성이다. */
async function readFile(path: string): Promise<{ content: string; version: string | null }> {
  try {
    const r = await fsRead(path);
    return { content: r.content ?? '', version: r.version };
  } catch (e) {
    if (kindOf(e) === 'not-found') return { content: EMPTY_TEXT, version: null };
    throw e;
  }
}

/** 워크스페이스마다 알린 틀린 파일의 버전. 같은 내용을 두 번 알리지 않는다. */
const told = new Map<string, string | null>();
const show = (workspacePath: string, content: string) =>
  setLayouts(workspacePath, reconcile(resolveLayout(workspacePath, parseLayout(content))));

/** 구성 파일을 다시 읽는다. 형식이 틀리면 알리고 마지막으로 읽은 구성을 둔다. */
async function reread(workspacePath: string): Promise<void> {
  const path = untrack(() => layoutPath(workspacePath));
  if (!path) return;
  // 읽지 못한 것(원격이 끊김 등)은 구성이 바뀐 것이 아니다.
  const file = await readFile(path).catch(() => null);
  if (!file) return;
  try {
    show(workspacePath, file.content);
    told.delete(workspacePath);
  } catch (e) {
    if (told.get(workspacePath) === file.version) return;
    told.set(workspacePath, file.version);
    void toast({ kind: 'error', message: t('files.layoutBroken', [text(e)]) });
  }
}

/** 구성 파일을 고치는 줄(읽기 · 쓰기). 앞 고치기가 끝난 뒤의 파일에서 다음 고치기를 한다. */
const queues = new Map<string, Promise<unknown>>();
function inLine<T>(workspacePath: string, job: () => Promise<T>): Promise<T> {
  const next = (queues.get(workspacePath) ?? Promise.resolve()).then(job, job);
  queues.set(workspacePath, next.catch(() => undefined));
  return next;
}

export const loadLayout = (workspacePath: string): Promise<void> => inLine(workspacePath, () => reread(workspacePath));

const RETRIES = 5;

async function write(path: string, content: string, version: string | null): Promise<void> {
  if (version === null) {
    await fsCreate(parentOf(path), true).catch((e: unknown) => {
      if ((e as { data?: { reason?: string } }).data?.reason !== 'exists') throw e;
    });
  }
  await fsWrite(path, content, version);
}

/**
 * 디스크의 파일을 다시 읽어 고쳐 쓴다. 읽은 뒤 바뀌었으면 다시 읽어 고친다(spec/03 6.4절). `edit`가 null을 주면 쓸 것이 없다.
 * 형식이 틀렸거나 쓰지 못하면 알리고 그대로 둔다.
 */
function change(workspacePath: string, edit: (raw: ReturnType<typeof parseLayout>) => ReturnType<typeof parseLayout> | null): Promise<void> {
  return inLine(workspacePath, async () => {
    const path = untrack(() => layoutPath(workspacePath));
    if (!path) return void toast({ kind: 'error', message: t('files.layoutNotReady') });
    for (let left = RETRIES; ; left--) {
      try {
        const file = await readFile(path);
        let raw;
        try {
          raw = parseLayout(file.content);
        } catch (e) {
          told.set(workspacePath, file.version);
          return void toast({ kind: 'error', message: t('files.layoutBroken', [text(e)]) });
        }
        const next = edit(raw);
        if (next) await write(path, layoutText(next), file.version);
        return show(workspacePath, next ? layoutText(next) : file.content);
      } catch (e) {
        if (kindOf(e) === 'conflict' && left > 0) continue;
        return void toast({ kind: 'error', message: t('files.saveRootsFailed', [text(e)]) });
      }
    }
  });
}

/** 폴더를 뿌리로 더한다. 이미 뿌리인 것은 건너뛴다. */
export const addRoots = (workspacePath: string, paths: string[]): Promise<void> =>
  change(workspacePath, (raw) => withFolders(workspacePath, raw, paths));

/** 더한 뿌리를 뺀다(레포 폴더는 빼지 않는다). */
export const removeRoot = (workspacePath: string, root: string): Promise<void> =>
  change(workspacePath, (raw) => withoutFolder(workspacePath, raw, root));

/** 이름을 바꾸거나 옮긴 항목을 적어 둔 구성마다 새 경로로 고친다. 열린 워크스페이스 전부를 본다. */
export async function followMoves(moves: readonly { from: string; to: string }[]): Promise<void> {
  const holds = (p: string) => moves.some((m) => isUnder(p, m.from));
  await Promise.all(
    state.workspaces
      .filter(({ path }) => layoutOf(path).folders.some(holds) || sectionsOf(path).some((s) => s.items.some(holds)))
      .map(({ path }) => change(path, (raw) => withMoved(path, raw, moves))),
  );
}

/** 구성 파일을 편집기로 열 수 있게 한다. 없으면 빈 구성으로 만든다. 열 경로를 돌려준다(만들지 못했으면 알리고 null). */
export function ensureLayoutFile(workspacePath: string): Promise<string | null> {
  return inLine(workspacePath, async () => {
    const path = untrack(() => layoutPath(workspacePath));
    if (!path) {
      void toast({ kind: 'error', message: t('files.layoutNotReady') });
      return null;
    }
    try {
      if ((await readFile(path)).version === null) await write(path, EMPTY_TEXT, null);
    } catch (e) {
      // 그사이 다른 쪽이 만들었으면 그것을 연다.
      if (kindOf(e) !== 'conflict') {
        void toast({ kind: 'error', message: t('files.saveRootsFailed', [text(e)]) });
        return null;
      }
    }
    return path;
  });
}

/**
 * 앱이 뜰 때 한 번: 열린 워크스페이스의 구성을 읽고(바뀌면 다시), 뿌리 등을 바뀔 때마다 백엔드에 알린다. 알리기가 지난 문서
 * 세대로 거절되면(문서가 세대를 받은 뒤 페이지 로드 훅이 세대를 올림 — 훅은 앞서 알린 것도 지운다) 세대를 다시 받아 알린 것을
 * 모두 다시 보낸다. 거절이 오지 않아도(그 뒤 알릴 일이 없음) 페이지 로드가 끝나면 세대를 확인해 바뀌었으면 다시 보낸다.
 */
export function startFileRoots(): () => void {
  return createRoot((dispose) => {
    const sent = new Map<string, string>();
    let resyncing = false;

    const resync = () => {
      if (resyncing) return;
      resyncing = true;
      resetGeneration();
      for (const path of sent.keys()) tell(path);
      void queueRegistration(async () => {
        resyncing = false;
      });
    };
    const send = (job: () => Promise<void>) =>
      job().catch((e: unknown) => {
        if (isGenerationError(e)) resync();
      });

    /** 그 워크스페이스의 뿌리를 그 기기에 알린다. 닫혔으면 빈 목록이다. */
    const tell = (path: string) =>
      queueRegistration(
        () =>
          send(() =>
            untrack(() =>
              state.workspaces.some((w) => w.path === path)
                ? fsWatchSet(path, rootsOf(path), outsideItems(path), layoutPath(path))
                : fsWatchSet(path, [], [], null),
            ),
          ),
        deviceOf(path),
      );
    // 원격에 다시 붙었다: 그 기기의 감시를 다시 걸고, 끊긴 동안 바뀌었을 폴더를 다시 읽는다.
    onCleanup(
      onHostReady((device) => {
        resetGeneration(device);
        for (const path of sent.keys()) if (deviceOf(path) === device) {
          void tell(path).then(() => rescan(path, rootsOf(path)));
          void loadLayout(path);
        }
      }),
    );

    const verify = () =>
      void queueRegistration(async () => {
        if (await generationChanged().catch(() => false)) resync();
      });
    window.addEventListener('load', verify, { once: true });
    if (document.readyState === 'complete') verify();

    createEffect(() => {
      const want = new Map(state.workspaces.map(({ path }) => [path, [rootsOf(path), outsideItems(path), layoutPath(path)]] as const));
      for (const [path, targets] of want) {
        const key = JSON.stringify(targets);
        if (sent.get(path) === key) continue;
        sent.set(path, key);
        void tell(path);
      }
      for (const path of [...sent.keys()]) {
        if (want.has(path)) continue;
        sent.delete(path);
        void tell(path);
      }
    });

    // 구성 파일의 자리를 알게 되거나(core에 붙음) 바뀌면 읽는다.
    const read = new Map<string, string | null>();
    createEffect(() => {
      const now = state.workspaces.map((w) => [w.path, layoutPath(w.path)] as const);
      for (const [path, file] of now) {
        if (file && read.get(path) !== file) void loadLayout(path);
        read.set(path, file);
      }
      for (const path of [...read.keys()]) if (!now.some(([p]) => p === path)) read.delete(path);
    });
    onCleanup(
      onFsChanges(({ workspacePath: path, changes }) => {
        if (path === null || !sent.has(path)) return;
        const file = untrack(() => layoutPath(path));
        if (changes.some((c) => c.path === file)) void loadLayout(path);
        // 뿌리 밖 항목이 생기거나 종류가 바뀌면 그 안까지 보도록 다시 건다.
        const outside = untrack(() => outsideItems(path));
        if (changes.some((c) => c.kind !== 'modify' && outside.includes(c.path))) void tell(path);
      }),
    );
    return dispose;
  });
}
