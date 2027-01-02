// 앱 상태의 형(계획 3.4절). 규칙은 actions.ts의 순수 함수, Solid store 감싸기는 store.ts다.
import type { Harness, SessionListItem } from '@ergane/ui/protocol';

export type Center = 'home' | 'tabs' | 'new-session' | 'context' | 'memory' | 'graph' | 'attachments' | 'settings';
/** 탭 종류 이름. 종류는 tabs/registry가 모은다. */
export type TabKindId = string;

export interface Tab {
  id: string;
  kind: TabKindId;
  title: string;
  data: unknown;
}

export interface Group {
  id: string;
  tabs: Tab[];
  activeTabId: string | null;
  /** 잠근 칸(spec/02 6.1절). 새로 여는 탭이 들어가지 않는다. 잠기지 않았으면 없다. */
  locked?: boolean;
}

export type Layout = { group: string } | { dir: 'row' | 'column'; children: Layout[]; sizes: number[] };

/** 탭 칸의 배치. 메인 창의 워크스페이스 카드와 새 창이 같은 규칙으로 쓴다. */
export interface TabArea {
  groups: Record<string, Group>;
  layout: Layout;
  focusGroupId: string;
  /** 초점을 둔 칸(최근이 앞). 초점 칸이 잠겼을 때 새 탭이 갈 칸을 고른다. 초점을 옮긴 적이 없으면 없다. */
  recentGroupIds?: string[];
}

export interface WorkspaceView extends TabArea {
  path: string;
  workspaceId: string | null;
  title: string;
}

/** 새 창의 자리와 크기(모든 화면을 아우르는 좌표, 논리 픽셀). */
export interface WindowBounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 탭을 떼어 낸 새 창(spec/02 6.1절). 떼어 낸 탭의 워크스페이스에 묶이고, 그 워크스페이스는 늘 열려 있다. 탭이 하나도 없으면 없앤다. */
export interface DetachedWindow extends TabArea {
  id: string;
  /** 묶인 워크스페이스. */
  path: string;
  /** 아직 열리지 않아 모르면 null. */
  bounds: WindowBounds | null;
}

/** `files`는 새 세션 화면에서 붙인 파일의 원래 경로다. 첫 지시에 실리고(`firstPrompt`), 세션 id를 받으면 그 세션의 첨부로 복사한다. */
export type PendingSession = { harness: Harness; model?: string; effort?: string; prompt: string; files?: string[] } | { shell: true };
/** session·terminal 탭 공통. */
export type SessionTabData = { sessionId: string } | { pending: PendingSession };
/** editor 탭. */
export type FileTabData = { path: string; line?: number };
export type ContextDoc = { kind: 'summary' } | { kind: 'turns'; turnId?: string } | { kind: 'snapshot'; name: string };
export type DiffSource =
  | { source: 'worktree' | 'staged'; cwd: string; path: string }
  | { source: 'commit'; cwd: string; path: string; sha: string }
  | { source: 'pr'; cwd: string; path: string; number: number };

/** 새 세션 화면이 입력 칸·폴더·고르기를 채울 내용. 이슈 작업 시작은 폴더와 글, 세션 생성 실패의 되돌림은 하니스·모델·effort까지 넘긴다. */
export interface NewSessionDraft {
  workspacePath?: string;
  prompt?: string;
  harness?: Harness;
  model?: string;
  effort?: string;
  files?: string[];
}

/** 윗단 탭은 닫았지만 왼쪽 목록에 남은 워크스페이스. */
export interface ParkedWorkspace {
  title: string;
  workspaceId: string | null;
}

export interface AppState {
  /** 윗단 탭 순서. 윗단 탭이 열린 워크스페이스만 든다. */
  workspaces: WorkspaceView[];
  /** 왼쪽 목록 순서. 탭이 열린 워크스페이스와 탭만 닫은 워크스페이스(parked)를 함께 둔다. core에는 이 목록 전체를 등록한다. */
  listed: string[];
  /** 탭만 닫아 왼쪽 목록에 남은 워크스페이스. 목록에서 빼야(forgetWorkspace) 사라진다. */
  parked: Record<string, ParkedWorkspace>;
  /** 워크스페이스 경로 → 마지막으로 연 시각(ISO, openWorkspace). 왼쪽 목록을 최근 쓴 순서로 놓는 데 쓴다. */
  opened: Record<string, string>;
  /** 떼어 낸 새 창. */
  windows: DetachedWindow[];
  /** 초점이 있는 새 창의 id. null이면 메인 창이다. 저장하지 않는다. */
  focusWindow: string | null;
  /** 메인 창의 초점 워크스페이스. */
  focusPath: string | null;
  /** 나란히 띄운 워크스페이스(둘 이상, 화면 왼쪽부터). 윗단 탭 줄에서도 이 순서로 붙어 있다. */
  sideBySide: string[] | null;
  /** 분할 보기로 연 워크스페이스. 옆자리가 비어 있고, 다음에 고른 워크스페이스가 그 자리에 들어간다(Chrome 분할 보기). 저장하지 않는다. */
  splitPending: string | null;
  /** 나란히 보기 카드의 몫(합 1, 왼쪽부터). 가름선을 끌어 바꾸고, 카드 수가 바뀌면 같은 몫으로 다시 나눈다. */
  splitSizes: number[];
  center: Center;
  /** 전체 화면(컨텍스트·메모리·설정)에 들어가기 전 화면. 닫을 때 돌아갈 곳이다(closeScreen). 전체 화면끼리 옮겨도 처음 값을 유지한다. */
  returnCenter: Center | null;
  /** 컨텍스트 화면이 열 문서. */
  contextTarget: ContextDoc | null;
  newSessionDraft: NewSessionDraft | null;
  /** 새 세션 화면이 고른 폴더(메모리에만). 없으면 초점 워크스페이스. */
  newSessionFolder: string | null;
  rightPanel: { open: boolean; side: 'files' | 'git' | 'github'; width: number };
  /**
   * 왼쪽 패널. listOpen·recentOpen: '프로젝트' 묶음(워크스페이스 목록)·'최근' 묶음(모든 워크스페이스의 최근 세션)을 폈는가.
   * folded: 세션 목록을 접어 둔 프로젝트(워크스페이스 경로).
   */
  left: { open: boolean; width: number; listOpen: boolean; recentOpen: boolean; folded: string[] };
  /** 표로 여는 파일 가운데 마지막에 원문으로 본 파일의 경로. */
  sourceFiles: string[];
  /** 워크스페이스 경로 → session.list 결과(메모리에만). */
  sessions: Record<string, SessionListItem[]>;
}

/** 세션당 하나만 여는 탭 종류. */
export const SESSION_KINDS: ReadonlySet<TabKindId> = new Set(['session', 'terminal']);

export const LEFT_WIDTH = 264;
/** 왼쪽 패널 폭(가장자리 끌기)의 범위. 최소는 기본 폭이다(사용량 줄이 들어가는 폭). */
export const LEFT_MIN_WIDTH = 264;
export const LEFT_MAX_WIDTH = 480;
/** 양옆 패널을 열어도 가운데에 남기는 최소 폭. */
export const CENTER_MIN_WIDTH = 400;
export const RIGHT_WIDTH = 256;
export const RIGHT_MIN_WIDTH = 200;
export const RIGHT_MAX_WIDTH = 640;

export function initialState(): AppState {
  return {
    workspaces: [],
    listed: [],
    parked: {},
    opened: {},
    windows: [],
    focusWindow: null,
    focusPath: null,
    sideBySide: null,
    splitPending: null,
    // 처음 몫은 목업 01과 같다(앞 카드 1.55 : 뒤 카드 1).
    splitSizes: [1.55 / 2.55, 1 / 2.55],
    center: 'new-session',
    returnCenter: null,
    contextTarget: null,
    newSessionDraft: null,
    newSessionFolder: null,
    rightPanel: { open: true, side: 'files', width: RIGHT_WIDTH },
    left: { open: true, width: LEFT_WIDTH, listOpen: true, recentOpen: false, folded: [] },
    sourceFiles: [],
    sessions: {},
  };
}
