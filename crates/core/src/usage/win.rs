use std::ptr::null_mut;

use windows_sys::Win32::Security::Credentials::{
    CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW,
};

/// 사용량 요청에 싣는 CLI의 이름과 운영체제. CLI가 이 운영체제에서 보내는 글자 그대로다.
pub const CODEX_AGENT: &str = "codex-tui/0.180.0 (Windows 10.0.26200; x86_64)";
pub const AGY_AGENT: &str = "antigravity/cli/1.6.4 (aidev_client; os_type=windows; arch=amd64; cl=1051926885; auth_method=consumer)";

/// 자격 증명 관리자 항목 `<서비스>:<계정>`의 값. 계정 없이 저장하는 CLI(claude)는 Windows에서 파일에 저장한다.
pub async fn secret(service: &str, account: Option<&str>) -> Option<Vec<u8>> {
    let target = format!("{service}:{}", account?);
    let target: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let mut found: *mut CREDENTIALW = null_mut();
    // SAFETY: 0으로 끝나는 글과 이 함수의 자리를 넘긴다. 찾았으면 값을 베낀 뒤 한 번 놓는다.
    unsafe {
        if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) == 0 {
            return None;
        }
        let blob = (*found).CredentialBlob;
        let value = (!blob.is_null()).then(|| {
            std::slice::from_raw_parts(blob, (*found).CredentialBlobSize as usize).to_vec()
        });
        CredFree(found.cast());
        value
    }
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::Security::Credentials::{
        CRED_PERSIST_SESSION, CredDeleteW, CredWriteW,
    };

    use super::*;

    // 잡는 결함: agy가 저장한 로그인을 읽지 못해 로그인하지 않은 것으로 보인다.
    // 기존 시험이 못 잡는 이유: 저장소를 읽는 코드가 윈도우에 없었다.
    // 기대값 출처: spec/03 15.5절(`gemini:antigravity`처럼 `<서비스>:<계정>`인 일반 항목).
    // 경우: 있는 항목, 없는 항목. 이 시험만의 이름으로 만들고 지운다.
    #[tokio::test]
    async fn a_generic_credential_is_read() {
        let service = format!("ergane-test-{}", uuid::Uuid::new_v4());
        let mut target: Vec<u16> = format!("{service}:a").encode_utf16().chain([0]).collect();
        let mut value = *b"{\"token\":{}}";
        // SAFETY: 모든 값이 0인 구조체가 올바르고, 살아 있는 글과 값을 넘긴다.
        let wrote = unsafe {
            let mut entry: CREDENTIALW = std::mem::zeroed();
            entry.Type = CRED_TYPE_GENERIC;
            entry.TargetName = target.as_mut_ptr();
            entry.CredentialBlob = value.as_mut_ptr();
            entry.CredentialBlobSize = value.len() as u32;
            entry.Persist = CRED_PERSIST_SESSION;
            CredWriteW(&entry, 0)
        };
        assert_ne!(wrote, 0);
        let read = secret(&service, Some("a")).await;
        // SAFETY: 위에서 만든 항목의 이름을 넘긴다.
        unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
        assert_eq!(read.as_deref(), Some(value.as_slice()));
        assert_eq!(secret(&service, Some("a")).await, None);
    }
}
