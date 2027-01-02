# Code graph

See how your files and functions connect, and find what a change affects.

## What the graph shows

Select **Code graph** in the left panel to open the whole graph of the current project.

| Element | Meaning |
|---|---|
| Node | One file. The more files it connects to, the larger and brighter it is |
| Edge | An import or a function call between two files |
| Dashed edge | A connection inferred from the name alone |
| Outer nodes | Files that are not connected to any other file |

Zoom in to see more file names.

## Look inside a file

Click a file node to open its local graph, where the file expands into a large circle.

- **Inside the circle:** the functions defined in the file and the calls between them. Callers are on the left, and the functions they call are on the right
- **Around the circle:** the files connected to this one, with edges to the functions involved
- **Select a function:** only what calls it and what it calls stays highlighted

## Controls

| Action | Result |
|---|---|
| Click a file node | Opens its local graph |
| Click a function node | Highlights its connections |
| Double-click a node | Opens it in the editor |
| Double-click an empty area | Returns to the whole graph |

To find a file or function by name, select the search icon at the top right.

## Ask an agent

```
What does changing legFare affect?
Which tests should I run if I change fares.ts?
Trace the calls from the booking button to checkout.
```

The agent looks up the connections with `ergane graph` commands. See [ergane command](https://ergane.work/docs/en/cli.md) for the full list.

> note: A connection marked `(추정)`, meaning inferred, may not be a real call.

## What is indexed

Ergane indexes a project when you open it and updates the index as files change. The index stays on your computer.

| Coverage | Files |
|---|---|
| Functions and calls | TypeScript, JavaScript, Python, Rust, Go, Java, Kotlin, Swift, C, C++, C#, PHP, Ruby, Scala, Dart, Lua, Objective-C, R, Solidity |
| Node only | Vue, Svelte, Astro, shell scripts, Terraform, files over 16 MiB, minified code |
| Not included | Files in `.gitignore` unless already committed to Git, hidden folders, **No folder** sessions |

## Settings

Turn off **Use code graph** in **Settings > Code graph** to stop indexing. This also disables the menu in the left panel and the agent commands.

Choose the shape and color of the nodes in **Settings > Appearance > Graph style**.

| Style | Nodes | Colored by folder |
|---|---|---|
| Mono (default) | Gray | No |
| Constellations | Hollow rings | No |
| Deep Space | Circles with a soft glow | Yes |
| Nord | Muted circles | Yes |
| Golden Lights | Gold circles with a soft glow | No |
