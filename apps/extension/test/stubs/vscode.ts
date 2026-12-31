// Minimal vscode module stub for unit tests. Routed via Module._resolveFilename in setup.ts.
// Only the surface area the tested modules touch is implemented — extend on demand.

class EventEmitterStub<T> {
  private listeners: Array<(e: T) => void> = [];
  event = (l: (e: T) => void): { dispose: () => void } => {
    this.listeners.push(l);
    return { dispose: () => { this.listeners = this.listeners.filter(x => x !== l); } };
  };
  fire(e: T): void {
    for (const l of this.listeners) l(e);
  }
  dispose(): void { this.listeners = []; }
}

export const EventEmitter = EventEmitterStub;
export const env = { language: 'en' };

export const configValues: Record<string, unknown> = {};
/** 사용자 전역 settings.json 값(inspect().globalValue). 시험이 채운다. */
export const globalConfigValues: Record<string, unknown> = {};
export const ConfigurationTarget = { Global: 1, Workspace: 2, WorkspaceFolder: 3 };

export const workspace = {
  workspaceFolders: undefined as undefined | Array<{ uri: { fsPath: string } }>,
  getConfiguration: (section?: string) => ({
    get: (key: string, def?: unknown) => {
      const fullKey = section ? `${section}.${key}` : key;
      return configValues[fullKey] ?? def;
    },
    inspect: (key: string) => ({
      key,
      globalValue: globalConfigValues[section ? `${section}.${key}` : key],
    }),
    update: async (key: string, value: unknown) => {
      globalConfigValues[section ? `${section}.${key}` : key] = value;
    },
  }),
  getWorkspaceFolder: (uri: { fsPath: string }) =>
    (workspace as unknown as { workspaceFolders?: Array<{ uri: { fsPath: string } }> }).workspaceFolders?.find((f) =>
      uri.fsPath.startsWith(f.uri.fsPath),
    ),
  onDidChangeConfiguration: (_cb: unknown) => ({ dispose: () => { /* noop */ } }),
  fs: {},
};

export const window = {
  createOutputChannel: (_name: string) => ({
    appendLine: (_s: string) => { /* noop */ },
    append: (_s: string) => { /* noop */ },
    dispose: () => { /* noop */ },
    show: () => { /* noop */ },
  }),
  showInformationMessage: (..._args: unknown[]) => Promise.resolve(undefined),
  showWarningMessage: (..._args: unknown[]) => Promise.resolve(undefined),
  showErrorMessage: (..._args: unknown[]) => Promise.resolve(undefined),
  showInputBox: (..._args: unknown[]) => Promise.resolve(undefined as string | undefined),
  activeColorTheme: { kind: 2 },
};

export const ColorThemeKind = { Light: 1, Dark: 2, HighContrast: 3, HighContrastLight: 4 } as const;

export const Uri = {
  file: (p: string) => ({
    fsPath: p,
    scheme: 'file',
    toString: () => `file://${p}`,
    with(change: { scheme?: string }) {
      return { ...this, scheme: change.scheme ?? this.scheme };
    },
  }),
  joinPath: (base: { fsPath: string }, ...segs: string[]) => ({
    fsPath: [base.fsPath, ...segs].join('/'),
    toString: () => `file://${[base.fsPath, ...segs].join('/')}`,
  }),
};

export const extensions = {
  // 테스트가 갈아 끼운다. 기본은 확장이 없는 상태다.
  getExtension: (_id: string): unknown => undefined,
};

export const commands = {
  registerCommand: (_id: string, _cb: unknown) => ({ dispose: () => { /* noop */ } }),
  executeCommand: (..._args: unknown[]) => Promise.resolve(undefined),
};

// l10n — 인자 자리만 채운다. 인자가 없는 자리는 실제 VS Code처럼 {n} 그대로 둔다. 실제 번들은 런타임이 고른다.
export const l10n = {
  t: (message: string, ...args: unknown[]): string =>
    message.replace(/\{(\d+)\}/g, (m, i: string) => (Number(i) < args.length ? String(args[Number(i)]) : m)),
};

// 익스텐션 실행 모드 (vscode.ExtensionMode).
export const ExtensionMode = { Production: 1, Development: 2, Test: 3 } as const;

export class TabInputText {
  readonly uri: ReturnType<typeof Uri.file>;
  constructor(uri: ReturnType<typeof Uri.file>) {
    this.uri = uri;
  }
}

export class TabInputTextDiff {
  readonly original: ReturnType<typeof Uri.file>;
  readonly modified: ReturnType<typeof Uri.file>;
  constructor(original: ReturnType<typeof Uri.file>, modified: ReturnType<typeof Uri.file>) {
    this.original = original;
    this.modified = modified;
  }
}

export class TabInputCustom {
  readonly uri: ReturnType<typeof Uri.file>;
  readonly viewType: string;
  constructor(uri: ReturnType<typeof Uri.file>, viewType: string) {
    this.uri = uri;
    this.viewType = viewType;
  }
}

export class TabInputWebview {
  readonly viewType: string;
  constructor(viewType: string) {
    this.viewType = viewType;
  }
}

export class TabInputNotebook {
  readonly uri: ReturnType<typeof Uri.file>;
  readonly notebookType: string;
  constructor(uri: ReturnType<typeof Uri.file>, notebookType: string) {
    this.uri = uri;
    this.notebookType = notebookType;
  }
}

export class TabInputNotebookDiff {
  readonly original: ReturnType<typeof Uri.file>;
  readonly modified: ReturnType<typeof Uri.file>;
  readonly notebookType: string;
  constructor(original: ReturnType<typeof Uri.file>, modified: ReturnType<typeof Uri.file>, notebookType: string) {
    this.original = original;
    this.modified = modified;
    this.notebookType = notebookType;
  }
}

export class TabInputTerminal {}
