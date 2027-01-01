// 생성 파일이다. crates/core의 protocol 시험이 만든다. 고치지 않는다.
import type { AttachmentDeleteParams } from "./AttachmentDeleteParams";
import type { AttachmentImportParams } from "./AttachmentImportParams";
import type { AttachmentListResult } from "./AttachmentListResult";
import type { AttachmentSaveParams } from "./AttachmentSaveParams";
import type { Board } from "./Board";
import type { BoardOpenResult } from "./BoardOpenResult";
import type { BoardSetHiddenParams } from "./BoardSetHiddenParams";
import type { BrowserResultParams } from "./BrowserResultParams";
import type { CliRunParams } from "./CliRunParams";
import type { CliRunResult } from "./CliRunResult";
import type { ContextGetResult } from "./ContextGetResult";
import type { ContextRefineResult } from "./ContextRefineResult";
import type { CoreReplaceParams } from "./CoreReplaceParams";
import type { Empty } from "./Empty";
import type { GraphFileParams } from "./GraphFileParams";
import type { GraphFileResult } from "./GraphFileResult";
import type { GraphHit } from "./GraphHit";
import type { GraphOverviewResult } from "./GraphOverviewResult";
import type { GraphSearchParams } from "./GraphSearchParams";
import type { HelloParams } from "./HelloParams";
import type { HelloResult } from "./HelloResult";
import type { HookEventParams } from "./HookEventParams";
import type { HookOutput } from "./HookOutput";
import type { HostWorkspacesSetParams } from "./HostWorkspacesSetParams";
import type { HostWorkspacesSetResult } from "./HostWorkspacesSetResult";
import type { InstallHarnessesResult } from "./InstallHarnessesResult";
import type { InstallRepairParams } from "./InstallRepairParams";
import type { InstallStatusResult } from "./InstallStatusResult";
import type { JsonSchema } from "./JsonSchema";
import type { MemoryDeleteParams } from "./MemoryDeleteParams";
import type { MemoryDoc } from "./MemoryDoc";
import type { MemoryListResult } from "./MemoryListResult";
import type { MemoryPathsResult } from "./MemoryPathsResult";
import type { MemoryReadParams } from "./MemoryReadParams";
import type { MemorySetPinnedParams } from "./MemorySetPinnedParams";
import type { ModelsSetParams } from "./ModelsSetParams";
import type { ModelsTableParams } from "./ModelsTableParams";
import type { ModelsTableResult } from "./ModelsTableResult";
import type { MonitorListResult } from "./MonitorListResult";
import type { NoticeActionParams } from "./NoticeActionParams";
import type { PathResult } from "./PathResult";
import type { SearchQueryParams } from "./SearchQueryParams";
import type { SearchQueryResult } from "./SearchQueryResult";
import type { SessionClosePlanResult } from "./SessionClosePlanResult";
import type { SessionCreateParams } from "./SessionCreateParams";
import type { SessionCreateResult } from "./SessionCreateResult";
import type { SessionDeleteResult } from "./SessionDeleteResult";
import type { SessionDetachResult } from "./SessionDetachResult";
import type { SessionInputParams } from "./SessionInputParams";
import type { SessionListItem } from "./SessionListItem";
import type { SessionOpenParams } from "./SessionOpenParams";
import type { SessionOpenResult } from "./SessionOpenResult";
import type { SessionRef } from "./SessionRef";
import type { SessionRenameParams } from "./SessionRenameParams";
import type { SessionSendPromptParams } from "./SessionSendPromptParams";
import type { SessionSetPinnedParams } from "./SessionSetPinnedParams";
import type { SessionSizeParams } from "./SessionSizeParams";
import type { SettingsGetResult } from "./SettingsGetResult";
import type { SettingsMigrateParams } from "./SettingsMigrateParams";
import type { SettingsMigrateResult } from "./SettingsMigrateResult";
import type { SettingsSetParams } from "./SettingsSetParams";
import type { TerminalShellsResult } from "./TerminalShellsResult";
import type { UsageResult } from "./UsageResult";
import type { ViewerOpenParams } from "./ViewerOpenParams";
import type { ViewerOpenResult } from "./ViewerOpenResult";
import type { ViewerRef } from "./ViewerRef";
import type { ViewerResolveParams } from "./ViewerResolveParams";
import type { ViewerResolveResult } from "./ViewerResolveResult";
import type { WhatsNewTakeParams } from "./WhatsNewTakeParams";
import type { WhatsNewTakeResult } from "./WhatsNewTakeResult";
import type { WorkspaceListResult } from "./WorkspaceListResult";
import type { WorkspaceRef } from "./WorkspaceRef";
import type { WorkspaceReleasedParams } from "./WorkspaceReleasedParams";
import type { WorkspaceRenameParams } from "./WorkspaceRenameParams";

export const PROTOCOL = 1;

export type RequestMap = {
  "hello": { params: HelloParams; result: HelloResult };
  "host.workspaces.set": { params: HostWorkspacesSetParams; result: HostWorkspacesSetResult };
  "host.focus": { params: Empty; result: Empty };
  "session.create": { params: SessionCreateParams; result: SessionCreateResult };
  "session.open": { params: SessionOpenParams; result: SessionOpenResult };
  "session.detach": { params: SessionRef; result: SessionDetachResult };
  "session.input": { params: SessionInputParams; result: Empty };
  "session.resize": { params: SessionSizeParams; result: Empty };
  "session.focus": { params: SessionSizeParams; result: Empty };
  "session.sendPrompt": { params: SessionSendPromptParams; result: Empty };
  "session.closePlan": { params: SessionRef; result: SessionClosePlanResult };
  "session.end": { params: SessionRef; result: Empty };
  "session.rename": { params: SessionRenameParams; result: Empty };
  "session.setPinned": { params: SessionSetPinnedParams; result: Empty };
  "session.delete": { params: SessionRef; result: SessionDeleteResult };
  "session.list": { params: WorkspaceRef; result: Array<SessionListItem> };
  "terminal.shells": { params: Empty; result: TerminalShellsResult };
  "attachment.save": { params: AttachmentSaveParams; result: PathResult };
  "attachment.import": { params: AttachmentImportParams; result: PathResult };
  "attachment.list": { params: Empty; result: AttachmentListResult };
  "attachment.delete": { params: AttachmentDeleteParams; result: Empty };
  "board.get": { params: Empty; result: Board };
  "board.open": { params: SessionRef; result: BoardOpenResult };
  "board.setHidden": { params: BoardSetHiddenParams; result: Empty };
  "workspace.rename": { params: WorkspaceRenameParams; result: Empty };
  "workspace.delete": { params: WorkspaceRef; result: Empty };
  "workspace.released": { params: WorkspaceReleasedParams; result: Empty };
  "workspace.list": { params: Empty; result: WorkspaceListResult };
  "context.get": { params: WorkspaceRef; result: ContextGetResult };
  "context.refine": { params: WorkspaceRef; result: ContextRefineResult };
  "context.reset": { params: WorkspaceRef; result: Empty };
  "memory.list": { params: WorkspaceRef; result: MemoryListResult };
  "memory.read": { params: MemoryReadParams; result: MemoryDoc };
  "memory.setPinned": { params: MemorySetPinnedParams; result: Empty };
  "memory.delete": { params: MemoryDeleteParams; result: Empty };
  "memory.paths": { params: WorkspaceRef; result: MemoryPathsResult };
  "usage.get": { params: Empty; result: UsageResult };
  "usage.refresh": { params: Empty; result: UsageResult };
  "models.table": { params: ModelsTableParams; result: ModelsTableResult };
  "models.set": { params: ModelsSetParams; result: Empty };
  "settings.get": { params: Empty; result: SettingsGetResult };
  "settings.set": { params: SettingsSetParams; result: Empty };
  "settings.migrate": { params: SettingsMigrateParams; result: SettingsMigrateResult };
  "settings.schema": { params: Empty; result: JsonSchema };
  "install.status": { params: Empty; result: InstallStatusResult };
  "install.repair": { params: InstallRepairParams; result: Empty };
  "install.harnesses": { params: Empty; result: InstallHarnessesResult };
  "viewer.open": { params: ViewerOpenParams; result: ViewerOpenResult };
  "viewer.close": { params: ViewerRef; result: Empty };
  "viewer.resolve": { params: ViewerResolveParams; result: ViewerResolveResult };
  "search.query": { params: SearchQueryParams; result: SearchQueryResult };
  "browser.result": { params: BrowserResultParams; result: Empty };
  "monitor.list": { params: WorkspaceRef; result: MonitorListResult };
  "monitor.open": { params: WorkspaceRef; result: Empty };
  "monitor.close": { params: WorkspaceRef; result: Empty };
  "graph.open": { params: WorkspaceRef; result: Empty };
  "graph.close": { params: WorkspaceRef; result: Empty };
  "graph.overview": { params: WorkspaceRef; result: GraphOverviewResult };
  "graph.file": { params: GraphFileParams; result: GraphFileResult };
  "graph.search": { params: GraphSearchParams; result: Array<GraphHit> };
  "notice.action": { params: NoticeActionParams; result: Empty };
  "whatsNew.take": { params: WhatsNewTakeParams; result: WhatsNewTakeResult };
  "core.replace": { params: CoreReplaceParams; result: Empty };
  "core.ping": { params: Empty; result: Empty };
  "cli.run": { params: CliRunParams; result: CliRunResult };
  "hook.event": { params: HookEventParams; result: HookOutput };
};

export type MethodName = keyof RequestMap;
export type RequestParams<M extends MethodName> = RequestMap[M]["params"];
export type RequestResult<M extends MethodName> = RequestMap[M]["result"];

export const METHOD_NAMES: readonly MethodName[] = [
  "hello",
  "host.workspaces.set",
  "host.focus",
  "session.create",
  "session.open",
  "session.detach",
  "session.input",
  "session.resize",
  "session.focus",
  "session.sendPrompt",
  "session.closePlan",
  "session.end",
  "session.rename",
  "session.setPinned",
  "session.delete",
  "session.list",
  "terminal.shells",
  "attachment.save",
  "attachment.import",
  "attachment.list",
  "attachment.delete",
  "board.get",
  "board.open",
  "board.setHidden",
  "workspace.rename",
  "workspace.delete",
  "workspace.released",
  "workspace.list",
  "context.get",
  "context.refine",
  "context.reset",
  "memory.list",
  "memory.read",
  "memory.setPinned",
  "memory.delete",
  "memory.paths",
  "usage.get",
  "usage.refresh",
  "models.table",
  "models.set",
  "settings.get",
  "settings.set",
  "settings.migrate",
  "settings.schema",
  "install.status",
  "install.repair",
  "install.harnesses",
  "viewer.open",
  "viewer.close",
  "viewer.resolve",
  "search.query",
  "browser.result",
  "monitor.list",
  "monitor.open",
  "monitor.close",
  "graph.open",
  "graph.close",
  "graph.overview",
  "graph.file",
  "graph.search",
  "notice.action",
  "whatsNew.take",
  "core.replace",
  "core.ping",
  "cli.run",
  "hook.event",
];
