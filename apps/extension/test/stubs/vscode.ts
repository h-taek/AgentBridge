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

export const configValues: Record<string, unknown> = {};

export const workspace = {
  workspaceFolders: undefined as undefined | Array<{ uri: { fsPath: string } }>,
  getConfiguration: (section?: string) => ({
    get: (key: string, def?: unknown) => {
      const fullKey = section ? `${section}.${key}` : key;
      return configValues[fullKey] ?? def;
    },
  }),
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
};

export const Uri = {
  file: (p: string) => ({ fsPath: p, toString: () => `file://${p}` }),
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

// l10n — 인자 자리만 채운다. 실제 번들은 런타임이 고른다.
export const l10n = {
  t: (message: string, ...args: unknown[]): string =>
    message.replace(/\{(\d+)\}/g, (_m, i: string) => String(args[Number(i)])),
};

// 익스텐션 실행 모드 (vscode.ExtensionMode).
export const ExtensionMode = { Production: 1, Development: 2, Test: 3 } as const;
