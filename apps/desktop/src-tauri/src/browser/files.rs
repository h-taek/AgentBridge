//! 브라우저 upload·drop에 넘길 파일 읽기.
use crate::error::{AppError, AppResult, NOT_FOUND};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;

#[derive(Serialize)]
pub struct FileData {
    name: String,
    #[serde(rename = "type")]
    mime_type: String,
    base64: String,
}

#[cfg(target_os = "macos")]
fn mime_for_extension(ext: &str) -> String {
    use objc2::{class, msg_send, runtime::AnyObject};
    use std::ffi::CString;
    #[link(name = "UniformTypeIdentifiers", kind = "framework")]
    unsafe extern "C" {}
    let Ok(ext) = CString::new(ext) else {
        return String::new();
    };
    unsafe {
        let text: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String:ext.as_ptr()];
        let ty: *mut AnyObject = msg_send![class!(UTType), typeWithFilenameExtension:text];
        if ty.is_null() {
            return String::new();
        }
        let mime: *mut AnyObject = msg_send![ty, preferredMIMEType];
        super::native::string_for_world(mime)
    }
}

#[cfg(not(target_os = "macos"))]
fn mime_for_extension(_ext: &str) -> String {
    String::new()
}

pub fn data(path: &str, bytes: Vec<u8>) -> FileData {
    let p = std::path::Path::new(path);
    FileData {
        name: p
            .file_name()
            .map(|x| x.to_string_lossy().into_owned())
            .unwrap_or_default(),
        mime_type: p
            .extension()
            .and_then(|x| x.to_str())
            .map(mime_for_extension)
            .unwrap_or_default(),
        base64: STANDARD.encode(bytes),
    }
}

pub async fn read(paths: Vec<String>) -> AppResult<Vec<FileData>> {
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let bytes = match tokio::fs::read(&path).await {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(AppError::new(NOT_FOUND, format!("{path} 파일이 없다.")));
            }
            Err(e) => return Err(e.into()),
        };
        files.push(data(&path, bytes));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    // 잡는 결함: 없는 파일을 빈 파일로 돌려주거나 경로를 포함한 오류를 내지 않는다.
    async fn missing_file_reports_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("missing.txt")
            .to_string_lossy()
            .into_owned();
        let err = match read(vec![path.clone()]).await {
            Ok(_) => panic!("없는 파일을 읽었다"),
            Err(e) => e,
        };
        assert_eq!(err.message, format!("{path} 파일이 없다."));
    }
    #[cfg(target_os = "macos")]
    #[test]
    // 잡는 결함: 확장자에 맞는 MIME을 넣지 않거나 모르는 확장자에 MIME을 지어낸다.
    fn mime_is_taken_from_the_extension() {
        assert_eq!(mime_for_extension("png"), "image/png");
        assert_eq!(mime_for_extension("agentbridge-unknown-extension-xyz"), "");
    }
}
