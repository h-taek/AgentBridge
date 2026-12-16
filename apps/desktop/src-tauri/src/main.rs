// 릴리스 빌드에서 Windows 콘솔 창을 띄우지 않는다. macOS에서는 영향이 없다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    agentbridge_desktop_lib::run();
}
