//! 페이지의 대화상자(`ScriptDialogOpening`).

use tauri::Url;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_SCRIPT_DIALOG_KIND, COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT,
    COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD, COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM,
};
use webview2_com::ScriptDialogOpeningEventHandler;

use super::super::{View, taken, view_id, wide};
use crate::browser::dialog::{self, Dialog};

/// 대화상자는 탭마다 `listen`이 받는다.
pub fn hook(_main: View) -> bool {
    true
}

/// 이 탭의 대화상자를 시스템 창 대신 화면에 묻는다.
pub fn listen(view: &View) {
    let id = view_id(view);
    let opening = ScriptDialogOpeningEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_SCRIPT_DIALOG_KIND::default();
        let waiting = unsafe {
            args.Kind(&mut kind)?;
            // 떠날지 묻는 것은 macOS에서도 띄우지 않고 떠난다.
            if kind == COREWEBVIEW2_SCRIPT_DIALOG_KIND_BEFOREUNLOAD {
                return args.Accept();
            }
            args.GetDeferral()?
        };
        let uri = taken(|uri| unsafe { args.Uri(uri) });
        let dialog = Dialog {
            kind: match kind {
                COREWEBVIEW2_SCRIPT_DIALOG_KIND_ALERT => "alert",
                COREWEBVIEW2_SCRIPT_DIALOG_KIND_CONFIRM => "confirm",
                _ => "prompt",
            },
            message: taken(|text| unsafe { args.Message(text) }),
            default: Some(taken(|text| unsafe { args.DefaultText(text) }))
                .filter(|text| !text.is_empty()),
            origin: Url::parse(&uri)
                .map_or_else(|_| "null".into(), |u| u.origin().ascii_serialization()),
        };
        let default = dialog.default.clone().unwrap_or_default();
        let answer = move |accept: bool, text: Option<String>| {
            let answered = unsafe {
                let accepted = if accept {
                    args.SetResultText(&wide(text.unwrap_or(default)))
                        .and_then(|()| args.Accept())
                } else {
                    Ok(())
                };
                accepted.and(waiting.Complete())
            };
            if let Err(e) = answered {
                tracing::warn!("대화상자의 답을 페이지에 주지 못했다: {e}");
            }
        };
        dialog::ask(id, dialog, Box::new(answer));
        Ok(())
    }));
    let mut token = 0;
    let set = unsafe {
        view.core
            .Settings()
            .and_then(|s| s.SetAreDefaultScriptDialogsEnabled(false))
            .and_then(|()| view.core.add_ScriptDialogOpening(&opening, &mut token))
    };
    if let Err(e) = set {
        tracing::warn!("페이지의 대화상자를 받지 못한다: {e}");
    }
}
