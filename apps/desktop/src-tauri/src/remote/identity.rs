//! 이 앱의 `clientId`: 처음 켤 때 만들어 앱 저장소에 두는 무작위 id. 기기를 가리는 데도 쓰므로(spec/03 14.1절), 앱 저장소를 통째로 옮긴
//! 새 맥이 옛 맥과 같은 기기로 보이지 않게 만든 맥의 하드웨어 id를 함께 적고 다르면 새로 만든다.

use std::path::Path;

fn machine() -> String {
    let mut id = [0u8; 16];
    let wait = libc::timespec {
        tv_sec: 1,
        tv_nsec: 0,
    };
    // SAFETY: 16바이트 버퍼와 유효한 timespec을 넘긴다.
    unsafe { libc::gethostuuid(id.as_mut_ptr(), &wait) };
    id.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn load(root: &Path) -> std::io::Result<String> {
    let path = root.join("client-id");
    let machine = machine();
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Some((id, on)) = text.trim().split_once(' ')
        && on == machine
        && !id.is_empty()
    {
        return Ok(id.to_owned());
    }
    let id = ergane_platform::random::hex(16)?;
    let written = std::fs::create_dir_all(root)
        .and_then(|()| std::fs::write(&path, format!("{id} {machine}\n")));
    if let Err(e) = written {
        tracing::warn!("clientId를 적지 못했다: {e}");
    }
    Ok(id)
}
