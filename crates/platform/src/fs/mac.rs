use std::fs::{DirBuilder, OpenOptions, Permissions};
use std::io;
use std::os::macos::fs::MetadataExt as _;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use super::{FileId, Stat};

pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

pub fn maybe_leaving(_e: &io::Error) -> bool {
    false
}

pub fn private(options: &mut OpenOptions) -> &mut OpenOptions {
    options.mode(0o600)
}

pub fn like(options: &mut OpenOptions, permissions: &Permissions) {
    options.mode(permissions.mode() & 0o7777);
}

pub fn private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    std::fs::set_permissions(path, Permissions::from_mode(0o700))
}

pub fn stat(path: &Path) -> io::Result<Stat> {
    let meta = std::fs::metadata(path)?;
    let ns = |secs: i64, nsec: i64| i128::from(secs) * 1_000_000_000 + i128::from(nsec);
    Ok(Stat {
        id: FileId {
            volume: meta.dev(),
            file: meta.ino().into(),
        },
        changed_ns: ns(meta.ctime(), meta.ctime_nsec()),
        created_ns: ns(meta.st_birthtime(), meta.st_birthtime_nsec()),
    })
}

pub fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(from)?, to)
}

pub fn trash(path: &Path) -> Result<(), trash::Error> {
    use trash::macos::{DeleteMethod, TrashContextExtMacos};

    // 기본 방식은 Finder에 시켜 자동화 권한을 묻는다.
    let mut context = trash::TrashContext::default();
    context.set_delete_method(DeleteMethod::NsFileManager);
    context.delete(path)
}
