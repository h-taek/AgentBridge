// 일반 웹 페이지의 짚기 메시지에 서명한다(데스크톱 브라우저 탭). 앱이 짚기 모드를 켤 때 `eval`로만 알려 주는 일회용 열쇠로 메시지의
// HMAC-SHA256을 만들어 `abpick://p?d=<메시지>&m=<서명>`에 싣는다. 열쇠는 주소에 실리지 않는다 — 페이지가 탐색 이벤트로 주소를 볼 수
// 있어서다. 페이지는 본 메시지를 되풀이할 수는 있어도 다른 메시지에 서명할 수 없다.
//
// 이 모듈은 문서 시작 때(페이지 스크립트보다 먼저) 돌고, 페이지가 나중에 바꿀 수 있는 내장 함수는 쓰는 시점에 찾지 않고 시작할 때 잡아 둔
// 원본만 쓴다. 열쇠는 `Uint8Array`에만 있고, 그 배열의 메서드·`length`도 부르지 않는다(인덱스로만 읽고 쓰며 길이는 따로 들고 다닌다. 페이지가
// 프로토타입의 접근자를 바꿔 둘 수 있다). 열쇠는 어떤 함수에도 문자열로 넘기지 않는다.
const apply = Reflect.apply;
const charCodeAt = String.prototype.charCodeAt;
const stringify = JSON.stringify;
const encode = encodeURIComponent;
const U8 = Uint8Array;
const U32 = Uint32Array;

const HEX = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f'];

const K = new U32([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be,
  0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa,
  0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85,
  0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
  0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f,
  0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

const rotr = (x: number, n: number): number => (x >>> n) | (x << (32 - n));

/** SHA-256. `data`의 앞 `n`바이트를 해시한다. */
function sha256(data: Uint8Array, n: number): Uint8Array {
  const total = (((n + 9 + 63) >>> 6) << 6) as number;
  const buf = new U8(total);
  for (let i = 0; i < n; i += 1) buf[i] = data[i];
  buf[n] = 0x80;
  const bits = n * 8;
  buf[total - 4] = (bits >>> 24) & 0xff;
  buf[total - 3] = (bits >>> 16) & 0xff;
  buf[total - 2] = (bits >>> 8) & 0xff;
  buf[total - 1] = bits & 0xff;
  // 길이의 상위 32비트는 0이다(입력은 512MiB 미만이다).

  const h = new U32([0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]);
  const w = new U32(64);
  for (let off = 0; off < total; off += 64) {
    for (let i = 0; i < 16; i += 1) {
      const j = off + i * 4;
      w[i] = (buf[j] << 24) | (buf[j + 1] << 16) | (buf[j + 2] << 8) | buf[j + 3];
    }
    for (let i = 16; i < 64; i += 1) {
      const s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >>> 3);
      const s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >>> 10);
      w[i] = w[i - 16] + s0 + w[i - 7] + s1;
    }
    let a = h[0];
    let b = h[1];
    let c = h[2];
    let d = h[3];
    let e = h[4];
    let f = h[5];
    let g = h[6];
    let hh = h[7];
    for (let i = 0; i < 64; i += 1) {
      const t1 = hh + (rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + w[i];
      const t2 = (rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22)) + ((a & b) ^ (a & c) ^ (b & c));
      hh = g;
      g = f;
      f = e;
      e = (d + t1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (t1 + t2) >>> 0;
    }
    h[0] += a;
    h[1] += b;
    h[2] += c;
    h[3] += d;
    h[4] += e;
    h[5] += f;
    h[6] += g;
    h[7] += hh;
  }
  const out = new U8(32);
  for (let i = 0; i < 8; i += 1) {
    out[i * 4] = h[i] >>> 24;
    out[i * 4 + 1] = (h[i] >>> 16) & 0xff;
    out[i * 4 + 2] = (h[i] >>> 8) & 0xff;
    out[i * 4 + 3] = h[i] & 0xff;
  }
  return out;
}

/** HMAC-SHA256. 열쇠는 64바이트(모자라면 0으로 채운 것)이고, `msg`는 앞 `n`바이트를 쓴다. */
function hmac(key: Uint8Array, msg: Uint8Array, n: number): Uint8Array {
  const inner = new U8(64 + n);
  const outer = new U8(64 + 32);
  for (let i = 0; i < 64; i += 1) {
    inner[i] = key[i] ^ 0x36;
    outer[i] = key[i] ^ 0x5c;
  }
  for (let i = 0; i < n; i += 1) inner[64 + i] = msg[i];
  const digest = sha256(inner, 64 + n);
  for (let i = 0; i < 32; i += 1) outer[64 + i] = digest[i];
  return sha256(outer, 96);
}

/** 열쇠 글(앱이 만든 16진 글)을 64바이트 열쇠로. 원본 `charCodeAt`만 쓴다. 64자를 넘는 부분은 자른다. */
export function keyOf(nonce: string): Uint8Array {
  const out = new U8(64);
  const n = nonce.length < 64 ? nonce.length : 64;
  for (let i = 0; i < n; i += 1) out[i] = apply(charCodeAt, nonce, [i]) & 0xff;
  return out;
}

const hexDigit = (c: number): number => (c <= 57 ? c - 48 : (c | 32) - 87);

/** `encodeURIComponent` 결과(퍼센트 인코딩된 UTF-8)를 바이트로 되돌린다. 앱은 주소를 풀어 같은 바이트를 얻는다. 바이트 수는 `n`이다. */
function decodeBytes(enc: string): { bytes: Uint8Array; n: number } {
  const bytes = new U8(enc.length);
  let n = 0;
  for (let i = 0; i < enc.length; i += 1) {
    const c = apply(charCodeAt, enc, [i]) as number;
    if (c === 37 && i + 2 < enc.length) {
      bytes[n] = (hexDigit(apply(charCodeAt, enc, [i + 1])) << 4) | hexDigit(apply(charCodeAt, enc, [i + 2]));
      i += 2;
    } else {
      bytes[n] = c;
    }
    n += 1;
  }
  return { bytes, n };
}

/** 앱이 받는 짚기 주소를 만든다. `msg`는 열쇠를 담지 않는다. */
export function pickUrl(key: Uint8Array, msg: unknown): string {
  const enc = encode(stringify(msg));
  const { bytes, n } = decodeBytes(enc);
  const mac = hmac(key, bytes, n);
  let hex = '';
  for (let i = 0; i < 32; i += 1) hex += HEX[mac[i] >>> 4] + HEX[mac[i] & 15];
  return 'abpick://p?m=' + hex + '&d=' + enc;
}
