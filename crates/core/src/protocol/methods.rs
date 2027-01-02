//! 요청 표지 타입(spec/03 5.2~5.4절). 이름·인자·결과를 한 곳에서 묶는다.
//!
//! 처리기 등록은 `Registry::handle::<methods::SessionCreate, _, _>(...)`처럼 이 표지로 한다.
//! 인자·결과 타입이 표지와 다르면 컴파일되지 않는다.

use std::collections::BTreeSet;

use ts_rs::TS;

use super::*;
use crate::types::SessionMeta;

macro_rules! methods {
    ($( $(#[$doc:meta])* $ty:ident => $name:literal : $params:ty => $result:ty ; )*) => {
        $(
            $(#[$doc])*
            pub struct $ty;
            impl Method for $ty {
                const NAME: &'static str = $name;
                type Params = $params;
                type Result = $result;
            }
        )*

        /// 모든 요청 이름.
        pub const ALL: &[&str] = &[$($name),*];

        fn request_map_entries(cfg: &ts_rs::Config) -> Vec<(&'static str, String, String)> {
            vec![$( ($name, <$params as TS>::name(cfg), <$result as TS>::name(cfg)) ),*]
        }
    };
}

methods! {
    /// 연결의 첫 메시지(spec/03 5.2절).
    Hello => "hello": HelloParams => HelloResult;

    HostWorkspacesSet => "host.workspaces.set": HostWorkspacesSetParams => HostWorkspacesSetResult;
    HostFocus => "host.focus": Empty => Empty;

    SessionCreate => "session.create": SessionCreateParams => SessionCreateResult;
    SessionOpen => "session.open": SessionOpenParams => SessionOpenResult;
    SessionDetach => "session.detach": SessionRef => SessionDetachResult;
    SessionInput => "session.input": SessionInputParams => Empty;
    SessionResize => "session.resize": SessionSizeParams => Empty;
    SessionFocus => "session.focus": SessionSizeParams => Empty;
    SessionSendPrompt => "session.sendPrompt": SessionSendPromptParams => Empty;
    SessionClosePlan => "session.closePlan": SessionRef => SessionClosePlanResult;
    SessionEnd => "session.end": SessionRef => Empty;
    SessionRename => "session.rename": SessionRenameParams => Empty;
    SessionSetPinned => "session.setPinned": SessionSetPinnedParams => Empty;
    SessionDelete => "session.delete": SessionRef => SessionDeleteResult;
    SessionList => "session.list": WorkspaceRef => Vec<SessionListItem>;
    TerminalShells => "terminal.shells": Empty => TerminalShellsResult;

    AttachmentSave => "attachment.save": AttachmentSaveParams => PathResult;
    AttachmentImport => "attachment.import": AttachmentImportParams => PathResult;
    AttachmentList => "attachment.list": Empty => AttachmentListResult;
    AttachmentDelete => "attachment.delete": AttachmentDeleteParams => Empty;

    BoardGet => "board.get": Empty => Board;
    BoardOpen => "board.open": SessionRef => BoardOpenResult;
    BoardSetHidden => "board.setHidden": BoardSetHiddenParams => Empty;
    WorkspaceRename => "workspace.rename": WorkspaceRenameParams => Empty;
    WorkspaceDelete => "workspace.delete": WorkspaceRef => Empty;
    WorkspaceReleased => "workspace.released": WorkspaceReleasedParams => Empty;
    WorkspaceList => "workspace.list": Empty => WorkspaceListResult;

    ContextGet => "context.get": WorkspaceRef => ContextGetResult;
    ContextRefine => "context.refine": WorkspaceRef => ContextRefineResult;
    ContextReset => "context.reset": WorkspaceRef => Empty;

    MemoryList => "memory.list": WorkspaceRef => MemoryListResult;
    MemoryRead => "memory.read": MemoryReadParams => MemoryDoc;
    MemorySetPinned => "memory.setPinned": MemorySetPinnedParams => Empty;
    MemoryDelete => "memory.delete": MemoryDeleteParams => Empty;
    MemoryPaths => "memory.paths": WorkspaceRef => MemoryPathsResult;

    UsageGet => "usage.get": Empty => UsageResult;
    UsageRefresh => "usage.refresh": Empty => UsageResult;

    ModelsTable => "models.table": ModelsTableParams => ModelsTableResult;
    ModelsSet => "models.set": ModelsSetParams => Empty;

    SettingsGet => "settings.get": Empty => SettingsGetResult;
    SettingsSet => "settings.set": SettingsSetParams => Empty;
    SettingsMigrate => "settings.migrate": SettingsMigrateParams => SettingsMigrateResult;
    SettingsSchema => "settings.schema": Empty => JsonSchema;

    InstallStatus => "install.status": Empty => InstallStatusResult;
    InstallRepair => "install.repair": InstallRepairParams => Empty;
    InstallHarnesses => "install.harnesses": Empty => InstallHarnessesResult;

    ViewerOpen => "viewer.open": ViewerOpenParams => ViewerOpenResult;
    ViewerClose => "viewer.close": ViewerRef => Empty;
    ViewerResolve => "viewer.resolve": ViewerResolveParams => ViewerResolveResult;

    SearchQuery => "search.query": SearchQueryParams => SearchQueryResult;

    BrowserResult => "browser.result": BrowserResultParams => Empty;

    MonitorList => "monitor.list": WorkspaceRef => MonitorListResult;
    MonitorOpen => "monitor.open": WorkspaceRef => Empty;
    MonitorClose => "monitor.close": WorkspaceRef => Empty;

    GraphOpen => "graph.open": WorkspaceRef => Empty;
    GraphClose => "graph.close": WorkspaceRef => Empty;
    GraphOverview => "graph.overview": WorkspaceRef => GraphOverviewResult;
    GraphFile => "graph.file": GraphFileParams => GraphFileResult;
    GraphSearch => "graph.search": GraphSearchParams => Vec<GraphHit>;

    NoticeAction => "notice.action": NoticeActionParams => Empty;

    WhatsNewTake => "whatsNew.take": WhatsNewTakeParams => WhatsNewTakeResult;

    CoreReplace => "core.replace": CoreReplaceParams => Empty;
    CorePing => "core.ping": Empty => Empty;

    /// CLI 연결만 부른다(spec/03 5.4절).
    CliRun => "cli.run": CliRunParams => CliRunResult;
    /// 훅 연결만 부른다(spec/03 5.4절).
    HookEvent => "hook.event": HookEventParams => HookOutput;
}

/// 저장소를 바꾸지 않는 요청. 복구가 실패한 읽기 전용 core에서도 받는다. 나머지 요청은 바꾸는 요청이다.
/// `cli.run`은 명령별로 다르다(`Registry::cli`·`cli_read`). `host.workspaces.set`은 화면을 그리는 데 필요해 받되,
/// 읽기 전용이면 `Core`가 최초 초기화(`workspace_registered`)와 `on_host_workspaces`를 건너뛴다.
pub const READ_ONLY: &[&str] = &[
    "hello",
    "host.workspaces.set",
    "host.focus",
    "session.closePlan",
    "session.list",
    "terminal.shells",
    "board.get",
    "board.open",
    "context.get",
    "memory.list",
    "memory.read",
    "memory.paths",
    "usage.get",
    "usage.refresh",
    "models.table",
    "settings.get",
    "settings.schema",
    "install.status",
    "install.harnesses",
    "viewer.open",
    "viewer.close",
    "viewer.resolve",
    "search.query",
    "monitor.list",
    // 색인은 다시 만들 수 있는 것이라 복구가 실패한 core에서도 만든다.
    "graph.open",
    "graph.close",
    "graph.overview",
    "graph.file",
    "graph.search",
    "core.replace",
    "core.ping",
    "cli.run",
];

/// 저장소를 바꾸는 요청인가. `notice.action`은 단추별로 `notice_action_is_mutating`이 정한다.
pub fn is_mutating(name: &str) -> bool {
    !READ_ONLY.contains(&name)
}

/// 알림 단추가 저장소·설정을 바꾸는가. `mute`·`open-file`만 바꾸지 않는다(읽기 전용 core에서도 받는다).
pub fn notice_action_is_mutating(action_id: &str) -> bool {
    !matches!(
        action_id,
        super::notice_action_id::MUTE | super::notice_action_id::OPEN_FILE
    )
}

/// 내보낼 이름 있는 타입. 요청 인자·결과에서 닿는 타입은 `export_all`이 함께 내보낸다.
pub(super) fn export_types(cfg: &ts_rs::Config) -> Result<(), ts_rs::ExportError> {
    macro_rules! export {
        ($($t:ty),* $(,)?) => { $( <$t as TS>::export_all(cfg)?; )* };
    }
    export!(
        Empty,
        ErrorData,
        RpcError,
        HelloParams,
        HelloResult,
        HostWorkspacesSetParams,
        HostWorkspacesSetResult,
        TerminalShellsResult,
        SessionCreateParams,
        SessionCreateResult,
        SessionOpenParams,
        SessionOpenResult,
        SessionRef,
        SessionDetachResult,
        SessionInputParams,
        SessionSizeParams,
        SessionSendPromptParams,
        SessionClosePlanResult,
        SessionDeleteResult,
        SessionRenameParams,
        SessionSetPinnedParams,
        WorkspaceRef,
        SessionListItem,
        SessionMeta,
        AttachmentSaveParams,
        AttachmentImportParams,
        AttachmentListResult,
        AttachmentDeleteParams,
        PathResult,
        Board,
        BoardOpenResult,
        BoardSetHiddenParams,
        WorkspaceRenameParams,
        WorkspaceReleasedParams,
        WorkspaceListResult,
        ContextGetResult,
        ContextRefineResult,
        MemoryListResult,
        MemoryReadParams,
        MemoryDoc,
        MemorySetPinnedParams,
        MemoryDeleteParams,
        MemoryPathsResult,
        UsageResult,
        ModelsTableParams,
        ModelsTableResult,
        ModelsSetParams,
        SettingsGetResult,
        SettingsSetParams,
        SettingsMigrateParams,
        SettingsMigrateResult,
        JsonSchema,
        InstallStatusResult,
        InstallRepairParams,
        InstallHarnessesResult,
        ViewerOpenParams,
        ViewerOpenResult,
        ViewerRef,
        ViewerResolveParams,
        ViewerResolveResult,
        SearchQueryParams,
        SearchQueryResult,
        BrowserResultParams,
        MonitorListResult,
        GraphOverviewResult,
        GraphFileParams,
        GraphFileResult,
        GraphSearchParams,
        GraphHit,
        NoticeActionParams,
        WhatsNewTakeParams,
        WhatsNewTakeResult,
        CoreReplaceParams,
        CoreInfo,
        CliRunParams,
        CliRunResult,
        HookEventParams,
        HookOutput,
        Event,
    );
    Ok(())
}

/// `methods.ts`: 요청 이름 → 인자·결과 타입 표.
pub(super) fn methods_ts(cfg: &ts_rs::Config, exported: &BTreeSet<String>) -> String {
    let entries = request_map_entries(cfg);
    let ident = regex::Regex::new(r"[A-Za-z_][A-Za-z0-9_]*").expect("regex");
    let mut used: BTreeSet<String> = BTreeSet::new();
    for (_, p, r) in &entries {
        for m in ident.find_iter(p).chain(ident.find_iter(r)) {
            if exported.contains(m.as_str()) {
                used.insert(m.as_str().to_owned());
            }
        }
    }
    let mut out =
        String::from("// 생성 파일이다. crates/core의 protocol 시험이 만든다. 고치지 않는다.\n");
    for n in &used {
        out.push_str(&format!("import type {{ {n} }} from \"./{n}\";\n"));
    }
    out.push_str(&format!("\nexport const PROTOCOL = {PROTOCOL};\n\n"));
    out.push_str("export type RequestMap = {\n");
    for (name, p, r) in &entries {
        out.push_str(&format!("  \"{name}\": {{ params: {p}; result: {r} }};\n"));
    }
    out.push_str("};\n\n");
    out.push_str("export type MethodName = keyof RequestMap;\n");
    out.push_str("export type RequestParams<M extends MethodName> = RequestMap[M][\"params\"];\n");
    out.push_str(
        "export type RequestResult<M extends MethodName> = RequestMap[M][\"result\"];\n\n",
    );
    out.push_str("export const METHOD_NAMES: readonly MethodName[] = [\n");
    for (name, _, _) in &entries {
        out.push_str(&format!("  \"{name}\",\n"));
    }
    out.push_str("];\n");
    out
}
