use windows_sys::Win32::System::Threading::{
    BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
};

/// 이 프로세스의 우선순위를 낮춘다.
pub fn yield_to_others() {
    // SAFETY: 이 프로세스를 뜻하는 정해진 손잡이다.
    unsafe { SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS) };
}
