//! 탭 웹뷰의 격리 공간 스크립트와 메시지 통로.

use crate::error::{AppError, AppResult};
use serde_json::Value;

#[derive(Clone, Copy)]
pub enum World {
    Page,
    Agent,
}

pub fn parse_world(name: &str) -> AppResult<World> {
    match name {
        "page" => Ok(World::Page),
        "agent" => Ok(World::Agent),
        _ => Err(AppError::invalid("알 수 없는 스크립트 공간이다")),
    }
}

pub fn object_args(args: &Value) -> AppResult<()> {
    if args.is_object() {
        Ok(())
    } else {
        Err(AppError::invalid("스크립트 인자는 객체여야 한다"))
    }
}

pub fn wrap_body(body: &str) -> String {
    format!(
        "const __abValue = await (async () => {{\n{body}\n}})();\nreturn JSON.stringify(__abValue === undefined ? null : __abValue);"
    )
}

pub use crate::platform::browser::world::{call, install, remove, remove_dialog_script};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    // 잡는 결함: 본문이 await 결과나 이름 있는 인자를 잃거나 undefined를 JSON으로 돌리지 못한다.
    #[test]
    fn wraps_body_for_json_result() {
        assert_eq!(
            wrap_body("return arg;"),
            "const __abValue = await (async () => {\nreturn arg;\n})();\nreturn JSON.stringify(__abValue === undefined ? null : __abValue);"
        );
    }
    // 잡는 결함: 모르는 공간 이름이 페이지나 격리 공간으로 실행된다.
    #[test]
    fn rejects_unknown_world() {
        assert!(matches!(parse_world("page"), Ok(World::Page)));
        assert!(matches!(parse_world("agent"), Ok(World::Agent)));
        assert!(parse_world("other").is_err());
    }
    // 잡는 결함: 객체가 아닌 인자가 WebKit의 arguments로 넘어간다.
    #[test]
    fn only_object_arguments_are_accepted() {
        assert!(object_args(&json!({"a": [1, true, null]})).is_ok());
        assert!(object_args(&json!([])).is_err());
        assert!(object_args(&Value::Null).is_err());
    }
}
