# Install

Install the desktop app, the VS Code extension, or both.

## Requirements

- An Apple Silicon Mac with macOS 13.3 or later, or a Windows 11 x64 PC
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

### macOS

Run in a terminal:

```
curl -fsSL https://ergane.work/install.sh | sh
```

Or download it yourself:

1. Download `ergane-desktop-darwin-arm64-<version>.dmg` from [GitHub Releases](https://github.com/h-taek/Ergane/releases).
2. Open the file and install Ergane.
3. Launch Ergane.

### Windows

Run in PowerShell:

```
irm https://ergane.work/install.ps1 | iex
```

Or download `ergane-desktop-windows-x64-<version>-setup.exe` from [GitHub Releases](https://github.com/h-taek/Ergane/releases), open it, and follow the installer. If Windows shows a protection prompt, select **More info > Run anyway**.

New versions install automatically and take effect when you restart the app. You can turn off automatic updates in **Settings > General**.

## VS Code extension

Search for **Ergane** in the Extensions view and install it. It works in VS Code 1.106 or later, Antigravity, and Cursor.

- [Visual Studio Marketplace](https://marketplace.visualstudio.com/items?itemName=h-taek.ergane)
- [Open VSX](https://open-vsx.org/extension/h-taek/ergane)

See [VS Code extension](https://ergane.work/docs/en/vscode.md) for usage details.

## Upgrade from AgentBridge

Ergane is the new name for AgentBridge. On first launch, it moves your sessions, conversation history, memory, and settings from `~/agentbridge` to `~/ergane`.

> note: Your data cannot be moved while AgentBridge is running. Update or uninstall the AgentBridge extension, then reload every open IDE window.
