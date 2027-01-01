use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub use crate::legacy::rename::{finish_move, move_root as move_old_root};

pub fn mark_executable(file: &Path) -> std::io::Result<()> {
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755))
}
