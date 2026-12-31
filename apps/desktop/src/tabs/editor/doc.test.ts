// 편집기 탭의 저장과 바깥 변경 따라가기(spec/02 6.3절). fs는 메모리 가짜이고, version은 백엔드처럼 내용으로 정해진다.
// expectedVersion null은 '없을 때만 만든다(있으면 conflict)'다(D4.1).
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { FileDoc, SAVE_DELAY_MS, SETTLE_LIMIT_MS, type DocFs } from './doc';
import { joined } from './text';

const PATH = '/ws/a/x.ts';
const versionOf = (text: string) => `v:${text}`;

function fakeFs(initial: string) {
  const files = new Map<string, string>([[PATH, initial]]);
  const writes: { content: string; expected: string | null }[] = [];
  /** 쓰기를 붙잡는다(풀기 전까지 답하지 않는다). 쓰기는 디스크에 바로 닿고 답만 늦는다. */
  let hold: Promise<void> | null = null;
  /** 다음 쓰기 직전에 한 번 부른다(그 사이 바깥 변경). */
  let beforeWrite: (() => void) | null = null;
  /** 이 길이를 넘는 내용은 force 없이 읽으면 큰 파일이다(백엔드의 큰 파일 확인 기준을 줄인 것). */
  let largeAt = Infinity;
  const fs: DocFs = {
    async read(path, { force } = {}) {
      const text = files.get(path);
      if (text === undefined) throw { kind: 'not-found', message: 'gone' };
      if (text.length > largeAt && !force) return { content: null, version: `size:${text.length}`, binary: false, tooLarge: true };
      return { content: [text], version: versionOf(text), binary: false, tooLarge: false };
    },
    async write(path, pieces, expected) {
      const content = [...pieces].join('');
      const before = beforeWrite;
      beforeWrite = null;
      before?.();
      const disk = files.get(path);
      const diskVersion = disk === undefined ? null : versionOf(disk);
      if (expected === null ? diskVersion !== null : diskVersion !== expected) {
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
    setLargeAt(n: number) {
      largeAt = n;
    },
  };
}

async function openDoc(initial: string | null = 'a') {
  const disk = fakeFs(initial ?? '');
  if (initial === null) disk.files.delete(PATH);
  const doc = new FileDoc(disk.fs, PATH);
  await doc.open();
  let text = joined(doc.text);
  doc.attach({ getText: () => [text], setText: (t) => (text = joined(t)) });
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
  // 잡는 결함: 큰 파일 안내에서 '그래도 열기'를 눌러도 다시 force 없이 읽어 계속 안내만 보이거나, 연 뒤 바깥 변경을 다시 읽을
  // 때 force를 잊어 편집 중인 탭이 큰 파일 안내로 바뀐다(spec/02 6.3절 500MB 확인).
  it('opens a large file once confirmed and keeps reading it in full', async () => {
    const disk = fakeFs('0123456789');
    disk.setLargeAt(5);
    const doc = new FileDoc(disk.fs, PATH);
    await doc.open();
    expect(doc.status().kind).toBe('tooLarge');
    const opened = doc.openAnyway();
    // 읽는 동안 단추가 남으면, 여러 번 눌러 큰 파일을 겹쳐 읽다 메모리가 바닥난다.
    expect(doc.status().kind).toBe('loading');
    await opened;
    expect(doc.status().kind).toBe('ready');
    disk.files.set(PATH, 'abcdefghij');
    await doc.externalChange();
    expect(doc.status().kind).toBe('ready');
    expect(doc.band()).toBe(false);
  });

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

  // 잡는 결함: 닫기 확인을 모을 때의 저장이 도는 동안 더 친 글을 저장하지 않고 닫는다(워크스페이스를 닫으면 뒤늦은 쓰기는 뿌리 밖으로 거절된다).
  it('settles what was typed while the closing save was running', async () => {
    const { doc, disk, type } = await openDoc('a');
    const release = disk.holdWrites();
    type('ab');
    const settled = doc.settle();
    await settle();
    expect(disk.files.get(PATH)).toBe('ab');
    type('abc');
    release();
    expect(await settled).toBe(true);
    expect(disk.files.get(PATH)).toBe('abc');
  });

  // 잡는 결함: 저장이 멈추면(네트워크 볼륨 등) 닫기 확인도 창 닫기 시한도 시작되지 않는다.
  it('gives up settling after the time limit while a save hangs', async () => {
    const { doc, disk, type } = await openDoc('a');
    disk.holdWrites();
    type('ab');
    let result: boolean | undefined;
    void doc.settle().then((r) => (result = r));
    await vi.advanceTimersByTimeAsync(SETTLE_LIMIT_MS - 1);
    expect(result).toBeUndefined();
    await vi.advanceTimersByTimeAsync(1);
    expect(result).toBe(false);
  });

  // 잡는 결함: 시한을 넘겨 '저장하지 못함'으로 확인받은 탭의 저장을 앱 종료가 다시 기다려 종료가 늦어진다.
  it('does not make quitting wait again for a save that already timed out', async () => {
    const { doc, disk, type } = await openDoc('a');
    disk.holdWrites();
    type('ab');
    const settled = doc.settle();
    await vi.advanceTimersByTimeAsync(SETTLE_LIMIT_MS);
    expect(await settled).toBe(false);
    let done = false;
    void doc.quitFlush().then(() => (done = true));
    await settle();
    expect(done).toBe(true);
  });

  // 잡는 결함: 되돌리기로 디스크 내용에 돌아오거나 디스크가 내 수정과 같아져도 '저장 실패' 표시(제목 점·닫기 확인)가 남는다.
  it('clears the failed mark once nothing is left unsaved', async () => {
    const { doc, disk, type } = await openDoc('a');
    const write = disk.fs.write;
    disk.fs.write = async () => {
      throw { kind: 'io', message: 'disk full' };
    };
    type('ab');
    await doc.flush();
    expect(doc.saveFailed()).toBe(true);
    type('a');
    expect(doc.saveFailed()).toBe(false);

    type('ab');
    await doc.flush();
    expect(doc.saveFailed()).toBe(true);
    disk.files.set(PATH, 'ab');
    await doc.externalChange();
    expect(doc.saveFailed()).toBe(false);
    disk.fs.write = write;
  });

  // 잡는 결함: 다시 만들려던 사이 바깥에서 같은 파일이 생겼는데 그 파일을 덮어쓴다(띠로 물어야 한다).
  it('raises the band instead of overwriting a file recreated outside', async () => {
    const { doc, disk, type } = await openDoc('a');
    disk.files.delete(PATH);
    await doc.externalChange();
    disk.files.set(PATH, 'outside');
    type('mine');
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(disk.files.get(PATH)).toBe('outside');
    expect(doc.band()).toBe(true);
    expect(joined(doc.theirs() as string[])).toBe('outside');
  });

  // 잡는 결함: 앱을 다시 켤 때 지워진 파일의 탭이 '열 수 없음'으로 막혀, 고쳐서 다시 만들 수 없다.
  it('opens a missing file as a deleted, empty file that edits recreate', async () => {
    const { doc, disk, type } = await openDoc(null);
    expect(doc.status().kind).toBe('ready');
    expect(doc.deleted()).toBe(true);
    expect(joined(doc.text)).toBe('');
    type('new');
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(disk.files.get(PATH)).toBe('new');
    expect(doc.deleted()).toBe(false);
  });

  // 잡는 결함: 닫기 직전 마지막 저장이 실패해도 표시가 없어 수정이 말없이 사라진다.
  it('marks a failed save until a later save succeeds', async () => {
    const { doc, disk, type } = await openDoc('a');
    const write = disk.fs.write;
    disk.fs.write = async () => {
      throw { kind: 'io', message: 'disk full' };
    };
    type('ab');
    await doc.flush();
    expect(doc.saveFailed()).toBe(true);
    disk.fs.write = write;
    type('abc');
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(disk.files.get(PATH)).toBe('abc');
    expect(doc.saveFailed()).toBe(false);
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

  // 잡는 결함: 계속 자라는 큰 로그를 열어 두면 알림마다 전체 읽기가 줄에 쌓여, 파일이 멈춘 뒤에도 끝없이 읽고 메모리가 는다. 묶느라 마지막
  // 변경을 놓치면 옛 내용이 남는다.
  it('folds the changes that arrive during a read into one more read', async () => {
    const { doc, disk, text } = await openDoc('0');
    const read = disk.fs.read;
    let reads = 0;
    disk.fs.read = async (path, force) => {
      reads++;
      const r = await read(path, force);
      await new Promise((done) => setTimeout(done, 1000));
      return r;
    };
    for (let i = 1; i <= 9; i++) {
      disk.files.set(PATH, String(i));
      void doc.externalChange();
      await vi.advanceTimersByTimeAsync(100);
    }
    await vi.advanceTimersByTimeAsync(60_000);
    expect(reads).toBe(2);
    expect(text()).toBe('9');
  });

  // 잡는 결함: 저장하지 않은 수정이 있는 탭이 바깥 변경을 덮어쓰거나(자동 저장이 이어진다) 내 수정을 버린다.
  it('stops saving and raises the band when the tab has edits', async () => {
    const { doc, disk, type, text } = await openDoc('a');
    type('mine');
    disk.files.set(PATH, 'outside');
    await doc.externalChange();
    expect(doc.band()).toBe(true);
    expect(joined(doc.theirs() as string[])).toBe('outside');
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

  // 잡는 결함: 띠가 뜬 뒤 파일이 지워진 채 '디스크 것으로'를 누르면 버리려던 내 수정이 남는다.
  it('keep-disk on a deleted file drops my edits and shows it as deleted', async () => {
    const { doc, disk, type, text } = await openDoc('a');
    type('mine');
    disk.files.set(PATH, 'outside');
    await doc.externalChange();
    disk.files.delete(PATH);
    await doc.keepDisk();
    expect(text()).toBe('a');
    expect(doc.deleted()).toBe(true);
    expect(doc.band()).toBe(false);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS * 2);
    expect(disk.files.has(PATH)).toBe(false);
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

describe('line endings', () => {
  // 잡는 결함: 화면은 LF로 들고 있어 CRLF 파일이 열기만 해도 수정된 것으로 보이고, 닫을 때 LF로 덮어쓴다.
  it('does not write a CRLF file that was only opened and closed', async () => {
    const { doc, disk } = await openDoc('a\r\nb\r\n');
    await doc.flush();
    await settle();
    expect(doc.dirty()).toBe(false);
    expect(disk.writes).toEqual([]);
  });

  // 잡는 결함: 고쳐 저장하면 CRLF 파일의 모든 줄이 LF로 바뀐다.
  it('saves an edited CRLF file with its own line endings', async () => {
    const { doc, disk, type } = await openDoc('a\r\nb\r\n');
    type('a\nB\n');
    await doc.flush();
    expect(disk.writes.map((w) => w.content)).toEqual(['a\r\nB\r\n']);
  });

  // 잡는 결함: 줄 끝 표기만 다른 바깥 변경에 깨끗한 탭이 충돌 띠를 띄운다.
  it('shows no conflict band on a clean tab when CRLF text changes outside', async () => {
    const { doc, disk, text } = await openDoc('a\r\nb\r\n');
    disk.files.set(PATH, 'a\r\nb\r\nc\r\n');
    await doc.externalChange();
    expect(doc.band()).toBe(false);
    expect(text()).toBe('a\nb\nc\n');
    expect(doc.dirty()).toBe(false);
  });

  // 잡는 결함: 내 수정과 같은 내용으로 바깥에서 바뀌었는데 줄 끝이 달라 충돌로 본다.
  it('treats an outside change equal to my edit as no conflict even if the line endings differ', async () => {
    const { doc, disk, type } = await openDoc('a\n');
    type('a\nb\n');
    disk.files.set(PATH, 'a\r\nb\r\n');
    await doc.externalChange();
    expect(doc.band()).toBe(false);
  });

  // 잡는 결함: 내 수정이 있는 채 바깥에서 바뀐 섞인 파일을 '내 버전 유지'로 덮을 때, 디스크의 줄 번호를 내 글에 그대로 대어 다른 줄의 줄 끝이 바뀐다.
  it('fits the mixed line endings of the disk to my text when it takes over the file', async () => {
    const { doc, disk, type } = await openDoc('a\r\nb\r\nc\n');
    type('new\na\nb\nc\n');
    disk.files.set(PATH, 'a\r\nb\r\nc\nd\r\n');
    await doc.externalChange();
    expect(doc.band()).toBe(true);
    await doc.keepMine();
    expect(disk.writes.at(-1)!.content).toBe('new\r\na\r\nb\r\nc\r\n');
    disk.files.set(PATH, 'x\r\na\nb\r\nc\r\n');
    type('0\nx\na\nb\nc\n');
    await doc.externalChange();
    await doc.keepMine();
    expect(disk.writes.at(-1)!.content).toBe('0\r\nx\r\na\nb\r\nc\r\n');
  });

  // 잡는 결함: 줄 끝 표기만 바뀐 바깥 변경(내용은 같다)이 내 수정이 있는 탭에 충돌 띠를 띄워 저장이 멈춘다.
  it('treats an outside change that only swaps line endings as no conflict and keeps saving my edit', async () => {
    const { doc, disk, type } = await openDoc('a\nb\n');
    type('a\nB\n');
    disk.files.set(PATH, 'a\r\nb\r\n');
    await doc.externalChange();
    expect(doc.band()).toBe(false);
    await doc.flush();
    // 새 줄 끝(CRLF)으로, 바깥 변경 뒤의 version을 기준으로 쓴다.
    expect(disk.writes.map((w) => [w.content, w.expected])).toEqual([['a\r\nB\r\n', 'v:a\r\nb\r\n']]);
  });

  // 잡는 결함: 줄 끝만 바뀐 바깥 변경을 따라갈 때, 섞인 줄 끝을 위에 줄을 더 넣은 내 글의 엉뚱한 줄에 댄다.
  it('fits newly mixed line endings to my unsaved text', async () => {
    const { doc, disk, type } = await openDoc('a\nb\nc\n');
    type('new\na\nb\nc\n');
    disk.files.set(PATH, 'a\r\nb\nc\r\n');
    await doc.externalChange();
    await doc.flush();
    expect(disk.writes.at(-1)!.content).toBe('new\r\na\r\nb\nc\r\n');
  });

  // 잡는 결함: 원격 연결이 끊긴 사이의 저장이 실패한 채 남아, 다시 붙어도 더 칠 때까지 원격 파일에 반영되지 않는다.
  it('saves what a lost connection kept from being saved once the file is seen again', async () => {
    const { doc, disk, type } = await openDoc('a');
    disk.onNextWrite(() => {
      throw { kind: 'unavailable', message: 'offline' };
    });
    type('ab');
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(doc.saveFailed()).toBe(true);
    await doc.externalChange();
    expect(disk.files.get(PATH)).toBe('ab');
    expect(doc.saveFailed()).toBe(false);
  });
});
