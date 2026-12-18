// 라이브 미리보기의 링크 누르기. 주소는 시스템 브라우저로 연다(백엔드 browser_open_external).
import { languages } from '@codemirror/language-data';
import { EditorState } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { afterEach, describe, expect, it, vi } from 'vitest';

const h = vi.hoisted(() => ({ call: vi.fn(async () => undefined) }));
vi.mock('../../invoke', () => ({ call: h.call }));

import { livePreview } from './livePreview';

let view: EditorView | undefined;
afterEach(() => {
  view?.destroy();
  view = undefined;
  h.call.mockClear();
});

const press = (el: Element, meta = false) =>
  el.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0, metaKey: meta }));

describe('라이브 미리보기 링크', () => {
  // 잡는 결함: 그려진 링크를 눌러도 아무 일도 일어나지 않거나, 고치려고 커서를 둔 줄의 링크를 누르면 브라우저가 열린다.
  it('opens a rendered link in the system browser, but not while that line is being edited unless ⌘ is held', async () => {
    const markdown = await languages.find((l) => l.name === 'Markdown')!.load();
    const doc = 'intro\n\nsee [Keep](https://keepachangelog.com) here';
    view = new EditorView({ parent: document.body, state: EditorState.create({ doc, extensions: [markdown, livePreview()] }) });
    const link = () => view!.dom.querySelector('[data-href]')!;
    expect(link().getAttribute('data-href')).toBe('https://keepachangelog.com');

    press(link());
    expect(h.call).toHaveBeenCalledWith('browser_open_external', { url: 'https://keepachangelog.com' });

    h.call.mockClear();
    vi.spyOn(view, 'hasFocus', 'get').mockReturnValue(true);
    view.dispatch({ selection: { anchor: doc.length - 2 } });
    press(link());
    expect(h.call).not.toHaveBeenCalled();
    press(link(), true);
    expect(h.call).toHaveBeenCalledTimes(1);
  });
});
