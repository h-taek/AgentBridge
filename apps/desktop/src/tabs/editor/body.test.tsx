// 편집기 탭 몸체가 감시 알림을 제 파일에 잇는 일. fs·core 연결·Tauri는 가짜다.
import { createSignal } from 'solid-js';
import { render } from 'solid-js/web';
import { describe, expect, it, vi } from 'vitest';
import type { FsChanges } from '../../panels/files/api';

const files = new Map<string, string>();
const listeners: ((c: FsChanges) => void)[] = [];
let writeError: unknown = null;

vi.mock('../../panels/files/api', () => ({
  fsReadText: async (path: string) => {
    const text = files.get(path);
    if (text === undefined) throw { kind: 'not-found', message: 'gone' };
    return { content: [text], version: `v:${text}`, binary: false, tooLarge: false };
  },
  fsWriteText: async (path: string, pieces: Iterable<string>, expected: string | null) => {
    const content = [...pieces].join('');
    if (writeError) throw writeError;
    const disk = files.get(path);
    // null은 없을 때만 만든다(fs_write와 같다).
    if ((disk === undefined ? null : `v:${disk}`) !== expected) {
      throw { kind: 'conflict', message: 'changed', data: { diskVersion: disk === undefined ? null : `v:${disk}` } };
    }
    files.set(path, content);
    return { version: `v:${content}` };
  },
  onFsChanges: (fn: (c: FsChanges) => void) => {
    listeners.push(fn);
    return () => undefined;
  },
}));
vi.mock('../../panels/files/roots', () => ({ rootsOf: (p: string) => [p] }));
vi.mock('@tauri-apps/api/path', () => ({ homeDir: async () => '/Users/me' }));
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => undefined }));
vi.mock('../../overlays', () => ({ toast: async () => null, confirm: async () => null }));
vi.mock('../../core/client', () => ({
  request: async () => [],
  on: () => () => undefined,
  onReady: () => () => undefined,
  onWorkspaces: () => () => undefined,
  setWorkspaces: async () => ({ workspaces: [] }),
}));
vi.mock('../../app_store/api', () => ({
  readAppSettings: async () => ({}),
  readWindowState: async () => null,
  writeWindowState: async () => undefined,
}));

const { EditorBody } = await import('./Body');
const { monaco } = await (await import('./monaco/load')).loadMonaco();
const kind = (await import('./index')).default;

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
const emit = (c: FsChanges) => listeners.forEach((l) => l(c));

/** 이 자리에 뜬 편집기. 비교 화면이 떠 있으면 `side`로 그 안의 것을 고른다. */
const editorIn = (el: HTMLElement, side = '.eb:not(.compare)') =>
  monaco.editor.getEditors().filter((e) => el.querySelector(side)?.contains(e.getContainerDomNode()));
const textIn = (el: HTMLElement) => editorIn(el)[0]?.getValue();
const typeOver = (editor: ReturnType<typeof editorIn>[number], text: string) =>
  editor.executeEdits('test', [{ range: editor.getModel()!.getFullModelRange(), text }]);
const readOnly = (editor: ReturnType<typeof editorIn>[number]) => editor.getOption(monaco.editor.EditorOption.readOnly);

describe('editor tab line wrapping', () => {
  // 잡는 결함: 줄바꿈이 처음 연 파일로 한 번 정해져, 같은 탭에서 텍스트를 구조화 파일로 바꾸면 줄바꿈이 남거나 텍스트가 가로로 밀린다.
  // 이미 못 잡는 이유: 기존 편집기 시험은 줄바꿈 클래스나 파일 종류별 설정을 보지 않는다.
  // 기대값 출처: 사용자 요청(텍스트는 폭에 맞춰 줄바꿈, 구조화 파일은 가로 스크롤).
  // 경우: 텍스트 → 구조화 → 텍스트 순서로 같은 탭의 경로를 바꾼다(두 방향 전환).
  it('wraps a text file, unwraps a structured one, and follows the path in the same tab', async () => {
    files.set('/notes/README.md', '# title');
    files.set('/data/rows.csv', 'a,b,c');
    const [path, setPath] = createSignal('/notes/README.md');
    const el = document.createElement('div');
    document.body.append(el);
    const wrapped = () => editorIn(el)[0].getOption(monaco.editor.EditorOption.wordWrap) === 'on';
    const dispose = render(
      () => (
        <EditorBody
          tab={{ id: 'e2', kind: 'editor', title: 'x', data: { path: path() } }}
          visible={true}
          focused={false}
        />
      ),
      el,
    );
    await settle();
    expect(wrapped()).toBe(true);

    setPath('/data/rows.csv');
    await settle();
    expect(wrapped()).toBe(false);

    setPath('/notes/README.md');
    await settle();
    expect(wrapped()).toBe(true);
    dispose();
  });
});

describe('editor tab and the file watcher', () => {
  // 잡는 결함: 알림을 workspacePath로 거르면 core 설정 파일(workspacePath null)의 바깥 변경을 놓치고, 이름을 바꾼 뒤에는 옛 경로로
  // 거르거나 새 경로로 다시 붙지 않아 바깥 변경을 놓친다.
  it('follows changes of the core settings file and of a renamed file', async () => {
    files.set('/core/settings.json', '{}');
    const [path, setPath] = createSignal('/core/settings.json');
    const el = document.createElement('div');
    document.body.append(el);
    const dispose = render(
      () => (
        <EditorBody
          tab={{ id: 'e1', kind: 'editor', title: 'settings.json', data: { path: path() } }}
          visible={true}
          focused={false}
        />
      ),
      el,
    );
    const content = () => textIn(el);
    await settle();
    expect(content()).toBe('{}');

    files.set('/core/settings.json', '{"a":1}');
    emit({ workspacePath: null, changes: [{ path: '/core/settings.json', kind: 'modify' }] });
    await settle();
    expect(content()).toBe('{"a":1}');

    files.set('/core/s2.json', files.get('/core/settings.json')!);
    files.delete('/core/settings.json');
    setPath('/core/s2.json');
    await settle();
    files.set('/core/s2.json', 'renamed');
    emit({ workspacePath: '/ws/a', changes: [{ path: '/core/s2.json', kind: 'modify' }] });
    await settle();
    expect(content()).toBe('renamed');
    dispose();
  });

  // 잡는 결함: md 파일이 원문 편집기로 열리거나, 미리보기가 바깥에서 바뀐 내용을 따라가지 않거나, 단추로 원문 편집기에 가지 못한다.
  it('opens a markdown file as a rendered preview that follows outside changes and switches to the source editor', async () => {
    files.set('/ws/README.md', '# One');
    const el = document.createElement('div');
    document.body.append(el);
    const dispose = render(
      () => <EditorBody tab={{ id: 'm1', kind: 'editor', title: 'README.md', data: { path: '/ws/README.md' } }} visible={true} focused={false} />,
      el,
    );
    const preview = () => el.querySelector('[data-probe="tab.editor.preview"]');
    await settle();
    expect(preview()!.querySelector('h1')!.textContent).toBe('One');
    expect(el.querySelector<HTMLElement>('.eb')!.hidden).toBe(true);

    files.set('/ws/README.md', '# Two');
    emit({ workspacePath: '/ws', changes: [{ path: '/ws/README.md', kind: 'modify' }] });
    await settle();
    expect(preview()!.querySelector('h1')!.textContent).toBe('Two');

    el.querySelector<HTMLElement>('[data-probe="tab.editor.mdmode"]')!.click();
    await settle();
    expect(preview()).toBeNull();
    expect(el.querySelector<HTMLElement>('.eb')!.hidden).toBe(false);
    expect(textIn(el)).toBe('# Two');
    dispose();
  });

  // 잡는 결함: 감시가 넘쳐 온 '다시 읽어라'(rescan, 경로는 위 폴더)를 편집기가 제 파일의 변경으로 보지 않아 바깥 변경을 놓친다.
  it('rechecks its file when a folder above it is rescanned', async () => {
    files.set('/ws/r/deep/a.ts', 'one');
    const el = document.createElement('div');
    document.body.append(el);
    const dispose = render(
      () => (
        <EditorBody
          tab={{ id: 'e3', kind: 'editor', title: 'a.ts', data: { path: '/ws/r/deep/a.ts' } }}
          visible={true}
          focused={false}
        />
      ),
      el,
    );
    await settle();
    files.set('/ws/r/deep/a.ts', 'two');
    emit({ workspacePath: '/ws/r', changes: [{ path: '/ws/r', kind: 'rescan' }] });
    await settle();
    expect(textIn(el)).toBe('two');
    dispose();
  });

  // 잡는 결함: 닫기·끝내기 직전 마지막 저장이 실패하거나 충돌해도 확인 창에 오르지 않아 수정이 말없이 사라진다.
  it('asks before closing when the last save fails or conflicts', async () => {
    const tab = { id: 'e2', kind: 'editor' as const, title: 'x.ts', data: { path: '/ws/a/x.ts' } };
    const el = document.createElement('div');
    document.body.append(el);
    const mount = (path: string, content: string) => {
      files.set(path, content);
      el.replaceChildren();
      return render(() => <EditorBody tab={{ ...tab, data: { path } }} visible={true} focused={false} />, el);
    };
    const type = (text: string) => {
      typeOver(editorIn(el)[0], text);
    };

    // 쓰기 오류: 탭 제목에 표시가 남고 확인 창 줄이 된다.
    let dispose = mount('/ws/a/x.ts', 'a');
    await settle();
    writeError = { kind: 'io', message: 'disk full' };
    type('mine');
    const tabWith = { ...tab, data: { path: '/ws/a/x.ts' } };
    expect(await kind.discardItem!(tabWith)).toMatchObject({ label: 'x.ts' });
    expect(kind.title(tabWith)).not.toBe('x.ts');
    writeError = null;
    dispose();
    await settle();

    // 충돌: 바깥에서 바뀐 파일을 덮어쓰지 않고 확인 창 줄이 된다.
    dispose = mount('/ws/a/x.ts', 'a');
    await settle();
    type('mine');
    files.set('/ws/a/x.ts', 'outside');
    expect(await kind.discardItem!(tabWith)).toMatchObject({ label: 'x.ts' });
    expect(files.get('/ws/a/x.ts')).toBe('outside');
    dispose();
  });

  // 잡는 결함: 종료 확인을 통과한 뒤 저장을 기다리는 동안에도 입력이 들어가, 그 입력은 저장되지 않고 사라진다.
  it('locks the editor and saves its text when the app quits', async () => {
    const { runBeforeQuit } = await import('../../shell/quit');
    files.set('/ws/a/q.ts', 'a');
    const el = document.createElement('div');
    document.body.append(el);
    const dispose = render(
      () => <EditorBody tab={{ id: 'e3', kind: 'editor', title: 'q.ts', data: { path: '/ws/a/q.ts' } }} visible={true} focused={false} />,
      el,
    );
    await settle();
    const view = editorIn(el)[0];
    typeOver(view, 'mine');
    const quitting = runBeforeQuit();
    expect(readOnly(view)).toBe(true);
    await quitting;
    expect(files.get('/ws/a/q.ts')).toBe('mine');
    dispose();
  });

  // 잡는 결함: 비교 화면이 떠 있을 때 종료 확인을 통과해도 오른쪽(내 것) 편집기가 안 잠겨, 저장을 기다리는 동안 친 글이 사라진다.
  it('locks the right side of the comparison when the app quits', async () => {
    const { runBeforeQuit } = await import('../../shell/quit');
    files.set('/ws/a/c.ts', 'a');
    const el = document.createElement('div');
    document.body.append(el);
    const dispose = render(
      () => <EditorBody tab={{ id: 'e4', kind: 'editor', title: 'c.ts', data: { path: '/ws/a/c.ts' } }} visible={true} focused={false} />,
      el,
    );
    await settle();
    const view = editorIn(el)[0];
    typeOver(view, 'mine');
    files.set('/ws/a/c.ts', 'outside');
    emit({ workspacePath: '/ws/a', changes: [{ path: '/ws/a/c.ts', kind: 'modify' }] });
    await settle();
    el.querySelector<HTMLButtonElement>('.eband .bb')!.click();
    await settle();
    const right = editorIn(el, '.eb.compare').find((e) => !readOnly(e))!;
    expect(right).toBeDefined();
    const quitting = runBeforeQuit();
    expect(readOnly(right)).toBe(true);
    await quitting;
    dispose();
  });

  // 잡는 결함: 비교 화면의 오른쪽(내 것)에서 친 글이 문서의 수정 세대에 안 이어져, 종료 확인을 통과한 뒤 친 글을 닫기가 놓친다.
  it('counts typing in the right side of the comparison as an edit after the close confirm', async () => {
    files.set('/ws/a/d.ts', 'a');
    const tab = { id: 'e5', kind: 'editor' as const, title: 'd.ts', data: { path: '/ws/a/d.ts' } };
    const el = document.createElement('div');
    document.body.append(el);
    const dispose = render(() => <EditorBody tab={tab} visible={true} focused={false} />, el);
    await settle();
    const view = editorIn(el)[0];
    typeOver(view, 'mine');
    files.set('/ws/a/d.ts', 'outside');
    emit({ workspacePath: '/ws/a', changes: [{ path: '/ws/a/d.ts', kind: 'modify' }] });
    await settle();
    el.querySelector<HTMLButtonElement>('.eband .bb')!.click();
    await settle();
    expect(await kind.discardItem!(tab)).toMatchObject({ label: 'd.ts' }); // 확인을 모음
    expect(kind.changedSinceDiscard!(tab)).toBe(false);
    const right = editorIn(el, '.eb.compare').find((e) => !readOnly(e))!;
    typeOver(right, 'mine more');
    expect(kind.changedSinceDiscard!(tab)).toBe(true);
    dispose();
  });

  // 잡는 결함: 섞인 줄 끝을 고친 자리와 함께 옮기지 않아, 줄을 지웠다 되돌리면 그 줄의 줄 끝이 바뀐 채 저장된다.
  it('gives a deleted line its own line end back when the deletion is undone', async () => {
    files.set('/ws/a/m.txt', 'a\r\nb\nc\r\nd\r\n');
    const tab = { id: 'e6', kind: 'editor' as const, title: 'm.txt', data: { path: '/ws/a/m.txt' } };
    const el = document.createElement('div');
    document.body.append(el);
    const dispose = render(() => <EditorBody tab={tab} visible={true} focused={false} />, el);
    await settle();
    const model = editorIn(el)[0].getModel()!;
    const edit = (range: [number, number, number, number], text: string) => {
      model.pushStackElement();
      model.pushEditOperations([], [{ range: new monaco.Range(...range), text }], () => null);
    };
    edit([1, 1, 1, 1], 'top\n');
    edit([2, 1, 4, 1], '');
    model.undo();
    dispose();
    await settle();
    expect(files.get('/ws/a/m.txt')).toBe('top\r\na\r\nb\nc\r\nd\r\n');
  });
});

describe('table view', () => {
  // 잡는 결함: 표에서 고친 글이 문서에 이어지지 않아 저장되지 않거나, 원문으로 바꾸면 고친 글이 사라지거나, 다시 열 때 마지막에 본 방식을 잊는다.
  it('saves a cell typed in the table, shows it in the raw text and reopens the way it was viewed', async () => {
    files.set('/ws/a/t.csv', 'k,v\r\none,"1, 2"\r\ntwo,2\r\n');
    const tab = { id: 'e7', kind: 'editor' as const, title: 't.csv', data: { path: '/ws/a/t.csv' } };
    const open = async () => {
      const el = document.createElement('div');
      document.body.append(el);
      const dispose = render(() => <EditorBody tab={tab} visible={true} focused={false} />, el);
      await settle();
      return { el, dispose };
    };
    const first = await open();
    const cell = [...first.el.querySelectorAll<HTMLElement>('.tb-row .tb-cell')].find((c) => c.textContent === '1, 2')!;
    cell.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, button: 0 }));
    cell.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, button: 0 }));
    await settle();
    const input = first.el.querySelector<HTMLTextAreaElement>('textarea.tb-edit')!;
    input.value = '1, 3';
    input.dispatchEvent(new InputEvent('input', { bubbles: true }));
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', code: 'Enter', bubbles: true }));
    first.el.querySelector<HTMLElement>('[data-probe="tab.editor.tablemode"]')!.click();
    await settle();
    expect(textIn(first.el)).toBe('k,v\none,"1, 3"\ntwo,2\n');
    first.dispose();
    await settle();
    expect(files.get('/ws/a/t.csv')).toBe('k,v\r\none,"1, 3"\r\ntwo,2\r\n');

    const second = await open();
    expect(second.el.querySelector('.tb')).toBeNull();
    second.el.querySelector<HTMLElement>('[data-probe="tab.editor.tablemode"]')!.click();
    await settle();
    second.dispose();
    const third = await open();
    expect(third.el.querySelector('.tb')).not.toBeNull();
    third.dispose();
  });

  // 잡는 결함: 아주 긴 셀은 친 글을 늦춰 넣는데, 넣기 전에 탭을 닫으면 마지막에 친 글이 저장되지 않는다.
  it('saves the last words typed in a very long cell when the tab closes at once', async () => {
    const long = '긴 글 '.repeat(20_000);
    files.set('/ws/a/l.csv', `k,v\none,${long}\n`);
    const tab = { id: 'e8', kind: 'editor' as const, title: 'l.csv', data: { path: '/ws/a/l.csv' } };
    const el = document.createElement('div');
    document.body.append(el);
    const dispose = render(() => <EditorBody tab={tab} visible={true} focused={false} />, el);
    await settle();
    const cell = [...el.querySelectorAll<HTMLElement>('.tb-row .tb-cell')].find((c) => c.textContent!.startsWith('긴 글'))!;
    cell.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, button: 0 }));
    cell.dispatchEvent(new MouseEvent('dblclick', { bubbles: true, button: 0 }));
    await settle();
    const box = monaco.editor.getEditors().find((e) => el.querySelector('.tb-edit')!.contains(e.getContainerDomNode()))!;
    // 넣는 데 오래 걸린 것으로 보이게 한다.
    let now = performance.now();
    const clock = vi.spyOn(performance, 'now').mockImplementation(() => (now += 400));
    typeOver(box, `가${long}`);
    typeOver(box, `가나${long}`);
    clock.mockRestore();
    dispose();
    await settle();
    expect(files.get('/ws/a/l.csv')).toBe(`k,v\none,가나${long}\n`);
  });
});
