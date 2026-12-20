export function installRecorder(): void {
  const emit = (rec: object) => {
    try { document.dispatchEvent(new CustomEvent('agentbridge-rec', { detail: JSON.stringify(rec) })); } catch { /* 기록 실패는 페이지에 영향을 주지 않는다. */ }
  };
  const safeUrl = (raw: string) => {
    try {
      const url = new URL(raw, document.baseURI);
      if (url.username) url.username = 'REDACTED';
      if (url.password) url.password = 'REDACTED';
      for (const key of Array.from(url.searchParams.keys())) {
        if (/token|key|secret|password|auth/i.test(key)) url.searchParams.set(key, 'REDACTED');
      }
      return url.href;
    } catch { return 'REDACTED'; }
  };
  const stringify = (value: unknown) => {
    try { return typeof value === 'string' ? value : JSON.stringify(value) ?? String(value); } catch { return String(value); }
  };
  for (const level of ['log', 'info', 'warn', 'error', 'debug'] as const) {
    const original = console[level];
    console[level] = function (...args: unknown[]) {
      try {
        const stack = new Error().stack?.split('\n').slice(1).find((line) => /:\d+:\d+/.test(line)) ?? '';
        const source = stack.match(/(?:https?:\/\/|file:\/\/|\/)[^\s)]+:\d+:\d+/)?.[0] ?? '';
        emit({ kind: 'console', t: Date.now(), level, source, text: args.map(stringify).join(' ') });
      } catch { /* 원래 콘솔을 계속 호출한다. */ }
      return original.apply(this, args);
    };
  }
  window.addEventListener('error', (event) => emit({ kind: 'console', t: Date.now(), level: 'error', source: `${event.filename}:${event.lineno}:${event.colno}`, text: event.message }));
  window.addEventListener('unhandledrejection', (event) => emit({ kind: 'console', t: Date.now(), level: 'error', source: '', text: stringify(event.reason) }));
  const originalFetch = window.fetch;
  if (originalFetch) window.fetch = function (...args) {
    let details: { url: string; method: string } | undefined;
    try {
      const request = args[0];
      const url = safeUrl(typeof request === 'string' ? request : request instanceof URL ? request.href : request.url);
      const method = args[1]?.method ?? (typeof Request !== 'undefined' && request instanceof Request ? request.method : 'GET');
      details = { url, method };
    } catch { /* 원래 fetch가 인자를 처리한다. */ }
    const result = originalFetch.apply(this, args);
    if (details) {
      const { url, method } = details;
      try {
        result.then((response) => {
          try {
            const length = response.headers.get('content-length');
            emit({ kind: 'net', t: Date.now(), url, type: 'fetch', method, status: response.status, ...(length !== null && Number.isFinite(Number(length)) ? { size: Number(length) } : {}) });
          } catch { /* 기록은 응답에 영향을 주지 않는다. */ }
        }, () => emit({ kind: 'net', t: Date.now(), url, type: 'fetch', method, status: 0 }));
      } catch { /* 기록은 원래 결과에 영향을 주지 않는다. */ }
    }
    return result;
  };
  const open = XMLHttpRequest.prototype.open;
  const send = XMLHttpRequest.prototype.send;
  const requests = new WeakMap<XMLHttpRequest, { method: string; url: string }>();
  XMLHttpRequest.prototype.open = function (this: XMLHttpRequest, method: string, url: string | URL, ...rest: unknown[]) {
    const result = (open as (...args: unknown[]) => void).apply(this, [method, url, ...rest]);
    try { requests.set(this, { method, url: safeUrl(String(url)) }); } catch { /* 기록 실패는 open에 영향을 주지 않는다. */ }
    return result;
  } as typeof XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.send = function (...args) {
    try {
      const req = requests.get(this);
      if (req) this.addEventListener('loadend', () => {
        try {
          const length = this.getResponseHeader('content-length');
          emit({ kind: 'net', t: Date.now(), ...req, type: 'xmlhttprequest', status: this.status, ...(length !== null && Number.isFinite(Number(length)) ? { size: Number(length) } : {}) });
        } catch { /* 기록 실패는 페이지에 영향을 주지 않는다. */ }
      }, { once: true });
    } catch { /* 기록 실패는 send에 영향을 주지 않는다. */ }
    return send.apply(this, args);
  };
  if (typeof PerformanceObserver !== 'undefined') {
    try {
      new PerformanceObserver((list) => {
        for (const entry of list.getEntries() as PerformanceResourceTiming[]) {
          if (entry.initiatorType === 'fetch' || entry.initiatorType === 'xmlhttprequest') continue;
          emit({ kind: 'net', t: Date.now(), url: safeUrl(entry.name), type: entry.initiatorType, size: entry.transferSize });
        }
      }).observe({ type: 'resource', buffered: true });
    } catch { /* 지원하지 않는 엔진에서도 나머지 기록은 계속한다. */ }
  }
}
