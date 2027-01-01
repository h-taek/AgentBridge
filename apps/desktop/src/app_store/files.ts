// 앱 저장소 파일 셋의 형식(계획 3.3절). 파일마다 `version: 1`은 읽고 쓰는 감싸기(api.ts)가 붙이고 뗀다.
import type { GraphStyle } from '../screens/graph/style';
import { DEFAULT_MONO } from '../ui/fontNames';

export interface AppSettings {
  language?: 'ko' | 'en';
  restoreWindow: boolean;
  confirmClose: boolean;
  /** gpu: 터미널을 그래픽 가속(WebGL)으로 그린다. 끄면 일반 그리기(DOM)다(GPU를 쓰고 싶지 않은 사용자). */
  /** lineHeight: 터미널 줄 높이(글자 크기의 배수, TERMINAL_LINE_HEIGHTS 가운데 하나). */
  terminal: { shell: string | null; fontSize: number; lineHeight: number; gpu: boolean };
  /** 고정폭 글꼴 이름(터미널·편집기·diff·md 코드 블록 공통). 비었거나 'SF Mono'면 시스템 SF Mono다(ui/monoFont.ts). */
  font: string;
  /** 편집기·diff 탭의 글자 크기와 줄 높이(글자 크기의 배수). */
  editor: { fontSize: number; lineHeight: number };
  /** md 미리보기의 글자 크기와 줄 높이. */
  preview: { fontSize: number; lineHeight: number };
  /** glassLevel: 투명도 0~100. 투명 효과가 켜져 있을 때 창 바탕이 얼마나 비치는지다(appearance.ts glassAlpha). */
  appearance: { snow: boolean; transparency: boolean; glassLevel: number; graphStyle: GraphStyle };
  mutedNotices: string[];
  /** Safari 웹 인스펙터가 앱 화면에 붙는 것을 허용한다(진단 페이지). */
  webInspector: boolean;
  /** 새 버전을 스스로 확인해 설치한다(spec/02 6.11절). */
  autoUpdate: boolean;
  /** 화면 배율(⌘= · ⌘− · ⌘0). 마지막 값을 다음에 열 때도 쓴다. */
  zoom: number;
}

export const DEFAULT_APP_SETTINGS: AppSettings = {
  restoreWindow: true,
  confirmClose: true,
  terminal: { shell: null, fontSize: 12, lineHeight: 1.1, gpu: true },
  font: DEFAULT_MONO,
  editor: { fontSize: 12, lineHeight: 1.5 },
  preview: { fontSize: 13, lineHeight: 1.5 },
  appearance: { snow: true, transparency: true, glassLevel: 15, graphStyle: 'mono' },
  mutedNotices: [],
  webInspector: false,
  autoUpdate: true,
  zoom: 0.9,
};

/** 설정에서 고르는 줄 높이(글자 크기의 배수). 터미널은 촘촘한 쪽, 편집기·미리보기는 넉넉한 쪽이다. */
export const TERMINAL_LINE_HEIGHTS = [1, 1.1, 1.2, 1.3, 1.4, 1.5] as const;
export const TEXT_LINE_HEIGHTS = [1.2, 1.3, 1.4, 1.5, 1.6, 1.7, 1.8, 2] as const;

/** 읽은 값 위에 기본값을 깐다. 옛 파일에 없는 칸(새로 생긴 설정)이 기본값으로 채워진다. */
export function withDefaults(stored: Partial<AppSettings> | null): AppSettings {
  return {
    ...DEFAULT_APP_SETTINGS,
    ...stored,
    terminal: { ...DEFAULT_APP_SETTINGS.terminal, ...stored?.terminal },
    editor: { ...DEFAULT_APP_SETTINGS.editor, ...stored?.editor },
    preview: { ...DEFAULT_APP_SETTINGS.preview, ...stored?.preview },
    appearance: { ...DEFAULT_APP_SETTINGS.appearance, ...stored?.appearance },
  };
}
