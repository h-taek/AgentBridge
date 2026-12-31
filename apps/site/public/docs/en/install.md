# Install

Install the desktop app, the VS Code extension, or both.

## Requirements

- A Mac with Apple silicon
- macOS 13.3 or later for the desktop app
- At least one of these CLIs

| Harness | Command | Sign in |
|---|---|---|
| Claude Code | `claude` | On first run |
| Codex | `codex` | On first run |
| Antigravity | `agy` | `agy /auth` |
| OpenCode 2 or later | `opencode` | Connect a model provider or local model in OpenCode |
| Hermes | `hermes` | Connect a model provider or local model with `hermes model` |

> note: Ergane does not install the CLIs. Install them first, then run each one once in a terminal to sign in.

## Desktop app

Run in a terminal:

```
curl -fsSL https://ergane.work/install.sh | sh
```

Or download it yourself:

1. Download `ergane-desktop-darwin-arm64-<version>.dmg` from [GitHub Releases](https://github.com/h-taek/Ergane/releases).
2. Open the file and install Ergane.
3. Launch Ergane.

New versions install automatically and take effect when you restart the app. You can turn off automatic updates in **Settings > General**.

## VS Code extension

Search for **Ergane** in the Extensions view and install it. It works in VS Code 1.106 or later, Antigravity, and Cursor.

- [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=h-taek.ergane)
- [Open VSX](https://open-vsx.org/extension/h-taek/ergane)

See [VS Code extension](https://ergane.work/docs/en/vscode.md) for usage details.

## Upgrade from AgentBridge

Ergane is the new name for AgentBridge. On first launch, it moves your sessions, conversation history, memory, and settings from `~/agentbridge` to `~/ergane`.

> note: Your data cannot be moved while AgentBridge is running. Update or uninstall the AgentBridge extension, then reload every open IDE window.
