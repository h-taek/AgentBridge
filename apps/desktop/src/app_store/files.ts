// 앱 저장소 파일 셋의 형식(계획 3.3절). 파일마다 `version: 1`은 읽고 쓰는 감싸기(api.ts)가 붙이고 뗀다.

export interface AppSettings {
  language?: 'ko' | 'en';
  restoreWindow: boolean;
  confirmClose: boolean;
  /** gpu: 터미널을 그래픽 가속(WebGL)으로 그린다. 끄면 일반 그리기(DOM)라 창 투명도와 칸 바탕이 어긋나지 않는다. */
  terminal: { shell: string | null; fontSize: number; gpu: boolean };
  /** glassLevel: 투명도 0~100. 투명 효과가 켜져 있을 때 창 바탕이 얼마나 비치는지다(appearance.ts glassAlpha). */
  appearance: { snow: boolean; transparency: boolean; glassLevel: number };
  mutedNotices: string[];
  /** 화면 배율(⌘= · ⌘− · ⌘0). 마지막 값을 다음에 열 때도 쓴다. */
  zoom: number;
}

export interface WorkspacesFile {
  /** 폴더 경로 → 그 워크스페이스의 추가 뿌리. 레포 폴더는 늘 첫 뿌리라 적지 않는다. */
  workspaces: Record<string, { extraRoots: string[] }>;
}

export const DEFAULT_APP_SETTINGS: AppSettings = {
  restoreWindow: true,
  confirmClose: true,
  terminal: { shell: null, fontSize: 13, gpu: true },
  appearance: { snow: true, transparency: true, glassLevel: 15 },
  mutedNotices: [],
  zoom: 0.9,
};

export const DEFAULT_WORKSPACES: WorkspacesFile = { workspaces: {} };

/** 읽은 값 위에 기본값을 깐다. 옛 파일에 없는 칸(새로 생긴 설정)이 기본값으로 채워진다. */
export function withDefaults(stored: Partial<AppSettings> | null): AppSettings {
  return {
    ...DEFAULT_APP_SETTINGS,
    ...stored,
    terminal: { ...DEFAULT_APP_SETTINGS.terminal, ...stored?.terminal },
    appearance: { ...DEFAULT_APP_SETTINGS.appearance, ...stored?.appearance },
  };
}
