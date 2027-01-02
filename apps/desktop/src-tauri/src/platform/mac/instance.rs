//! 같은 저장소를 쓰는 앱을 하나만 켠다. LaunchServices가 켜져 있는 앱을 앞으로 내므로 할 일이 없다.

use std::path::Path;

pub fn claim(_identifier: &str, _root: &Path) -> bool {
    true
}

pub fn release() {}
