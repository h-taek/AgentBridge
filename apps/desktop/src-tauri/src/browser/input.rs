//! 에이전트가 탭에 넣는 입력(spec/02 6.10절). 넣는 일은 `platform::browser::input`에 있다.
use crate::error::{AppError, AppResult};
use crate::platform::browser::input::chord;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Input {
    Click {
        x: f64,
        y: f64,
        button: Button,
        count: u8,
        mods: Vec<String>,
    },
    Move {
        x: f64,
        y: f64,
    },
    Drag {
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
    },
    Scroll {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    Text {
        text: String,
    },
    Key {
        chord: String,
    },
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    Left,
    Right,
}

pub const SHIFT: u64 = 1 << 17;
pub const CTRL: u64 = 1 << 18;
pub const ALT: u64 = 1 << 19;
pub const CMD: u64 = 1 << 20;

pub fn modifiers<'a>(mods: impl Iterator<Item = &'a str>) -> AppResult<u64> {
    let mut flags = 0;
    for m in mods {
        flags |= match m.to_ascii_lowercase().as_str() {
            "cmd" => CMD,
            "shift" => SHIFT,
            "alt" => ALT,
            "ctrl" => CTRL,
            _ => return Err(AppError::invalid(format!("모르는 수식키: {m}"))),
        };
    }
    Ok(flags)
}

impl Input {
    pub fn validate(&self) -> AppResult<()> {
        let finite = |v: &[f64]| v.iter().all(|v| v.is_finite());
        match self {
            Self::Click {
                x, y, count, mods, ..
            } if finite(&[*x, *y]) && (1..=3).contains(count) => {
                modifiers(mods.iter().map(String::as_str))?;
            }
            Self::Move { x, y } if finite(&[*x, *y]) => {}
            Self::Drag { x0, y0, x1, y1 } if finite(&[*x0, *y0, *x1, *y1]) => {}
            Self::Scroll { x, y, dx, dy }
                if finite(&[*x, *y, *dx, *dy])
                    && dx.abs() <= i32::MAX as f64
                    && dy.abs() <= i32::MAX as f64 => {}
            Self::Text { .. } => {}
            Self::Key { chord: binding } => {
                chord(binding)?;
            }
            _ => return Err(AppError::invalid("입력 값이 올바르지 않다")),
        }
        Ok(())
    }
}

pub use crate::platform::browser::input::send;
