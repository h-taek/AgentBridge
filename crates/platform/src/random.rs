//! 운영체제의 난수. 얻지 못하면 실패다 — 열쇠와 토큰을 0이나 짧은 값으로 만들지 않는다(spec/03 15.7절).

/// 난수 `bytes`바이트를 소문자 16진수로.
pub fn hex(bytes: usize) -> std::io::Result<String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(std::io::Error::other)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}
