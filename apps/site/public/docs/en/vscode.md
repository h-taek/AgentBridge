# VS Code extension

Use Ergane inside VS Code, Antigravity, or Cursor.

## Views

| Location | Contents |
|---|---|
| Sessions | Session list and usage |
| Context | Summary, conversations, and long-term memory |
| Board | Character board, in the secondary side bar |

Sessions open as editor tabs, so you can use the IDE's own split view.

## Open a session

Select **+** in the Sessions panel or the Ergane icon at the top right of the editor, then choose a harness. To insert a file path, hold [[Shift]] and drop a file from the Explorer on the session.

## Commands

Type `Ergane` in the Command Palette.

| Command | Action |
|---|---|
| Ergane: New session with harness | Choose a harness and open a session |
| Ergane: Select session | Find and open a session |
| Ergane: Summarize context now | Summarize the context now |
| Ergane: Reset context | Reset the context. Long-term memory is kept |
| Ergane: Open board | Open the character board |
| Ergane: Open in HTML viewer | Open the current HTML file in the viewer |
| Ergane: Open settings | Open `~/ergane/settings.json` |

## Extension settings

| Setting | Default | Description |
|---|---|---|
| `ergane.board.cardSize` | `medium` | Board card size: `small`, `medium`, or `large` |
| `ergane.session.confirmClose` | `true` | Ask before closing a session that is working |

Other settings are in `~/ergane/settings.json`, shared with the desktop app. See [Settings](https://ergane.work/docs/en/settings.md).
