// Graph 줄 배치: 목업 05(VS Code scmHistory 규칙)의 도형과 같은지, 곁가지 색 돌리기.
import { describe, expect, it } from 'vitest';
import type { Commit } from './api';
import { BRANCH_COLORS, REMOTE, WHITE, drawRow, lanesBelow, layoutGraph, nodeColor } from './graph';

const commit = (sha: string, parents: string[], refs: Commit['refs'] = []): Commit => ({
  sha,
  shortSha: sha.slice(0, 7),
  parents,
  subject: sha,
  refs,
});
const HEAD = [{ name: 'develop', kind: 'head' as const }];
const [AMBER, GREEN, ROSE] = BRANCH_COLORS;

describe('graph layout', () => {
  // 잡는 결함: 병합과 곁가지의 줄이 목업(= VS Code)과 달라지면 Graph가 엉뚱한 선을 그린다. 아래 경로 문자열은 목업 05의
  // 실제 줄(HEAD 점 · 병합 커밋 release 0.12.1 · 곁가지 커밋 · 곁가지가 합쳐지는 시작 커밋)에서 옮겼다.
  const rows = layoutGraph(
    [commit('H', ['M'], HEAD), commit('M', ['P', 'S']), commit('S', ['P']), commit('P', [])],
    'H',
  );

  it('draws the HEAD commit as a hollow big dot with only a line going down', () => {
    const d = drawRow(rows[0]);
    expect(d.paths).toEqual([{ d: 'M 11 11 V 22', color: WHITE }]);
    // 목업의 r 7 점(바탕색 테두리 2) 안에 r 2 · 굵기 4 바탕색 구멍: 칠하지 않으면 r 4~6 고리가 남고 줄기는 r 8까지 비운다.
    expect(d.circles).toEqual([{ cx: 11, r: 5, stroke: WHITE, strokeWidth: 2 }]);
    expect(d.cut).toEqual({ cx: 11, r: 8 });
    expect(d.width).toBe(22);
  });

  it('draws a merge commit with a curve to the second parent lane and a double dot', () => {
    const d = drawRow(rows[1]);
    expect(d.paths).toEqual([
      { d: 'M 11 11 A 11 11 0 0 1 22 22 M 11 11 H 11', color: AMBER },
      { d: 'M 11 0 V 11', color: WHITE },
      { d: 'M 11 11 V 22', color: WHITE },
    ]);
    // 목업의 r 6 · r 3 겹점(둘 다 바탕색 테두리 2): r 2 점과 r 4~5 고리가 남는다.
    expect(d.circles).toEqual([
      { cx: 11, r: 2, fill: WHITE },
      { cx: 11, r: 4.5, stroke: WHITE, strokeWidth: 1 },
    ]);
    expect(d.cut).toEqual({ cx: 11, r: 7 });
    expect(d.width).toBe(33);
  });

  it('draws a side-branch commit on its own lane while the main line passes straight through', () => {
    const d = drawRow(rows[2]);
    expect(d.paths).toEqual([
      { d: 'M 11 0 V 22', color: WHITE },
      { d: 'M 22 0 V 11', color: AMBER },
      { d: 'M 22 11 V 22', color: AMBER },
    ]);
    // 목업의 r 5 점(바탕색 테두리 2): r 4 점이 남는다.
    expect(d.circles).toEqual([{ cx: 22, r: 4, fill: AMBER }]);
    expect(d.cut).toEqual({ cx: 22, r: 6 });
  });

  it('folds the side lane back into the commit where the branches meet', () => {
    const d = drawRow(rows[3]);
    expect(d.paths).toEqual([
      { d: 'M 22 0 A 11 11 0 0 1 11 11 H 11', color: AMBER },
      { d: 'M 11 0 V 11', color: WHITE },
    ]);
  });

  // 잡는 결함: 곁가지 색이 한 색에 몰리거나 순서가 흔들리면 이어진 줄을 눈으로 따라갈 수 없다.
  it('hands out amber, green, rose and starts over, in order of appearance', () => {
    const r = layoutGraph(
      [
        commit('A', ['B', 'X1'], HEAD),
        commit('B', ['C', 'X2']),
        commit('C', ['D', 'X3']),
        commit('D', ['E', 'X4']),
        commit('E', []),
      ],
      'A',
    );
    expect(r[3].output.map((l) => l.color)).toEqual([WHITE, AMBER, GREEN, ROSE, AMBER]);
  });

  // 잡는 결함: 지금 브랜치의 원격 짝 줄기가 VS Code와 달리 보라로 칠해지지 않아 원격에만 있는 커밋(원격이 앞섬)과 push하지 않은
  // 커밋(로컬이 앞섬)이 구별되지 않거나, HEAD 표지가 있는 커밋 아래 줄기가 흰색으로 돌아오지 않는다(spec/02 6.6절).
  it('paints the lane below the upstream ref purple and below the HEAD ref white', () => {
    const up = [{ name: 'origin/develop', kind: 'upstream' as const }];
    const remoteAhead = layoutGraph([commit('U', ['H'], up), commit('H', ['P'], HEAD), commit('P', [])], 'H');
    expect(remoteAhead[0].output[0].color).toBe(REMOTE);
    expect(remoteAhead[1].output[0].color).toBe(WHITE);
    const localAhead = layoutGraph([commit('H', ['U'], HEAD), commit('U', ['P'], up), commit('P', [])], 'H');
    expect(localAhead[0].output[0].color).toBe(WHITE);
    expect(localAhead[1].output[0].color).toBe(REMOTE);
  });

  // 잡는 결함: 다른 지역 · 원격 브랜치 줄기를 지금 브랜치(흰색)나 그 원격 짝(보라)과 같은 색으로 칠해 본줄기와 구별되지 않거나,
  // 그 표지 색이 줄기 색과 다르다(spec/02 6.6절: 다른 브랜치는 곁가지 색을 돌려 쓰고 표지는 그 줄기 색).
  it('gives other local and remote branches side-lane colours and their refs the same colours', () => {
    const local = [{ name: 'feature/x', kind: 'local' as const }];
    const remote = [{ name: 'origin/feature/y', kind: 'remote' as const }];
    const r = layoutGraph(
      [commit('L', ['P'], local), commit('R', ['P'], remote), commit('H', ['P'], HEAD), commit('P', [])],
      'H',
    );
    expect(r[0].output[0].color).toBe(AMBER);
    expect(nodeColor(r[0])).toBe(AMBER);
    expect(nodeColor(r[1])).toBe(GREEN);
    expect(nodeColor(r[2])).toBe(WHITE);
  });

  it('draws one vertical line per output lane under an expanded commit', () => {
    const below = lanesBelow(rows[1]);
    expect(below.width).toBe(33);
    expect(below.paths).toEqual([
      { d: 'M 11 0 V 22', color: WHITE },
      { d: 'M 22 0 V 22', color: AMBER },
    ]);
  });
});
