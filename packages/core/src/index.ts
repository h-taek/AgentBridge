// @agentbridge/core — shared logic for the desktop app and the VS Code extension.

// 공유 타입
export * from './shared/cli';
export * from './shared/ir';
export * from './shared/turns';
export * from './shared/global';
export * from './shared/usage';
export * from './globalPaths';
export * from './globalMarkdown';
export * from './globalValidate';
export * from './globalStore';
export * from './gitRemote';
export * from './projectWorkspaces';
export * from './proposalStore';
export * from './proposalParse';
export * from './proposalPrompt';
export * from './proposalCursor';
export * from './proposalPass';
export * from './globalSearch';
export * from './globalInject';
export * from './memoryReadLog';
export * from './usage/normalize';
export * from './usage/endpoints';

// 순수 유틸
export * from './shellQuote';
export * from './cliGlobalDirs';

// IR module
export * from './irModule/parse';
export * from './irModule/prompt';

// 사이드이펙트 추상화
export * from './interfaces';

// 저장소
export * from './storageRoot';
export * from './legacyMigration';
export * from './fileLock';
export * from './workspaceId';
export * from './turnsStore';
export * from './sessionTitle';
export * from './irStore';
export * from './workspaceStore';
export * from './workspaceTakeover';
export * from './hookStatusStore';
export * from './sessionRegistry';
export * from './sessionOwner';
export * from './windowMarker';
export * from './replayPaths';
export * from './replayRetention';
export * from './turnCounter';
export * from './fileTail';
export * from './transcriptReader/types';
export * from './transcriptReader/util';
export * from './transcriptReader/claudeReader';
export * from './transcriptReader/codexReader';
export * from './transcriptReader/agyReader';
export * from './transcriptReader/watcher';
export * from './transcriptReader/manager';
export * from './transcriptReader/captureManager';
export * from './sessionFileWatcher';
export * from './ownerWatcher';
// attachmentStore는 데스크탑 미사용 (외부 경로 직접 입력 방식) — 2026-06-01 apps/extension/src/core/로 이전.
// workspaceStore는 sessionRegistry/turnRecorder 통합과 함께 Phase 6에서 재정리 예정 (현재 데스크탑은
// 자체 824줄 구현 중인데, 그 안 750줄이 sessionRegistry/lock/legacy 마이그레이션이고 진짜 본체는 ~50줄).

// 환경 / PTY
export * from './envProbe';
export * from './contextTag';

// hook
export * from './hookInstaller';

// 에이전트용 CLI 명령 본체 (0.5.0 B-5). 엔트리(bin/agentbridge.js)는 상대 경로로 부르고,
// 배럴은 테스트와 호스트가 쓴다.
export * from './agentCli/irRender';
export * from './agentCli/read';
export * from './agentCli/write';
export * from './agentCli/status';
export * from './agentCli/uninstall';
export * from './agentCli/agent';

// 호스트 핸드셰이크 통로 (0.5.0 B-5)
export * from './hostRequest';
export * from './hostRequestHandler';

// 전역 스킬 (0.5.0 B-5)
export * from './skillInstaller';
export * from './skillTemplate';
export * from './cleanupSkillTemplate';
export * from './orchestrationSkillTemplate';

// refine
export * from './refineHeadless';
export * from './refineDispatcher';
export * from './sessionNamePrompt';
export * from './refineCliArgs';
export * from './refineHome';

// compaction
export * from './compactionScheduler';

// quota
export * from './quotaTracker';

// PTY 공용 타입
export * from './pty/types';

// CLI 어댑터
export * from './cliAdapter/index';
export * from './cliAdapter/agyResume';
export * from './cliAdapter/hookSessionCapture';
export * from './cliAdapter/turnSignal';
export * from './cliAdapter/codexSandbox';
export * from './cliAdapter/launchArgs';
export * from './sessionStatus';
export * from './permissionWait';

// 서브에이전트 (0.5.0 4단계)
export * from './modelTable';
export * from './modelScores';
export * from './agent/reportState';
export * from './agent/commandAfterTurnStart';
export * from './agent/gitWorktree';
export * from './agent/bridgeNames';
export * from './agent/cleanup';
export * from './agent/diffMerge';
export * from './agent/subEnvironment';
export * from './agent/agyTrust';
export * from './agent/claudeTrust';

// HTML 뷰어 (0.7.0)
export * from './viewerStamp';
export * from './viewerPayload';
export * from './viewerServer';
export * from './viewerWatch';
