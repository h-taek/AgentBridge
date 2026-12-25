# SSH remote

Connect over SSH to Ergane on another Mac and work with its projects from your Mac.

## Requirements

- Both computers are Macs with the same version of the Ergane desktop app.
- On the remote Mac, **System Settings > General > Sharing > Remote Login** is turned on.
- The account you use for SSH is logged in to the desktop of the remote Mac. A display is not required.

## Connect

1. Select **+** next to **Projects** in the left panel and choose **Open on SSH Host**.
2. Choose a host. The list comes from `~/.ssh/config`. Select **Add Host** to add a new one.
3. Choose a folder to open.

Remote projects appear in the left panel with a monitor icon.

## Where things run

| Item | Runs on |
|---|---|
| Sessions, terminals, files, Git | The remote Mac |
| Context, memory, usage | The remote Mac |
| Browser tabs | This Mac. `localhost` goes to the remote Mac |

## If the connection drops

Ergane reconnects automatically. Remote sessions keep running in the meantime.

## Close a remote session tab

When you close a remote session's tab, choose **Close View Only** to leave it running on the remote Mac or **End Session** to stop it.

## Manage hosts

Disconnect or remove hosts in **Settings > Remote Hosts**. Sessions and history on the remote Mac are not deleted.
