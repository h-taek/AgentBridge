use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

/// agy의 로그인은 키체인에 있고, 키체인은 홈 아래에서 찾는다.
pub fn share_credentials(home: &Path, dir: &Path) -> io::Result<()> {
    let keychains = "Library/Keychains";
    link_once(&home.join(keychains), &dir.join(keychains))
}

fn link_once(target: &Path, path: &Path) -> io::Result<()> {
    if !super::present(path)? {
        fs::create_dir_all(path.parent().expect("box link parent"))?;
        symlink(target, path)?;
    }
    Ok(())
}

/// 읽기 전용 폴더가 든 박스도 지울 수 있게 한다.
pub fn make_writable(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let mode = meta.permissions().mode();
    if mode & 0o200 == 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o200))?;
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            make_writable(&entry.path(), &fs::symlink_metadata(entry.path())?)?;
        }
    }
    Ok(())
}
