// 편집기 탭의 저장과 바깥 변경 따라가기(spec/02 6.3절). fs는 메모리 가짜이고, version은 백엔드처럼 내용으로 정해진다.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { FileDoc, SAVE_DELAY_MS, type DocFs } from './doc';

const PATH = '/ws/a/x.ts';
const versionOf = (text: string) => `v:${text}`;

function fakeFs(initial: string) {
  const files = new Map<string, string>([[PATH, initial]]);
  const writes: { content: string; expected: string | null }[] = [];
  /** 쓰기를 붙잡는다(풀기 전까지 답하지 않는다). 쓰기는 디스크에 바로 닿고 답만 늦는다. */
  let hold: Promise<void> | null = null;
  /** 다음 쓰기 직전에 한 번 부른다(그 사이 바깥 변경). */
  let beforeWrite: (() => void) | null = null;
  const fs: DocFs = {
    async read(path) {
      const text = files.get(path);
      if (text === undefined) throw { kind: 'not-found', message: 'gone' };
      return { content: text, version: versionOf(text), binary: false, tooLarge: false };
    },
    async write(path, content, expected) {
      beforeWrite?.();
      beforeWrite = null;
      const disk = files.get(path);
      if (expected !== null && (disk === undefined ? null : versionOf(disk)) !== expected) {
        throw { kind: 'conflict', message: 'changed', data: { diskVersion: disk === undefined ? null : versionOf(disk) } };
      }
      files.set(path, content);
      writes.push({ content, expected });
      if (hold) await hold;
      return { version: versionOf(content) };
    },
  };
  return {
    fs,
    files,
    writes,
    holdWrites() {
      let release: () => void = () => {};
      hold = new Promise((r) => (release = r));
      return () => {
        hold = null;
        release();
      };
    },
    onNextWrite(fn: () => void) {
      beforeWrite = fn;
    },
  };
}

async function openDoc(initial = 'a') {
  const disk = fakeFs(initial);
  const doc = new FileDoc(disk.fs, PATH);
  await doc.open();
  let text = doc.text;
  doc.attach({ getText: () => text, setText: (t) => (text = t) });
  const type = (t: string) => {
    text = t;
    doc.edited();
  };
  return { doc, disk, type, text: () => text };
}

const settle = () => vi.advanceTimersByTimeAsync(0);

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

describe('saving', () => {
  // 잡는 결함: 입력마다 저장하거나, 연속 입력 중에도 첫 입력 1초 뒤에 저장한다(멈춘 뒤 1초가 아니다).
  it('saves once, one second after the typing stops', async () => {
    const { disk, type } = await openDoc('a');
    type('ab');
    await vi.advanceTimersByTimeAsync(600);
    type('abc');
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS - 1);
    expect(disk.writes).toEqual([]);
    await vi.advanceTimersByTimeAsync(1);
    expect(disk.writes).toEqual([{ content: 'abc', expected: versionOf('a') }]);
  });

  // 잡는 결함: 1초가 지나기 전에 탭을 닫으면 마지막 수정이 사라진다.
  it('writes pending edits right away when the tab closes', async () => {
    const { doc, disk, type } = await openDoc('a');
    type('ab');
    void doc.flush();
    doc.dispose();
    await settle();
    expect(disk.files.get(PATH)).toBe('ab');
  });

  // 잡는 결함: 지워진 파일을 고치면 지난 version으로 써서 conflict가 나고 저장이 영영 안 된다(VS Code는 다시 만든다).
  it('recreates a deleted file once it is edited again', async () => {
    const { doc, disk, type } = await openDoc('a');
    disk.files.delete(PATH);
    await doc.externalChange();
    expect(doc.deleted()).toBe(true);
    type('b');
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(disk.files.get(PATH)).toBe('b');
    expect(doc.deleted()).toBe(false);
    expect(doc.band()).toBe(false);
  });
});

describe('outside changes', () => {
  // 잡는 결함: 고친 것이 없는 탭이 바깥 변경을 따라가지 않아 옛 내용을 보인다.
  it('reloads a tab without edits', async () => {
    const { doc, disk, text } = await openDoc('a');
    disk.files.set(PATH, 'outside');
    await doc.externalChange();
    expect(text()).toBe('outside');
    expect(doc.band()).toBe(false);
  });

  // 잡는 결함: 저장하지 않은 수정이 있는 탭이 바깥 변경을 덮어쓰거나(자동 저장이 이어진다) 내 수정을 버린다.
  it('stops saving and raises the band when the tab has edits', async () => {
    const { doc, disk, type, text } = await openDoc('a');
    type('mine');
    disk.files.set(PATH, 'outside');
    await doc.externalChange();
    expect(doc.band()).toBe(true);
    expect(doc.theirs()).toBe('outside');
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS * 3);
    type('mine2');
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS * 3);
    expect(disk.writes).toEqual([]);
    expect(disk.files.get(PATH)).toBe('outside');
    expect(text()).toBe('mine2');
  });

  // 잡는 결함: 저장이 디스크에 닿은 뒤 답이 오기 전에 감시 메아리가 오면, 그 사이 더 친 글 때문에 바깥 변경으로 보고 띠를 띄운다.
  it('ignores the watch echo of its own save while typing goes on', async () => {
    const { doc, disk, type, text } = await openDoc('a');
    const release = disk.holdWrites();
    type('ab');
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(disk.files.get(PATH)).toBe('ab');
    type('abc');
    const checked = doc.externalChange();
    release();
    await checked;
    expect(doc.band()).toBe(false);
    expect(text()).toBe('abc');
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(disk.files.get(PATH)).toBe('abc');
  });

  // 잡는 결함: '내 것으로'가 옛 version으로 써서 늘 conflict가 나거나, 그 사이 또 바뀐 파일을 덮어쓴다.
  it('keep-mine writes over the re-read version and raises the band again if the file changed in between', async () => {
    const { doc, disk, type } = await openDoc('a');
    type('mine');
    disk.files.set(PATH, 'outside');
    await doc.externalChange();

    disk.onNextWrite(() => disk.files.set(PATH, 'again'));
    await doc.keepMine();
    expect(doc.band()).toBe(true);
    expect(disk.files.get(PATH)).toBe('again');

    await doc.keepMine();
    expect(doc.band()).toBe(false);
    expect(disk.files.get(PATH)).toBe('mine');
    expect(disk.writes.at(-1)).toEqual({ content: 'mine', expected: versionOf('again') });
  });
});
