# Install

Install the desktop app, the VS Code extension, or both.

## Requirements

- A Mac with Apple silicon
- At least one of these CLIs

| Harness | Command | Sign in |
|---|---|---|
| Claude Code | `claude` | On first run |
| Codex | `codex` | On first run |
| Antigravity | `agy` | `agy /auth` |

> note: Ergane does not install the CLIs. Install them first, then run each one once in a terminal to sign in.

## Desktop app

1. Download `ergane-desktop-darwin-arm64-<version>.dmg` from [GitHub Releases](https://github.com/h-taek/Ergane/releases).
2. Open the file and install Ergane.
3. Launch Ergane.

Ergane checks for updates at launch and every hour, and installs them in the background. Select **Restart** in the notification to apply the update. Otherwise, it is applied the next time you open the app.

## VS Code extension

Search for **Ergane** in the Extensions view and install it. It works in VS Code 1.106 or later, Antigravity, and Cursor.

- [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=h-taek.ergane)
- [Open VSX](https://open-vsx.org/extension/h-taek/ergane)

See [VS Code extension](https://ergane.work/docs/en/vscode.md) for usage details.

## Upgrade from AgentBridge

Ergane is the new name for AgentBridge. On first launch, it moves your sessions, conversation history, memory, and settings from `~/agentbridge` to `~/ergane`.

> note: Your data cannot be moved while AgentBridge is running. Update or uninstall the AgentBridge extension, then reload every open IDE window.
