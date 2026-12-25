// 그래프의 스타일과 폴더별 색(spec/02 6.13절). 값은 목업 14다.

export const GRAPH_STYLES = ['mono', 'constellations', 'deepSpace', 'nord', 'goldenLights'] as const;
export type GraphStyle = (typeof GRAPH_STYLES)[number];

/** 점의 밝기 단계. 이어진 파일이 없음 · 보통 · 많음 · 아주 많음. */
export type Level = 0 | 1 | 2 | 3;

export interface Dot {
  fill: string;
  /** 고리나 옅은 빛. */
  ring?: { color: string; alpha: number; width: number };
}

export interface Palette {
  edge: { color: string; alpha: number; faint: number; width: number };
  /** 로컬 그래프의 함수 선. */
  call: string;
  text: string;
  /** 고르지 않은 점. */
  faint: Dot;
  dot(level: Level, group: number | null): Dot;
}

const GRAYS = ['#3f3f46', '#a1a1aa', '#c9c9cf', '#e4e4e7'];
const PLAIN = ['#4f4f4f', '#8f8f8f', '#b8b8b8', '#e6e6e6'];
const DEEP = ['#7dd3fc', '#fbbf24', '#fb7fc8', '#34d399', '#c4b5fd'];
const NORD = ['#88c0d0', '#a3be8c', '#b48ead', '#81a1c1', '#ebcb8b'];
const BASE = '#191919';

export const PALETTES: Record<GraphStyle, Palette> = {
  mono: {
    edge: { color: '#6b6b73', alpha: 0.34, faint: 0.05, width: 0.7 },
    call: '#b4b4bc',
    text: '#fafafa',
    faint: { fill: '#2f2f33' },
    dot: (level) => ({ fill: GRAYS[level] }),
  },
  constellations: {
    edge: { color: '#afaaca', alpha: 0.34, faint: 0.05, width: 0.8 },
    call: '#b9b4d6',
    text: '#e4e1f3',
    faint: { fill: BASE, ring: { color: '#45425a', alpha: 1, width: 1.3 } },
    dot: (level) => ({ fill: BASE, ring: { color: level === 0 ? '#8d86b5' : '#ffffff', alpha: 1, width: 1.3 } }),
  },
  deepSpace: {
    edge: { color: '#6fa3c7', alpha: 0.34, faint: 0.05, width: 0.7 },
    call: '#6db4d6',
    text: '#e5eefc',
    faint: { fill: '#2c3a45' },
    dot: (level, group) => {
      const fill = group === null ? PLAIN[level] : DEEP[group];
      return { fill, ring: { color: fill, alpha: 0.26, width: 5 } };
    },
  },
  nord: {
    edge: { color: '#7a8ba3', alpha: 0.34, faint: 0.05, width: 0.7 },
    call: '#8fb3c4',
    text: '#eceff4',
    faint: { fill: '#363c47' },
    dot: (level, group) => ({ fill: group === null ? PLAIN[level] : NORD[group] }),
  },
  goldenLights: {
    edge: { color: '#e6dfcf', alpha: 0.2, faint: 0.035, width: 0.7 },
    call: '#d9cfb8',
    text: '#e9dfc6',
    faint: { fill: '#3d382e' },
    dot: (level) =>
      level === 0
        ? { fill: '#8a6a30' }
        : { fill: level === 3 ? '#fff0c2' : '#ffc861', ring: { color: '#ff9d2e', alpha: 0.3, width: 6 } },
  },
};

/** 색을 받는 묶음의 수. */
export const COLORED = 5;

/** 파일이 든 폴더. 맨 위면 빈 글자다. */
export const folderOf = (path: string): string => path.slice(0, Math.max(0, path.lastIndexOf('/')));

/**
 * 폴더 묶음. 맨 위 폴더부터 시작해 파일이 가장 많은 묶음을 하위 폴더로 나누기를 `count`개가 될 때까지 되풀이하고, 파일이 많은 차례로
 * 돌려준다. 하위 폴더로 나눈 묶음에 바로 든 파일은 그 폴더 이름의 묶음으로 남는다.
 */
export function folderGroups(paths: readonly string[], count = COLORED): { folder: string; files: number[] }[] {
  interface Group {
    folder: string;
    files: number[];
    /** 하위 폴더가 없거나 이미 나눴다. */
    whole: boolean;
  }
  const split = (g: Group): Group[] => {
    const depth = g.folder === '' ? 0 : g.folder.length + 1;
    const own: Group = { folder: g.folder, files: [], whole: true };
    const kids = new Map<string, Group>();
    for (const i of g.files) {
      const end = paths[i].indexOf('/', depth);
      if (end < 0) {
        own.files.push(i);
        continue;
      }
      const folder = paths[i].slice(0, end);
      const kid = kids.get(folder) ?? { folder, files: [], whole: false };
      kid.files.push(i);
      kids.set(folder, kid);
    }
    return [...(own.files.length ? [own] : []), ...kids.values()];
  };
  let groups = split({ folder: '', files: paths.map((_, i) => i), whole: false });
  const bySize = (a: Group, b: Group) => b.files.length - a.files.length || (a.folder < b.folder ? -1 : 1);
  while (groups.length < count) {
    const big = groups.filter((g) => !g.whole).sort(bySize)[0];
    if (!big) break;
    groups = groups.filter((g) => g !== big).concat(split(big));
  }
  return groups.sort(bySize).map(({ folder, files }) => ({ folder, files }));
}
