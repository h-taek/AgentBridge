/// 초를 현지 시각으로 푼다. 풀지 못하면 없다.
pub fn local(seconds: i64) -> Option<libc::tm> {
    let mut tm = std::mem::MaybeUninit::uninit();
    // SAFETY: localtime_r는 성공하면 넘긴 tm을 채우고 공유 버퍼를 쓰지 않는다. null이 아니면 채운 것이다.
    unsafe {
        let filled = !libc::localtime_r(&seconds, tm.as_mut_ptr()).is_null();
        filled.then(|| tm.assume_init())
    }
}
