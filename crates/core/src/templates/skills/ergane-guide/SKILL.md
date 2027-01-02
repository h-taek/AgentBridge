---
name: ergane-guide
description: >-
  Use when the user asks how the Ergane app works, what it can do or how to
  set it up ("Ergane에서 이거 어떻게 해", "how do I do this in Ergane"), or asks
  you to change the project layout in the file panel ("섹션 만들어", "이 폴더
  작업 공간에 넣어", "파일 패널 정리해"). Not for Ergane command usage — that
  is in the ergane-cli skill.
---

# Ergane guide

## Using the app

Answer from the docs, not from memory.

1. Find the page in `https://ergane.work/llms.txt`.
2. Fetch that page's `.md` and read it.
3. If you cannot reach it, or no page covers the question, say so. Do not fill
   the gap with a guess.

## Project layout

<!-- if windows -->
`layout.json` in the folder named by the environment variable `ERGANE_WS_DIR`
decides what the desktop app's file panel shows and how it is grouped. Write
its paths with `/` (`C:/Users/me/other-project`). It changes the display only.
Do not create folders, files or symbolic links in the project folder for it,
and do not move the real files.
<!-- if not windows -->
`$ERGANE_WS_DIR/layout.json` decides what the desktop app's file panel shows
and how it is grouped. It changes the display only. Do not create folders,
files or symbolic links in the project folder for it, and do not move the real
files.
<!-- end -->

    {
      "folders": ["/Users/me/Developer/other-project"],
      "sections": [
        { "name": "Docs", "items": ["docs", "HANDOFF.md", "/Users/me/Developer/other-project/docs"] }
      ]
    }

- `folders`: absolute paths of outside folders to show as well. The project
  folder is always shown; do not list it.
- `sections`: shown in the order written. `name` is the section's name and
  `items` are files or folders.
- Paths in `items`: relative to the project folder for what is inside it,
  absolute for what is outside.
- An item in a section leaves its usual place and shows only in the section. An
  item listed in several sections shows only in the first.
- An item that is not on disk is not shown.

To change it:

1. Read the file first if it exists; create it if it does not.
2. Change only what was asked. Keep the other entries and their order.
3. Check that each path you add exists.
4. Check that the result is valid JSON. The app reads the file again as soon as
   it is saved. If the form is wrong, the app reports it and keeps the last
   layout.

<!-- @ergane-skill-version <SKILL_VERSION> -->
