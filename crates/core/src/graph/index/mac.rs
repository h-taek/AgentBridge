/// 이 프로세스의 우선순위를 낮춘다.
pub fn yield_to_others() {
    // SAFETY: 포인터 인자가 없다.
    unsafe { libc::nice(10) };
}
