# SSH remote

Connect over SSH to Ergane on another computer and work with its projects.

## Requirements

- Both computers have the same version of the Ergane desktop app.
- On the remote computer, enable SSH access. On macOS, turn on **System Settings > General > Sharing > Remote Login**.
- The account you use for SSH is logged in to the remote desktop. A display is not required.

## Connect

1. Select **+** next to **Projects** in the left panel and choose **Open on SSH host**.
2. Choose a host. The list comes from `~/.ssh/config`. Select **Add host** to add a new one.
3. Choose a folder to open.

Remote projects appear in the left panel with a monitor icon.

## Where things run

| Item | Runs on |
|---|---|
| Sessions, terminals, files, Git | The remote computer |
| Context, memory, usage | The remote computer |
| Browser tabs | This computer. `localhost` goes to the remote computer |

## If the connection drops

Ergane reconnects automatically. Remote sessions keep running in the meantime.

## Close a remote session tab

When you close a remote session's tab, choose **Close view only** to leave it running on the remote computer or **End session** to stop it.

## Manage hosts

Disconnect or remove hosts in **Settings > Remote hosts**. Sessions and history on the remote computer are not deleted.
