// Git 패널의 상태. 폴더(cwd)마다 하나씩 앱이 사는 동안 쥔다: 상태·Graph·펼친 커밋의 파일·커밋 메시지 초안.
// 다시 읽는 때: 저장소 감시(백엔드가 git 디렉터리를 지켜본다) · D4 파일 변경 · 창 초점 · 내 조작 직후. 읽는 중에 또 요청이
// 오면 끝난 뒤 한 번만 더 읽는다. Graph는 HEAD·상류·앞섬·뒤처짐이 바뀔 때만 다시 읽는다.
import { createRoot } from 'solid-js';
import { createStore, reconcile } from 'solid-js/store';
import { AppError } from '../../invoke';
import { onFsChanges } from '../files/api';
import { gitCommitFiles, gitGraph, gitStatus, gitWatchSet, isNotRepo, onGitChanged, type Change, type Commit, type GitStatus } from './api';

export const PAGE = 50;
const FS_QUIET = 500;
const FOCUS_QUIET = 200;

export interface ViewError {
  kind: string;
  message: string;
  /** 저장소가 아니면 `not-a-repo`. */
  reason?: string;
}

export interface GitView {
  status: GitStatus | null;
  error: ViewError | null;
  graph: Commit[];
  hasMore: boolean;
  graphLoading: boolean;
  /** 펼친 커밋. */
  expanded: string | null;
  /** 읽은 커밋별 바뀐 파일(커밋은 안 바뀌므로 다시 읽지 않는다). */
  files: Record<string, Change[]>;
  filesError: Record<string, string>;
  message: string;
  /** 커밋 방식이 도는 중이다. */
  busy: boolean;
}

export interface GitHandle {
  cwd: string;
  workspacePath: string;
  view: GitView;
  /** 바뀐 파일 수(스테이징된 것 + 변경). 패널 머리 아이콘의 작은 수. */
  count(): number;
  refresh(): Promise<void>;
  loadMore(): Promise<void>;
  toggleCommit(sha: string): Promise<void>;
  setMessage(text: string): void;
  setBusy(on: boolean): void;
}

function toViewError(e: unknown): ViewError {
  if (e instanceof AppError) {
    const reason = (e.data as { reason?: string } | undefined)?.reason;
    return { kind: e.kind, message: e.message, reason: isNotRepo(e) ? 'not-a-repo' : reason };
  }
  return { kind: 'unavailable', message: e instanceof Error ? e.message : String(e) };
}

/** Graph를 다시 읽어야 하는지 가르는 값. */
export function graphKey(s: GitStatus): string {
  const b = s.branch;
  return [b.oid, b.head, b.upstream, b.ahead, b.behind].join('|');
}

const handles = new Map<string, GitHandle>();

function create(cwd: string, workspacePath: string): GitHandle {
  return createRoot(() => {
    const [view, setView] = createStore<GitView>({
      status: null,
      error: null,
      graph: [],
      hasMore: false,
      graphLoading: false,
      expanded: null,
      files: {},
      filesError: {},
      message: '',
      busy: false,
    });
    let running: Promise<void> | null = null;
    let pending = false;
    let lastKey: string | null = null;

    async function loadGraph(reset: boolean): Promise<void> {
      const skip = reset ? 0 : view.graph.length;
      const limit = reset ? Math.max(PAGE, view.graph.length) : PAGE;
      setView('graphLoading', true);
      try {
        const g = await gitGraph(cwd, skip, limit);
        setView('graph', reset ? reconcile(g.commits, { key: 'sha' }) : [...view.graph, ...g.commits]);
        setView('hasMore', g.hasMore);
        if (view.expanded && !view.graph.some((c) => c.sha === view.expanded)) setView('expanded', null);
      } catch {
        if (reset) {
          setView('graph', []);
          setView('hasMore', false);
        }
      } finally {
        setView('graphLoading', false);
      }
    }

    async function once(): Promise<void> {
      try {
        const s = await gitStatus(cwd);
        setView('status', reconcile(s));
        setView('error', null);
        const key = graphKey(s);
        if (key !== lastKey) {
          lastKey = key;
          await loadGraph(true);
        }
      } catch (e) {
        setView('status', null);
        setView('error', toViewError(e));
        setView('graph', []);
        setView('hasMore', false);
        lastKey = null;
      }
    }

    function refresh(): Promise<void> {
      if (running) {
        pending = true;
        return running;
      }
      running = (async () => {
        do {
          pending = false;
          await once();
        } while (pending);
      })().finally(() => {
        running = null;
      });
      return running;
    }

    const handle: GitHandle = {
      cwd,
      workspacePath,
      view,
      count: () => (view.status ? view.status.staged.length + view.status.changes.length : 0),
      refresh,
      async loadMore() {
        if (view.graphLoading || !view.hasMore) return;
        await loadGraph(false);
      },
      async toggleCommit(sha) {
        if (view.expanded === sha) {
          setView('expanded', null);
          return;
        }
        setView('expanded', sha);
        if (view.files[sha]) return;
        try {
          const files = await gitCommitFiles(cwd, sha);
          setView('files', sha, files);
        } catch (e) {
          setView('filesError', sha, e instanceof Error ? e.message : String(e));
        }
      },
      setMessage: (text) => setView('message', text),
      setBusy: (on) => setView('busy', on),
    };
    return handle;
  });
}

let listening = false;
const timers = new Map<string, ReturnType<typeof setTimeout>>();

function later(key: string, ms: number, fn: () => void): void {
  clearTimeout(timers.get(key));
  timers.set(key, setTimeout(() => {
    timers.delete(key);
    fn();
  }, ms));
}

function startListening(): void {
  if (listening) return;
  listening = true;
  onGitChanged((cwd) => {
    const h = handles.get(cwd);
    if (h) void h.refresh();
  });
  onFsChanges((c) => {
    if (!c.workspacePath) return;
    for (const h of handles.values()) {
      if (h.workspacePath === c.workspacePath) later(`fs:${h.cwd}`, FS_QUIET, () => void h.refresh());
    }
  });
  globalThis.addEventListener?.('focus', () => {
    for (const h of handles.values()) later(`focus:${h.cwd}`, FOCUS_QUIET, () => void h.refresh());
  });
}

/** 그 폴더의 패널 상태. 처음이면 만들고 읽기 시작한다. */
export function handleFor(cwd: string, workspacePath: string): GitHandle {
  let h = handles.get(cwd);
  if (!h) {
    startListening();
    h = create(cwd, workspacePath);
    handles.set(cwd, h);
    void h.refresh();
  }
  return h;
}

// 저장소 감시는 하나다. 건 것과 푼 것이 뒤섞이지 않게 차례로 보낸다.
let watching: string | null = null;
let queue: Promise<void> = Promise.resolve();

/** 이 폴더를 감시한다. */
export function watch(cwd: string): void {
  watching = cwd;
  queue = queue.then(() => gitWatchSet(cwd)).catch(() => undefined);
}

/** 이 폴더를 보던 패널이 닫혔다. 아직 이 폴더를 감시 중이면 푼다(다른 폴더로 옮겨 갔으면 건드리지 않는다). */
export function unwatch(cwd: string): void {
  if (watching !== cwd) return;
  watching = null;
  queue = queue.then(() => gitWatchSet(null)).catch(() => undefined);
}

/** 시험용: 쥔 상태를 모두 버린다. */
export function resetForTest(): void {
  handles.clear();
  for (const t of timers.values()) clearTimeout(t);
  timers.clear();
  watching = null;
}
