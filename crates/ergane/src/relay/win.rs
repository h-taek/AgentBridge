/// SSH 세션에서는 사용자의 화면에 앱을 띄울 수 없다.
pub async fn launch() -> Result<(), String> {
    Err(ergane_shared::relay::UNSUPPORTED.into())
}
