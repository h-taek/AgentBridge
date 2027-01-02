# Monitor

    monitor set <key> --json '<item>'
                                  put or replace an item on this workspace's
                                  monitor tab (desktop app)
    monitor watch <key> --every <seconds> --cmd '<command>'
                                  keep an item updated: the command prints the
                                  item JSON, and Ergane runs it again every
                                  <seconds> while the monitor tab is open
    monitor remove <key>          take an item off
    monitor list                  the items now on it

<!-- if windows -->
The command runs in Windows PowerShell.

<!-- end -->
Use the monitor when the user wants to watch something change while you work
— a download, a long job, a remote server's load — or when a chart would make
your answer clearer. `<key>` is lowercase letters, digits and hyphens, up to
40; the same key replaces the item. `<item>` is JSON with `kind` and `title`:

    progress  "value", "max", optional "label", "color"
    text      "text"
    donut     "slices": [{"label", "value", optional "color"}]
    line      "series": [{"label", "points": [[x, y]], optional "color"}], optional "xLabel", "yLabel"
    bar       "bars": [{"label", "value", optional "color"}], optional "unit"

A color is `#rgb` or `#rrggbb`. Change an item once by running `monitor set`
again with the same key. For a value that keeps changing, use `monitor watch`
with a command that prints the item JSON — never start your own loop or
background process for it: Ergane stops a watch when the tab or the app
closes, and nothing stops a loop you start. Remove an item when it is no longer
useful.

<!-- @ergane-skill-version <SKILL_VERSION> -->
