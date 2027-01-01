//! 탭 웹뷰에 입력 넣기.

use super::super::View;
use crate::browser::input::Input;
use crate::error::{AppError, AppResult, UNAVAILABLE};

pub fn chord(_binding: &str) -> AppResult<()> {
    Ok(())
}

pub fn send(_view: View, _input: Input) -> AppResult<()> {
    Err(AppError::new(UNAVAILABLE, "아직 입력을 넣지 못한다"))
}
