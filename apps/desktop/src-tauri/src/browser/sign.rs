//! 짚기 메시지 서명 확인. 짚기 스크립트가 일회용 열쇠로 만든 HMAC-SHA256(`packages/ui/src/picker/sign.ts`)을 같은 열쇠로 다시 계산해 견준다.
//! SHA-256은 `sha2`, HMAC은 그 위에 규격대로 얹는다(`hmac` 크레이트는 의존에 없다). 규격 시험 값은 아래 시험.

use sha2::{Digest, Sha256};

fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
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
