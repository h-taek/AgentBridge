//! 짚기 메시지 서명 확인. 짚기 스크립트가 일회용 열쇠로 만든 HMAC-SHA256(`packages/ui/src/picker/sign.ts`)을 같은 열쇠로 다시 계산해 견준다.
//! 의존을 늘리지 않으려고 SHA-256을 직접 구현한다(규격 시험 값은 아래 시험).

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let t1 = hh
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22))
                .wrapping_add((a & b) ^ (a & c) ^ (b & c));
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(v);
        }
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// HMAC-SHA256. 열쇠가 64바이트보다 길면 해시로 줄인다(규격).
fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&sha256(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner: Vec<u8> = block.iter().map(|b| b ^ 0x36).collect();
    inner.extend_from_slice(msg);
    let mut outer: Vec<u8> = block.iter().map(|b| b ^ 0x5c).collect();
    outer.extend_from_slice(&sha256(&inner));
    sha256(&outer)
}

/// `message`의 서명이 열쇠 글 `nonce`로 만든 값(소문자 16진 64자)과 같은가. 비교는 어디서 달라졌는지 새지 않게 끝까지 본다.
pub fn verify(nonce: &str, message: &[u8], mac_hex: &str) -> bool {
    let expected = hmac_sha256(nonce.as_bytes(), message);
    let given = mac_hex.as_bytes();
    if given.len() != 64 {
        return false;
    }
    let mut diff = 0u8;
    for (i, byte) in expected.iter().enumerate() {
        let hex = [HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]];
        diff |= hex[0] ^ given[i * 2];
        diff |= hex[1] ^ given[i * 2 + 1];
    }
    diff == 0
}

const HEX: [u8; 16] = *b"0123456789abcdef";

#[cfg(test)]
pub fn sign_for_test(nonce: &str, message: &[u8]) -> String {
    hmac_sha256(nonce.as_bytes(), message)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    // 잡는 결함: 구현이 규격과 달라 스크립트(JS)가 만든 서명을 앱이 못 알아본다. 기대값은 RFC 4231·FIPS 180-2 공개 시험 값이다.
    #[test]
    fn matches_published_test_vectors() {
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // RFC 4231 시험 6: 열쇠가 블록보다 길다.
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    // 잡는 결함: 스크립트(JS)가 만든 서명을 앱이 못 알아본다 — 한글·이모지·`%`·`&`가 든 메시지의 UTF-8 바이트가 양쪽에서 갈린다.
    // 기대값은 node의 `createHmac('sha256', 열쇠 글)`이 낸 값이고, 같은 메시지를 `packages/ui/test/pickSign.test.ts`가 스크립트 쪽에서 견준다.
    #[test]
    fn accepts_a_signature_made_elsewhere_over_utf8_text() {
        let data = "{\"ab\":\"pick\",\"t\":\"한글 & 100% 😀\"}";
        assert!(verify(
            "0123456789abcdeffedcba9876543210",
            data.as_bytes(),
            "889ec4ef1684c4f4ba119253f23c0c8c4df98040d0e295484ee2bf326e87f516"
        ));
    }

    // 잡는 결함: 틀린 서명·길이가 다른 서명·다른 열쇠의 서명을 받아들인다.
    #[test]
    fn verify_accepts_only_the_exact_signature() {
        let nonce = "0123456789abcdeffedcba9876543210";
        let good = sign_for_test(nonce, b"{\"ab\":\"pick\"}");
        assert!(verify(nonce, b"{\"ab\":\"pick\"}", &good));
        assert!(
            !verify(nonce, b"{\"ab\":\"pick\" }", &good),
            "내용이 다르다"
        );
        assert!(
            !verify("other-key", b"{\"ab\":\"pick\"}", &good),
            "열쇠가 다르다"
        );
        assert!(!verify(nonce, b"{\"ab\":\"pick\"}", &good[..63]), "짧다");
        assert!(
            !verify(nonce, b"{\"ab\":\"pick\"}", &good.to_uppercase()),
            "대문자는 스크립트가 만들지 않는다"
        );
        assert!(!verify(nonce, b"{\"ab\":\"pick\"}", ""));
    }
}
