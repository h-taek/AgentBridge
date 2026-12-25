# Code graph

Ergane keeps an index of this project's code: files, functions, and what calls
or imports what. Use it when the answer is a relationship you would otherwise
piece together from many searches:

- before adding a feature or changing something large, to see what the area is
  connected to
- to follow a call through several files
- to see what a change would affect, and which tests cover it

Do not use it when you already know the name or the file, when the change stays
in one place, or for text that is not code structure (strings, config, docs).
Your own search is cheaper there.

    graph query <word>            files and symbols whose name contains the word
    graph node <target>           where it is and what it is directly tied to
    graph callers <target>        what calls it
    graph callees <target>        what it calls
    graph impact <target> [--depth N]
                                  what a change to it reaches, step by step
    graph explore <target> <target> ...
                                  where they are and the calls that join them
    graph files [<folder>]        indexed files
    graph affected <file> ...     tests that depend on these files

`<target>` is a file path, a symbol name, or `<file path>:<symbol name>`. When a
name has several definitions the command lists them; run it again with the one
you mean. `--limit N` changes how many lines come back (100).

Answers give places and relationships, not code: read the few files that matter.
`(추정)` marks a link guessed from the name alone, so check it in the source
before you rely on it. Uncommitted edits are included. If the command says the
index is still being built or the graph is turned off, go on with your own
search.

<!-- @ergane-skill-version <SKILL_VERSION> -->
