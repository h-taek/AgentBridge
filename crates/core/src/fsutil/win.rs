/// 초를 현지 시각으로 푼다. 풀지 못하면 없다.
pub fn local(seconds: i64) -> Option<libc::tm> {
    let mut tm = std::mem::MaybeUninit::uninit();
    // SAFETY: localtime_s는 넘긴 tm만 채우고, 0을 돌려주면 채운 것이다.
    unsafe {
        let filled = libc::localtime_s(tm.as_mut_ptr(), &seconds) == 0;
        filled.then(|| tm.assume_init())
    }
}
