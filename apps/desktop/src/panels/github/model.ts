// GitHub 패널의 상태. 폴더(cwd)마다 하나씩 앱이 사는 동안 쥔다: 목록·접힘·펼친 PR과 그 바뀐 파일.
// 읽는 때: 패널을 열 때 · 창 초점이 돌아올 때(10초 안에 읽었으면 건너뛴다) · 새로고침 단추. 폴링은 없다.
// 읽는 중에 또 요청이 오면 끝난 뒤 한 번만 더 읽는다. 읽다 실패해도 이전 목록은 남기고 안내를 위에 얹는다.
import { createRoot } from 'solid-js';
import { batch } from 'solid-js';
import { createStore, produce } from 'solid-js/store';
import { MAX, PAGE, githubGroup, githubOverview, githubPrFiles, repoKey, type GroupKey, type Overview, type PrFile } from './api';
import { guideOf, type Guide } from './guide';
import { badgeCount } from '../badge';

export type GroupId = GroupKey;

/** 창 초점으로 다시 읽는 최소 간격. */
export const FOCUS_MIN_MS = 10_000;

export type FilesState = { state: 'loading' } | { state: 'ready'; items: PrFile[] } | { state: 'error'; message: string };

export interface GithubView {
  data: Overview | null;
  guide: Guide | null;
  loading: boolean;
  /** 묶음이 펼쳐졌는지. 처음에는 Waiting For My Review · Created By Me · My Issues가 펼쳐져 있다(목업 06). */
  groups: Record<GroupId, boolean>;
  /** 펼친 PR 줄(`묶음:번호`). */
  expanded: Record<string, boolean>;
  /** PR 번호별 바뀐 파일. */
  files: Record<number, FilesState>;
  /** 묶음별로 읽는 건수. '더 보기'가 100씩 키우고, 새로고침도 이 한도로 읽는다. */
  limits: Record<GroupId, number>;
  /** '더 보기'를 읽는 중인 묶음. */
  loadingMore: Partial<Record<GroupId, boolean>>;
}

export interface GithubHandle {
  cwd: string;
  workspacePath: string;
  view: GithubView;
  refresh(): Promise<void>;
  /** 창 초점이 돌아왔을 때. 방금 읽었으면 건너뛴다. */
  onFocus(): void;
  toggleGroup(id: GroupId): void;
  /** PR 줄을 펼치고 접는다. 처음 펼치면 바뀐 파일을 읽는다. */
  toggleRow(key: string, number: number): void;
  /** 보인 건수 뒤에 실제로 더 있는지(백엔드가 한 건 더 읽어 알려 준 값). */
  hasMore(id: GroupId): boolean;
  /** 한도를 더 키울 수 있는지. 상한(`MAX`)에 닿았으면 더 있어도 키울 수 없다. */
  canGrow(id: GroupId): boolean;
  /** 묶음 하나를 100건 더 크게 다시 읽는다. */
  loadMore(id: GroupId): Promise<void>;
  /** 이 목록이 읽힌 저장소(`소유자/레포`). 이 목록에서 나가는 요청이 이 저장소에만 가게 고정하는 값이다. */
  repo(): string | undefined;
  /** 머리 배지가 처음 보일 때 부른다. 아직 한 번도 읽지 않았으면 읽는다(패널을 열지 않아도 배지가 차게). */
  ensureRead(): void;
}

/** 탭 그룹 순서. 문구 시험(github.group.*)이 이 목록을 그대로 가져다 쓴다. */
export const GROUPS: GroupId[] = ['waiting', 'created', 'open', 'mine', 'createdIssues'];

const handles = new Map<string, GithubHandle>();

function create(cwd: string, workspacePath: string): GithubHandle {
  return createRoot(() => {
    const [view, setView] = createStore<GithubView>({
      data: null,
      guide: null,
      loading: false,
      groups: { waiting: true, created: true, open: false, mine: true, createdIssues: false },
      expanded: {},
      files: {},
      limits: { waiting: PAGE, created: PAGE, open: PAGE, mine: PAGE, createdIssues: PAGE },
      loadingMore: {},
    });
    // 묶음별 요청 번호. 묶음을 읽는 요청(새로고침 · 더 보기)이 시작할 때 올리고, 응답이 왔을 때 그대로인 것만 반영한다 —
    // 느린 응답이 더 새 응답의 목록·한도를 덮어쓰지 못하게 한다.
    const gen: Record<GroupId, number> = { waiting: 0, created: 0, open: 0, mine: 0, createdIssues: 0 };
    let running: Promise<void> | null = null;
    let again = false;
    let readAt = 0;
    let requested = false;

    async function loadFiles(number: number): Promise<void> {
      setView('files', number, { state: 'loading' });
      try {
        setView('files', number, { state: 'ready', items: await githubPrFiles(cwd, number, handle.repo()) });
      } catch (e) {
        setView('files', number, { state: 'error', message: guideOf(e).message });
      }
    }

    async function read(): Promise<void> {
      setView('loading', true);
      try {
        const mine = { ...gen };
        for (const g of GROUPS) mine[g] = ++gen[g];
        const data = await githubOverview(cwd, { ...view.limits });
        batch(() => {
          // 저장소가 바뀌었으면 앞 저장소의 목록·펼침을 남기지 않고 통째로 바꾼다(더 보기가 맡은 묶음도 앞 저장소 것이다).
          if (view.data && repoKey(view.data.repo) !== repoKey(data.repo)) {
            // 앞 저장소를 향해 나간 모든 묶음 요청(더 보기)의 답은 이제 이 목록에 맞지 않는다.
            for (const g of GROUPS) gen[g]++;
            setView(
              produce((v) => {
                v.expanded = {};
                v.files = {};
              }),
            );
            setView({ data, guide: null });
            return;
          }
          if (!view.data) {
            setView({ data, guide: null });
            return;
          }
          // 읽는 동안 더 새 요청(더 보기)이 맡은 묶음은 그 요청의 결과를 지키고, 나머지만 새 목록으로 바꾼다.
          setView('guide', null);
          setView('data', { repo: data.repo, viewer: data.viewer, root: data.root });
          for (const g of GROUPS) {
            if (gen[g] !== mine[g]) continue;
            setView('data', g as never, data[g] as never);
            setView('data', 'more', g, data.more[g]);
          }
        });
        // 바뀐 파일은 PR이 새 커밋을 받았을 수 있으니 펼쳐 둔 것만 다시 읽는다. 목록에서 사라진 PR의 것은 버린다.
        // 보이는 목록(응답이 아니라 지금 화면의 것) 기준이다 — 더 보기로 늘어난 PR의 펼침을 늦은 새로고침이 지우지 않게.
        const shown = view.data ?? data;
        const numbers = new Set([...shown.waiting, ...shown.created, ...shown.open].map((p) => p.number));
        setView(
          produce((v) => {
            for (const key of Object.keys(v.files)) if (!numbers.has(Number(key))) delete v.files[Number(key)];
          }),
        );
        const wanted = new Set(
          Object.entries(view.expanded)
            .filter(([, on]) => on)
            .map(([k]) => Number(k.split(':')[1])),
        );
        await Promise.all([...wanted].filter((n) => numbers.has(n)).map(loadFiles));
      } catch (e) {
        setView('guide', guideOf(e));
      } finally {
        readAt = Date.now();
        setView('loading', false);
      }
    }

    const handle: GithubHandle = {
      cwd,
      workspacePath,
      view,
      refresh() {
        if (running) {
          again = true;
          return running;
        }
        running = (async () => {
          do {
            again = false;
            await read();
          } while (again);
        })().finally(() => {
          running = null;
        });
        return running;
      },
      onFocus() {
        if (Date.now() - readAt >= FOCUS_MIN_MS) void handle.refresh();
      },
      ensureRead() {
        if (requested || readAt > 0 || running) return;
        requested = true;
        // 배지는 그리는 도중에 불러, 상태 바꾸기는 그리기가 끝난 뒤로 미룬다.
        queueMicrotask(() => void handle.refresh());
      },
      toggleGroup(id) {
        setView('groups', id, !view.groups[id]);
      },
      hasMore(id) {
        return view.data?.more[id] === true;
      },
      canGrow(id) {
        return view.limits[id] < MAX;
      },
      async loadMore(id) {
        if (view.loadingMore[id] || !view.data) return;
        const limit = Math.min(view.limits[id] + PAGE, MAX);
        const mine = ++gen[id];
        const pin = handle.repo();
        setView('loadingMore', id, true);
        try {
          const r = await githubGroup(cwd, id, limit, pin);
          // 읽는 동안 새로고침이 이 묶음을 맡았으면 그 결과가 더 새롭다. 요청을 낸 저장소가 지금 목록의 저장소와 다르면 버린다.
          // 한도와 목록과 '더 있음'은 함께 바꾼다.
          if (gen[id] !== mine || handle.repo() !== pin) return;
          batch(() => {
            setView('limits', id, limit);
            setView('data', id as never, r.items as never);
            setView('data', 'more', id, r.more);
          });
        } catch (e) {
          if (gen[id] !== mine || handle.repo() !== pin) return;
          const guide = guideOf(e);
          // 그 사이 폴더의 origin이 바뀌었으면 이 목록은 옛 저장소 것이다 — 통째로 다시 읽는다.
          if (guide.kind === 'repo-changed') void handle.refresh();
          else setView('guide', guide);
        } finally {
          setView('loadingMore', id, false);
        }
      },
      repo() {
        return view.data ? repoKey(view.data.repo) : undefined;
      },
      toggleRow(key, number) {
        const on = !view.expanded[key];
        setView('expanded', key, on);
        if (on && view.files[number] === undefined) void loadFiles(number);
      },
    };
    return handle;
  });
}

export function handleFor(cwd: string, workspacePath: string): GithubHandle {
  let h = handles.get(cwd);
  if (!h) {
    h = create(cwd, workspacePath);
    handles.set(cwd, h);
  }
  return h;
}

/** 머리 배지: 열린 PR 수. 끝까지 읽지 못했으면 뒤에 '+'. 0이거나 아직 읽지 못했으면 없다(spec/02 6.1절). */
export function openBadge(data: Overview | null): string | null {
  const n = data?.open.length ?? 0;
  if (n === 0) return null;
  return data!.more.open ? `${badgeCount(n)}+` : badgeCount(n);
}

/** 시험이 폴더별 상태를 비운다. */
export function resetHandles(): void {
  handles.clear();
}
