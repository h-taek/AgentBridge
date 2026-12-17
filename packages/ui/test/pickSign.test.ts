import { describe, it } from 'node:test';
import { strict as assert } from 'node:assert';
import { createHmac } from 'node:crypto';
// 시험 대상은 불러오는 시점에 내장 함수를 잡아 둔다. 페이지가 나중에 바꾸는 것을 흉내 내려면 이 불러오기가 먼저여야 한다.
import { keyOf, pickUrl, type TopMsg } from '../src/picker/sign.ts';

const rapply = Reflect.apply; // 바꾸기 전에 잡아 둔다(시험의 기록 함수가 바뀐 `apply`를 다시 부르지 않게)
const rget = Reflect.get;
const rpush = Array.prototype.push;
const NONCE = '0123456789abcdeffedcba9876543210';

/** 독립 기준: node의 HMAC-SHA256. 앱(Rust)도 주소를 풀어 같은 바이트에 같은 열쇠 글(ASCII)로 서명을 확인한다. */
function reference(nonce: string, data: string): string {
  return createHmac('sha256', Buffer.from(nonce)).update(Buffer.from(data, 'utf8')).digest('hex');
}

function parts(url: string): { m: string; d: string } {
  const q = new URL(url).searchParams;
  return { m: q.get('m') ?? '', d: q.get('d') ?? '' };
}

const rect = { x: 1, y: -2.5, w: 3, h: 4 };
const pick = (text: string, selector = '#a'): TopMsg => ({
  ab: 'pick',
  el: { line: 3, lineIsAncestor: false, selector, tag: 'p', text },
  rect,
});

describe('짚기 메시지 서명', () => {
  // 잡는 결함: 서명 계산이 틀려 앱이 정상 선택까지 버린다(SHA-256 패딩·블록 경계·UTF-8·퍼센트 인코딩 문자), 또는 직접 이어 붙인 JSON이
  // 규격과 달라 앱이 읽지 못한다(따옴표·역슬래시·제어 문자·짝 없는 서로게이트 이스케이프).
  it('node의 HMAC-SHA256과 같은 서명을 내고, 직렬화는 JSON 규격과 같다', () => {
    const key = keyOf(NONCE);
    const texts = ['', 'a', '한글 & <b> 100% ~!*\'()', '😀 이모지', 'q"uo\\te', 'ctl\u0000\u001f\n\t', 'lone\ud83d', '\ude00lone', 'x'.repeat(5000)];
    for (let n = 0; n <= 140; n += 1) texts.push('x'.repeat(n)); // 55·56·63·64바이트 등 패딩 경계를 지난다
    const msgs: TopMsg[] = [{ ab: 'rect', rect }, { ab: 'escape' }, ...texts.map((t) => pick(t, t))];
    for (const msg of msgs) {
      const { m, d } = parts(pickUrl(key, msg));
      assert.deepEqual(JSON.parse(d), JSON.parse(JSON.stringify(msg)));
      assert.equal(m, reference(NONCE, d));
    }
  });

  // 잡는 결함: 서명할 메시지가 앱의 64KiB 상한을 넘어 앱이 말없이 버린다. 넘으면 작은 tooLarge 알림을 서명해 보낸다.
  it('상한을 넘는 메시지는 작은 tooLarge 알림으로 바꿔 서명한다', () => {
    const key = keyOf(NONCE);
    const { m, d } = parts(pickUrl(key, pick('x', 'y'.repeat(70 * 1024))));
    assert.equal(d, '{"ab":"tooLarge"}');
    assert.equal(m, reference(NONCE, d));
    const { d: kept } = parts(pickUrl(key, pick('x', 'y'.repeat(60 * 1024)))); // 상한 안은 그대로
    assert.equal(JSON.parse(kept).ab, 'pick');
  });

  // 잡는 결함: 페이지가 내장 함수·프로토타입을 바꿔 서명 계산 중에 열쇠를 가로채거나(바이트 배열·열쇠 글이 바뀐 함수에 넘어감), 서명될 내용을
  // 바꾼다(`toJSON`). 바꾼 뒤에도 값이 같고, 가로챈 값에 열쇠가 없어야 한다.
  it('페이지가 내장 함수를 바꿔도 열쇠가 새지 않고 내용·서명이 같다', () => {
    const seen: unknown[] = [];
    const record = (v: unknown) => rapply(rpush, seen, [v]);
    const msg = pick('글"\\', '#x');
    const expectedJson = JSON.stringify(msg);

    const g = globalThis as Record<string, unknown>;
    const typed = Object.getPrototypeOf(Uint8Array.prototype) as object;
    const undo: Array<() => void> = [];
    const patch = (obj: object, name: string | symbol, make: (orig: unknown) => unknown) => {
      const had = Object.getOwnPropertyDescriptor(obj, name);
      assert.ok(had, String(name));
      Object.defineProperty(obj, name, { value: make(had.value), writable: true, configurable: true, enumerable: false });
      undo.push(() => Object.defineProperty(obj, name, had));
    };
    const spy = (orig: unknown) =>
      function (this: unknown, ...args: unknown[]) {
        record(this);
        record(args);
        return rapply(orig as never, this, args);
      };
    for (const [obj, name] of [
      [String.prototype, 'charCodeAt'],
      [String.prototype, 'slice'],
      [Array.prototype, 'push'],
      [Array.prototype, 'join'],
      [Array.prototype, 'shift'],
      [Array.prototype, 'splice'],
      [Array.prototype, 'findIndex'],
      [Array.prototype, Symbol.iterator],
      [typed, Symbol.iterator],
      [Function.prototype, 'call'],
      [Function.prototype, 'apply'],
      [typed, 'set'],
      [typed, 'fill'],
      [typed, 'subarray'],
      [typed, 'slice'],
      [typed, 'map'],
    ] as Array<[object, string | symbol]>) patch(obj, name, spy);
    for (const name of ['JSON', 'Reflect', 'encodeURIComponent', 'Uint8Array', 'Uint32Array']) {
      const had = Object.getOwnPropertyDescriptor(g, name)!;
      Object.defineProperty(g, name, {
        ...had,
        value: new Proxy(had.value as object, {
          get: (t, k, r) => (record(k), rget(t, k, r)),
          apply: (t, th, a) => (record(a), rapply(t as never, th, a)),
        }),
      });
      undo.push(() => Object.defineProperty(g, name, had));
    }
    const lengthGet = Object.getOwnPropertyDescriptor(typed, 'length')!;
    Object.defineProperty(typed, 'length', {
      ...lengthGet,
      get(this: unknown) {
        record(this);
        return rapply(lengthGet.get as never, this, []);
      },
    });
    undo.push(() => Object.defineProperty(typed, 'length', lengthGet));
    // 상속된 toJSON이 내용을 바꾸려 든다.
    Object.defineProperty(Object.prototype, 'toJSON', {
      configurable: true,
      value(this: object) {
        record(this);
        return { ab: 'escape' };
      },
    });
    undo.push(() => delete (Object.prototype as { toJSON?: unknown }).toJSON);

    let url = '';
    try {
      const key = keyOf(NONCE); // 열쇠를 받는 때도 페이지가 이미 내장 함수를 바꿔 둔 뒤일 수 있다
      url = pickUrl(key, msg);
    } finally {
      for (const f of undo.reverse()) f();
    }

    const { m, d } = parts(url);
    assert.equal(d, expectedJson, '바뀐 toJSON이 서명될 내용을 바꾸면 안 된다');
    assert.equal(m, reference(NONCE, d), '바꾼 내장 함수가 서명을 틀리게 하면 안 된다');
    const leaked = seen.some((v) => {
      if (typeof v === 'string') return v.includes(NONCE);
      if (v instanceof Uint8Array || v instanceof Uint32Array) return true; // 열쇠에서 나온 바이트 배열은 어디에도 넘기지 않는다
      return false;
    });
    assert.equal(leaked, false);
  });
});
