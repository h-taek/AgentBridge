// 설정 화면의 순수 규칙(입력 범위, 순서 바꾸기, 인자 더하기, 목록 거르기, 깨진 파일 판정).
import { describe, expect, it } from 'vitest';
import { addToken, isWholeFileBroken, matchPages, moveItem, parseRange, removeAt, shellOptions } from './model';

describe('parseRange', () => {
  // 잡는 결함: 범위 경계를 한쪽으로 밀거나(7·33을 받음) 소수·빈 칸을 저장한다(8.5, 공백만 있는 입력).
  it('accepts the integers at both edges and rejects the ones just outside', () => {
    expect(parseRange('8', 8, 32)).toBe(8);
    expect(parseRange('32', 8, 32)).toBe(32);
    expect(parseRange('7', 8, 32)).toBeNull();
    expect(parseRange('33', 8, 32)).toBeNull();
    expect(parseRange('5', 5, 100)).toBe(5);
    expect(parseRange('100', 5, 100)).toBe(100);
    expect(parseRange('4', 5, 100)).toBeNull();
    expect(parseRange('101', 5, 100)).toBeNull();
  });

  it('rejects non-integers and blank text', () => {
    expect(parseRange('8.5', 8, 32)).toBeNull();
    expect(parseRange('   ', 8, 32)).toBeNull();
    expect(parseRange('abc', 8, 32)).toBeNull();
  });
});

describe('moveItem', () => {
  // 잡는 결함: 끌어 놓을 때 칩이 복제되거나 사라져 우선순위에 하니스가 두 번 들어가거나 하나가 빠진다.
  it('moves one item to the target index without losing or duplicating any', () => {
    const order = ['agy', 'codex', 'claude'] as const;
    const moved = moveItem(order, 'claude', 0);
    expect(moved).toEqual(['claude', 'agy', 'codex']);
    expect([...moved].sort()).toEqual([...order].sort());
    expect(moveItem(order, 'agy', 2)).toEqual(['codex', 'claude', 'agy']);
    expect(order).toEqual(['agy', 'codex', 'claude']);
  });
});

describe('addToken', () => {
  // 잡는 결함: 빈 칸이나 공백만 있는 인자가 실행 인자 목록에 들어가 하니스가 빈 인자를 받는다.
  it('appends a trimmed argument and ignores blank input', () => {
    expect(addToken(['--a'], '  --remote-control ')).toEqual(['--a', '--remote-control']);
    expect(addToken(['--a'], '   ')).toEqual(['--a']);
    expect(addToken([], '')).toEqual([]);
  });
});

describe('removeAt', () => {
  // 잡는 결함: 같은 인자가 여럿일 때 클릭한 칩이 아니라 앞의 같은 값이 지워져 인자의 의미가 바뀐다(codex의 -c a -c b).
  it('removes the chip at the given position, not the first equal value', () => {
    expect(removeAt(['-c', 'a', '-c', 'b'], 2, '-c')).toEqual(['-c', 'a', 'b']);
    expect(removeAt(['-c', 'a', '-c', 'b'], 0, '-c')).toEqual(['a', '-c', 'b']);
  });

  // 잡는 결함: 앞 편집이 배열을 바꾼 뒤 옛 위치로 뺐을 때 다른 값이 지워진다. 위치의 값이 다르면 그 빼기는 버려야 한다.
  it('leaves the list unchanged when the value at that position is no longer the expected one', () => {
    expect(removeAt(['a', '-c', 'b'], 2, '-c')).toEqual(['a', '-c', 'b']);
  });
});

describe('isWholeFileBroken', () => {
  // 잡는 결함: 한 키만 틀린 것을 파일 전체가 깨진 것으로 보아 모든 설정 입력을 막는다(명세 7절 •2는 틀린 키만 알린다).
  it('is true only for an error without a key', () => {
    expect(isWholeFileBroken([{ key: 'memory.maxArchiveSnapshots', message: 'out of range' }])).toBe(false);
    expect(isWholeFileBroken([])).toBe(false);
    expect(isWholeFileBroken([{ message: 'not json' }])).toBe(true);
  });
});

describe('shellOptions', () => {
  // 잡는 결함: 설정 파일에 목록에 없는 셸 경로가 있으면 칸이 그 값을 잃고, 다른 값을 고르기 전까지 저장 값을 잘못 보여 준다.
  it('keeps a stored shell that is not in the fixed list', () => {
    const values = shellOptions('/opt/homebrew/bin/fish').map((o) => o.value);
    expect(values).toContain('/opt/homebrew/bin/fish');
    expect(values).toContain('/bin/zsh');
  });

  it('maps the default (null) to the empty value and adds nothing for a listed shell', () => {
    const values = shellOptions(null).map((o) => o.value);
    expect(values[0]).toBe('');
    expect(values.filter((v) => v === '/bin/zsh')).toHaveLength(1);
  });
});

describe('matchPages', () => {
  const label = (key: string) => ({ 'settings.nav.usage': '사용량', 'settings.row.snow': '눈 내리기' })[key] ?? key;
  const rows = { usage: ['settings.nav.usage'], appearance: ['settings.row.snow'] };

  // 잡는 결함: 빈 검색어에서 페이지가 사라지거나, 줄 이름으로 찾은 페이지가 빠진다.
  it('keeps every page for an empty query and finds a page by one of its row names', () => {
    const all = ['usage', 'appearance'] as const;
    expect(matchPages([...all], '', label, rows)).toEqual(['usage', 'appearance']);
    expect(matchPages([...all], '눈', label, rows)).toEqual(['appearance']);
    expect(matchPages([...all], '사용', label, rows)).toEqual(['usage']);
  });
});
