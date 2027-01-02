# Tabs and split view

Open sessions, terminals, files, and browsers in tabs, and use split view to see them side by side.

## Window layout

| Area | Contents |
|---|---|
| Left panel | Menu, projects and sessions, usage |
| Project tabs | Open projects, at the top of the window |
| Center | Session, terminal, file, diff, PR, browser, mobile, and monitor tabs |
| Right panel | Files, Git, GitHub |

Press [[⌘]][[B]], [[Ctrl]][[B]] to show or hide the left panel.

## Open a project

Select **+** next to **Projects** in the left panel and choose **Open folder**, or drag a folder into the window.

A project stays in the left panel after you close its tab. If you move or rename the folder on the same disk, its sessions and context move with it.

To change the name shown in Ergane, right-click a project in the left panel and select **Rename**. The folder on disk keeps its name.

To delete a project, right-click it and select **Delete project**.

> warn: Deleting a project also deletes its sessions, context, isolated worktrees, and the conversations stored in the CLIs. This cannot be undone. Files in the project folder are not deleted.

## Split a tab

Drag a tab to the left, right, top, or bottom edge of the tab area. A gray area shows where it will go. You can also right-click a tab and select **Split right** or **Split down**.

Press [[⌘]][[\]], [[Ctrl]][[\]] to split the current tab to the right. Drag the divider to resize.

## Lock a tab group

When a group is locked, new tabs such as files and browsers open in another group. Use the lock at the right end of the tab bar to lock or unlock a group. The group where sessions open starts locked.

## New window

Right-click a tab and select **Move to new window** to open it in a separate window. When you close that window, its tabs return to the main window.

## View two projects

Press [[⌥]][[⌘]][[\]], [[Ctrl]][[Alt]][[\]] and choose a project to view side by side. Press it again to close the split.

## Terminal tabs

Press [[Ctrl]][[`]] to open a regular shell in the project folder. Terminal output is not saved to the project context.
