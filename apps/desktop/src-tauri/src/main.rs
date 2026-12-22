// 릴리스 빌드에서 Windows 콘솔 창을 띄우지 않는다. macOS에서는 영향이 없다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `ssh`가 비밀번호를 물으려고 이 실행 파일을 불렀다(remote/askpass.rs).
    use agentbridge_desktop_lib::remote::askpass;
    if let Ok(sock) = std::env::var(askpass::ENV) {
        std::process::exit(askpass::helper(&sock));
    }
    agentbridge_desktop_lib::run();
}
