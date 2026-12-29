// 편집기 탭 몸체가 감시 알림을 제 파일에 잇는 일. fs·core 연결·Tauri는 가짜다.
import { createSignal } from 'solid-js';
import { render } from 'solid-js/web';
import { describe, expect, it, vi } from 'vitest';
import type { FsChanges } from '../../panels/files/api';

const files = new Map<string, string>();
const listeners: ((c: FsChanges) => void)[] = [];
let writeError: unknown = null;

vi.mock('../../panels/files/api', () => ({
  fsRead: async (path: string) => {
    const text = files.get(path);
    if (text === undefined) throw { kind: 'not-found', message: 'gone' };
    return { content: text, version: `v:${text}`, binary: false, tooLarge: false };
  },
  fsWrite: async (path: string, content: string, expected: string | null) => {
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

// jsdom에는 글 범위의 상자 재기가 없다(CodeMirror가 커서 자리를 잴 때 쓴다).
Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect ??= () => new DOMRect();

const { EditorBody } = await import('./Body');
const { EditorView } = await import('@codemirror/view');
const kind = (await import('./index')).default;

const settle = async () => {
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
const emit = (c: FsChanges) => listeners.forEach((l) => l(c));

describe('editor tab line wrapping', () => {
  // 잡는 결함: 줄바꿈이 처음 연 파일로 한 번 정해져, 같은 탭에서 텍스트를 구조화 파일로 바꾸면 줄바꿈이 남거나 텍스트가 가로로 밀린다.
  // 이미 못 잡는 이유: 기존 편집기 시험은 줄바꿈 클래스나 파일 종류별 설정을 보지 않는다.
  // 기대값 출처: 사용자 요청(텍스트는 폭에 맞춰 줄바꿈, 구조화 파일은 가로 스크롤)과 CodeMirror의 줄바꿈 클래스 이름(cm-lineWrapping).
  // 경우: 텍스트 → 구조화 → 텍스트 순서로 같은 탭의 경로를 바꾼다(두 방향 전환).
  it('wraps a text file, unwraps a structured one, and follows the path in the same tab', async () => {
    files.set('/notes/README.md', '# title');
    files.set('/data/rows.csv', 'a,b,c');
    const [path, setPath] = createSignal('/notes/README.md');
    const el = document.createElement('div');
    document.body.append(el);
    const wrapped = () => el.querySelector('.cm-content')?.classList.contains('cm-lineWrapping');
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
    const content = () => el.querySelector('.cm-content')?.textContent;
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
    expect(el.querySelector('.cm-content')!.textContent).toBe('# Two');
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
    expect(el.querySelector('.cm-content')?.textContent).toBe('two');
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
      const view = EditorView.findFromDOM(el.querySelector<HTMLElement>('.cm-editor')!)!;
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text } });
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
    const view = EditorView.findFromDOM(el.querySelector<HTMLElement>('.cm-editor')!)!;
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: 'mine' } });
    const quitting = runBeforeQuit();
    expect(view.state.readOnly).toBe(true);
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
    const view = EditorView.findFromDOM(el.querySelector<HTMLElement>('.cm-editor')!)!;
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: 'mine' } });
    files.set('/ws/a/c.ts', 'outside');
    emit({ workspacePath: '/ws/a', changes: [{ path: '/ws/a/c.ts', kind: 'modify' }] });
    await settle();
    el.querySelector<HTMLButtonElement>('.eband .bb')!.click();
    await settle();
    const right = [...el.querySelectorAll<HTMLElement>('.eb.merge .cm-editor')]
      .map((n) => EditorView.findFromDOM(n)!)
      .find((v) => !v.state.readOnly)!;
    expect(right).toBeDefined();
    const quitting = runBeforeQuit();
    expect(right.state.readOnly).toBe(true);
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
    const view = EditorView.findFromDOM(el.querySelector<HTMLElement>('.cm-editor')!)!;
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: 'mine' } });
    files.set('/ws/a/d.ts', 'outside');
    emit({ workspacePath: '/ws/a', changes: [{ path: '/ws/a/d.ts', kind: 'modify' }] });
    await settle();
    el.querySelector<HTMLButtonElement>('.eband .bb')!.click();
    await settle();
    expect(await kind.discardItem!(tab)).toMatchObject({ label: 'd.ts' }); // 확인을 모음
    expect(kind.changedSinceDiscard!(tab)).toBe(false);
    const right = [...el.querySelectorAll<HTMLElement>('.eb.merge .cm-editor')]
      .map((n) => EditorView.findFromDOM(n)!)
      .find((v) => !v.state.readOnly)!;
    right.dispatch({ changes: { from: right.state.doc.length, insert: ' more' } });
    expect(kind.changedSinceDiscard!(tab)).toBe(true);
    dispose();
  });
});
