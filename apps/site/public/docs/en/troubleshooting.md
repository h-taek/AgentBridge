# Troubleshooting

Common problems and how to fix them.

## A harness shows as 'Not installed'

Ergane could not find the CLI in your login shell. Check in a terminal:

```
which claude codex agy opencode hermes
```

On Windows PowerShell, use `Get-Command claude, codex, agy, opencode, hermes`.

If no path appears, install the CLI or check `PATH` in your shell profile. **Settings > Agents** shows the path Ergane found. OpenCode must be version 2 or later.

## A new session does not know about earlier work

- Check that you opened it in the same project folder. Each project has its own context.
- Conversations in terminal tabs or outside Ergane are not saved.
- Check that Hooks says 'Installed' in **Settings > Agents**. If not, select **Reinstall**.
- If Codex asks whether to trust the hooks, allow them.

## The summary does not update

Check that Summary harness is not **Off** in **Settings > Context**. Harnesses with no usage left are skipped until they reset. Recent conversations are saved even when summaries are paused.

## Usage does not appear

Usage is hidden for CLIs you are not signed in to. If your sign-in expired, run that CLI once. Usage is not available for OpenCode or Hermes.

## An agent cannot use a browser tab

- The session must be open in the desktop app.
- If you selected **Stop agent control** on a tab, select an element in that tab and send it to the session to allow it again.
- An agent cannot use a tab that another session is using.

## Cannot connect to an SSH host

| Problem | Fix |
|---|---|
| The Ergane desktop app is missing | Install the app on the remote computer |
| The app could not be launched | Log in to the desktop of the remote computer with the same account |
| The versions differ | Update the app on the computer named in the message |
| The host key changed | Verify the new host key fingerprint on the remote computer, then delete the old key from `~/.ssh/known_hosts` |

## Report a problem

Open a [GitHub issue](https://github.com/h-taek/Ergane/issues) with your app version and steps to reproduce. You can find the version and the log folder in **Settings > Diagnostics**.

> warn: Check the log for personal information and secrets before you attach it.
