// 코드 그래프의 배치와 폴더 묶음(spec/02 6.13절). 모양은 화면으로 확인하고, 여기서는 정해진 규칙만 본다.
import { describe, expect, it } from 'vitest';
import { createLayout } from './layout';
import { layers } from './local';
import { folderGroups } from './style';

describe('folderGroups', () => {
  // 잡는 결함: 가장 큰 묶음이 아닌 것을 나누거나 다섯이 된 뒤에도 나눠, 화면의 색이 명세와 다른 폴더에 붙는다.
  it('splits the largest folder until there are five, largest first', () => {
    const many = (dir: string, n: number) => Array.from({ length: n }, (_, i) => `${dir}/${i}.ts`);
    const paths = [...many('app/a/x', 4), ...many('app/a/y', 3), ...many('app/b', 5), ...many('lib', 6), 'app/main.ts', 'top.ts'];
    // {app 13, lib 6, 맨 위 1} → app을 나누면 {a 7, lib 6, b 5, app 1, 맨 위 1}로 다섯이다.
    expect(folderGroups(paths).map((g) => [g.folder, g.files.length])).toEqual([
      ['app/a', 7],
      ['lib', 6],
      ['app/b', 5],
      ['', 1],
      ['app', 1],
    ]);
  });
});

describe('layers', () => {
  // 잡는 결함: 서로 부르는 함수가 있으면 끝나지 않거나, 부르는 함수가 불리는 함수의 오른쪽에 놓인다.
  it('puts callers before callees and ends on functions that call each other', () => {
    const calls = [
      { from: 0, to: 1 },
      { from: 1, to: 2 },
      { from: 2, to: 1 },
      { from: 0, to: 2 },
      { from: 3, to: 3 },
    ];
    expect(layers(4, calls)).toEqual([0, 1, 2, 0]);
  });
});

describe('createLayout', () => {
  // 잡는 결함: 파일 하나가 늘 때마다 전체 배치가 새로 돌아 보던 그림이 뒤바뀐다. 새 파일이 이어진 파일과 동떨어진 곳에 놓인다.
  it('keeps the files that already have a place and puts a new one by its neighbor', () => {
    const kept = Float32Array.from([0, 0, 40, 0, 0, 900, NaN, NaN]);
    const layout = createLayout({ folders: Int32Array.from([0, 0, 1, 0]), links: Int32Array.from([0, 1, 1, 2, 2, 3]), kept });
    while (layout.step());
    expect([...layout.at.slice(0, 6)]).toEqual([0, 0, 40, 0, 0, 900]);
    expect(Math.hypot(layout.at[6] - 0, layout.at[7] - 900)).toBeLessThan(200);
  });

  // 잡는 결함: 점을 끌면 이어지지 않은 곳까지 흘러가거나, 이웃이 따라오지 않거나, 놓은 뒤에도 끝나지 않아 계속 계산한다.
  it('drags a file with its neighbor only, and comes to rest where it was after letting go', () => {
    // 0-1과 2-3이 따로 이어져 있다.
    const layout = createLayout({ folders: Int32Array.from([0, 0, 1, 1]), links: Int32Array.from([0, 1, 2, 3]) });
    while (layout.step());
    const home = layout.at.slice();
    const moved = (i: number) => Math.hypot(layout.at[i * 2] - home[i * 2], layout.at[i * 2 + 1] - home[i * 2 + 1]);
    const [x, y] = [home[0] - 400, home[1]];
    for (let n = 0; n < 120; n++) {
      layout.hold(0, x, y);
      layout.step();
    }
    expect([layout.at[0], layout.at[1]]).toEqual([Math.fround(x), Math.fround(y)]);
    expect(moved(1)).toBeGreaterThan(200);
    expect(Math.max(moved(2), moved(3))).toBeLessThan(moved(1) / 4);
    layout.release();
    let left = 2000;
    while (layout.step() && --left);
    expect(left).toBeGreaterThan(0);
    // 끈 거리(400)의 4분의 1 안으로 돌아온다.
    expect(Math.max(...[0, 1, 2, 3].map(moved))).toBeLessThan(100);
  });
});
