# Files and editor

View and edit the files in your project. Available in the desktop app.

## Files panel

Select **Files** in the right panel. Select a file to open it in an editor tab.

Right-click to create files and folders, rename, copy paths, or delete. Deleted files go to the Trash. Drag files from Finder or File Explorer to the **Files** panel to copy them into the project. Drag a file to another folder in the panel to move it.

## Sections and outside folders

You can group files and folders into sections, and show folders from outside the project. This changes only the display. Files on disk stay where they are.

```
Add a Docs section to the file panel with docs and README.
```

To change it yourself, select **Edit project** at the bottom of the panel.

| Menu item | Action |
|---|---|
| Add folder to project | Show a folder from outside the project |
| Open project layout file | Edit `layout.json`, which holds the sections and folders |

`layout.json` looks like this. Use relative paths for items inside the project and absolute paths for items outside it.

```json
{
  "folders": ["/Users/me/dev/shared"],
  "sections": [{ "name": "Docs", "items": ["docs", "README.md"] }]
}
```

## Editor

An editor with syntax highlighting and in-file search. Changes save automatically one second after you stop typing.

If an agent changes the same file before your changes are saved, autosave stops and you choose what to do.

| Choice | Result |
|---|---|
| Compare | See the differences |
| Use disk version | Use the agent's changes |
| Keep mine | Save your version |

> note: Language servers and debuggers are not supported.

## Supported files

| Kind | Formats and features |
|---|---|
| Markdown | Switch between preview and source |
| CSV, TSV, JSONL, NDJSON | Switch between table and source, edit cells |
| Images | JPG, PNG, GIF, WebP, AVIF, SVG, BMP, ICO |
| Video and audio | MP4, WebM, MP3, WAV, OGG |
| PDF | View only |
| Jupyter notebooks | Edit and run cells. Requires `ipykernel` in your Python environment |
