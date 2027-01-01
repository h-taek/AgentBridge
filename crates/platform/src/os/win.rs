use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

pub const NAME: &str = "windows";

/// `GetVersionEx`는 매니페스트가 없는 프로그램에 옛 버전을 알리므로 쓰지 않는다.
pub fn build() -> Option<u32> {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: 크기를 적은 구조체를 넘긴다.
    (unsafe { RtlGetVersion(&mut info) } == 0).then_some(info.dwBuildNumber)
}
