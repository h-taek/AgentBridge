//! Jupyter 메시지 규약 5.3의 줄(wire) 형식. 다중 프레임 메시지는
//! `[식별자…, "<IDS|MSG>", 서명, header, parent_header, metadata, content, 버퍼…]`이고, 서명은 연결 파일의 키로 낸
//! HMAC-SHA256(header · parent_header · metadata · content 네 프레임을 차례로 이은 것)의 소문자 16진수다.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const DELIM: &[u8] = b"<IDS|MSG>";
const BLOCK: usize = 64;

/// HMAC-SHA256(RFC 2104).
pub fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    for p in parts {
        inner.update(p);
    }
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 받은 메시지 하나.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub header: Value,
    pub parent_header: Value,
    pub content: Value,
}

impl Message {
    pub fn msg_type(&self) -> &str {
        self.header["msg_type"].as_str().unwrap_or("")
    }

    pub fn parent_id(&self) -> Option<&str> {
        self.parent_header["msg_id"].as_str()
    }
}

/// 보낼 메시지의 프레임(구분자부터). `msg_id`는 부르는 쪽이 정한다.
pub fn encode(
    key: &[u8],
    session: &str,
    msg_id: &str,
    msg_type: &str,
    content: &Value,
    date: &str,
) -> Vec<Vec<u8>> {
    let header = json!({
        "msg_id": msg_id,
        "session": session,
        "username": "agentbridge",
        "date": date,
        "msg_type": msg_type,
        "version": "5.3",
    })
    .to_string()
    .into_bytes();
    let parent = b"{}".to_vec();
    let metadata = b"{}".to_vec();
    let content = content.to_string().into_bytes();
    let sig = if key.is_empty() {
        String::new()
    } else {
        hex(&hmac_sha256(key, &[&header, &parent, &metadata, &content]))
    };
    vec![
        DELIM.to_vec(),
        sig.into_bytes(),
        header,
        parent,
        metadata,
        content,
    ]
}

/// 받은 프레임을 읽는다. 구분자가 없거나, 서명이 틀리거나, JSON이 아니면 `None`(버린다).
pub fn decode(key: &[u8], frames: &[&[u8]]) -> Option<Message> {
    let at = frames.iter().position(|f| *f == DELIM)?;
    let rest = frames.get(at + 1..at + 6)?;
    let (sig, header, parent, metadata, content) = (rest[0], rest[1], rest[2], rest[3], rest[4]);
    if !key.is_empty() {
        let want = hex(&hmac_sha256(key, &[header, parent, metadata, content]));
        if want.as_bytes() != sig {
            return None;
        }
    }
    Some(Message {
        header: serde_json::from_slice(header).ok()?,
        parent_header: serde_json::from_slice(parent).ok()?,
        content: serde_json::from_slice(content).ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 서명 계산이 틀려 커널(ipykernel)이 모든 요청을 '서명 불일치'로 버린다. 기대값 출처: RFC 4231 시험 벡터
    // 1(짧은 키)과 6(블록보다 긴 키).
    #[test]
    fn hmac_matches_rfc_4231_vectors() {
        assert_eq!(
            hex(&hmac_sha256(&[0x0b; 20], &[b"Hi There"])),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                &[b"Test Using Larger Than Block-Size Key - Hash Key First"]
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    // 잡는 결함: 받은 메시지의 식별자 프레임(SUB의 주제 · DEALER 앞 식별자)을 구분자로 착각해 내용이 한 칸씩 밀리거나, 서명이
    // 틀린(다른 키로 만든) 메시지를 받아들인다.
    #[test]
    fn decodes_after_identities_and_rejects_a_bad_signature() {
        let key = b"secret";
        let frames = encode(
            key,
            "s",
            "m1",
            "stream",
            &json!({ "name": "stdout", "text": "hi" }),
            "2026-12-19T00:00:00Z",
        );
        let mut with_topic: Vec<&[u8]> = vec![b"kernel.abc.stream"];
        with_topic.extend(frames.iter().map(Vec::as_slice));
        let m = decode(key, &with_topic).unwrap();
        assert_eq!(m.msg_type(), "stream");
        assert_eq!(m.content["text"], "hi");
        assert!(decode(b"other", &with_topic).is_none());
    }
}
