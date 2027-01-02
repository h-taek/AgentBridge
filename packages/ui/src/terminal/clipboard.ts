interface ClipboardTerminal {
  readonly element: HTMLElement | undefined;
  getSelection(): string;
  clearSelection(): void;
  focus(): void;
  paste(text: string): void;
  input(data: string, wasUserInput: boolean): void;
}

type TextClipboard = Pick<Clipboard, 'readText' | 'writeText'>;

/** Windows 화면의 열린 xterm에 연결한다. onKey는 앱 단축키 처리 뒤 attachInputRules의 keyFilter에서 부른다. */
export function attachWindowsClipboard(
  term: ClipboardTerminal,
  getClipboard: () => TextClipboard | undefined = () => term.element?.ownerDocument.defaultView?.navigator.clipboard,
  options: { vscode?: boolean } = {},
): { onKey(event: KeyboardEvent): boolean; dispose(): void } {
  const element = term.element;
  let disposed = false;

  function copySelection(): boolean {
    const text = term.getSelection();
    if (!text) return false;
    const clipboard = getClipboard();
    if (clipboard) {
      void clipboard.writeText(text).catch(() => undefined);
      term.clearSelection();
    }
    return true;
  }

  function paste(sendCtrlV: boolean): void {
    void getClipboard()?.readText().then(
      (text) => {
        if (disposed) return;
        if (text) term.paste(text);
        else if (sendCtrlV) term.input('\x16', true);
      },
      () => undefined,
    );
  }

  function onContextMenu(event: MouseEvent): void {
    event.preventDefault();
    event.stopImmediatePropagation();
    if (event.button !== 2) return;
    term.focus();
    if (!copySelection()) paste(false);
  }

  // xterm이 기본 메뉴에 쓸 숨은 입력 칸을 준비하기 전에 처리한다.
  element?.addEventListener('contextmenu', onContextMenu, true);
  return {
    onKey(event) {
      if (event.type !== 'keydown' || event.defaultPrevented || !event.ctrlKey || event.altKey || event.metaKey) return true;
      const key = event.key.toLowerCase();
      // VS Code는 이 키들을 본체에서 처리한 뒤 웹뷰에 copy/paste 이벤트를 다시 보낸다.
      // 복사는 선택을 남겨 xterm의 copy 이벤트가 실제 선택을 기록하게 한다.
      if (options.vscode && key === 'c' && !event.shiftKey && term.getSelection()) return false;
      if (options.vscode && key === 'v') {
        event.preventDefault();
        if (event.shiftKey) {
          // Ctrl+Shift+V는 본체가 paste를 돌려주지 않는다.
          paste(false);
        } else {
          void getClipboard()?.readText().then((text) => {
            if (!disposed && !text) term.input('\x16', true);
          }, () => undefined);
        }
        return false;
      }
      if (key === 'c' && !event.shiftKey && copySelection()) {
        event.preventDefault();
        return false;
      }
      if (key === 'v') {
        event.preventDefault();
        paste(!event.shiftKey);
        return false;
      }
      return true;
    },
    dispose() {
      disposed = true;
      element?.removeEventListener('contextmenu', onContextMenu, true);
    },
  };
}
