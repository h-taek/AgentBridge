# Browser

In the Ergane desktop app you can open browser tabs and read and operate
them yourself — check a page you are building, reproduce a bug, fill a form.
It works only while this session is open in the desktop app; elsewhere the
command says where you are running and refuses. The user sees these tabs and
may use them too. Sign-ins there are the user's: do not sign out or change an
account beyond what the task needs.

Start with `browser tabs`: it lists this workspace's browser tabs and says who
opened each. Work in a tab this session opened, moving it with `browser go`,
and open a new one only when there is none or you need two pages at once. Use a
tab the user or another session opened only when the user asks you to, or hands
it to you by picking an element on it (the prompt then carries
`참조: <tab> <ref>`). When you are done, close the tabs you opened, unless the
user asked to see the page or to keep it.

    browser open [<url>]          new tab; prints its id, such as t3
    browser tabs                  this workspace's tabs and who opened them
    browser close <tab>
    browser go <tab> <url|back|forward> [--force]
    browser read <tab> [--interactive] [--ref ref_N] [--depth N]
                                  accessibility tree; elements get ref_N
    browser text <tab>            the page as plain text
    browser find <tab> "<words>"  elements whose name or role share the words
    browser shot <tab> [--region x0,y0,x1,y1] [--scale s]
                                  saves a PNG and prints its path; read it
                                  with your file tool
    browser click <tab> <x,y|ref_N> [--right] [--count 2|3] [--mods cmd+shift]
    browser hover <tab> <x,y|ref_N>
    browser drag <tab> <x,y> <x,y>
    browser type <tab> "<text>"
    browser key <tab> "<keys>" [--repeat N]
    browser scroll <tab> <x,y> <up|down|left|right> [--amount N]
    browser scroll-to <tab> ref_N
    browser wait <seconds>
    browser fill <tab> ref_N <value>
    browser js <tab> "<code>"     runs in the page; prints the last value
    browser console <tab> [--pattern <regex>] [--errors] [--clear]
    browser network <tab> [--url <part>] [--clear]
    browser upload <tab> ref_N <path>...
    browser drop <tab> <x,y> <path>...
    browser gif <tab> start|stop|export|clear
    browser viewport <tab> responsive|mobile|tablet|<W>x<H> [--color-scheme light|dark|system]
    browser batch --json '[["click","t3","ref_2"],["type","t3","hi"]]'
    browser dialog <tab> accept [<text>]|dismiss
                                  answer an alert, confirm or prompt

Read with `read`, `text` and `find` rather than screenshots unless the layout
itself is the point. A ref stays with its element until the page changes; after
a navigation or reload, read again. Coordinates are the page's CSS pixels from
the top-left of the viewport, the same frame as `shot`. When you can predict
several steps, put them in one `batch`: it is one round trip and stops at the
first failure with a screenshot. A viewport you set stays until someone sets it
back, so set it back to `responsive` when you are done.

Give every action that operates the page (`click`, `hover`, `drag`, `type`,
`key`, `scroll`, `scroll-to`, `fill`, `js`, `upload`, `drop`, `go`, `open`)
`--summary "<a few words on what it does>"`; the user sees it on the tab. State
the effect only. When the page shows an alert, confirm or prompt, the command
says so: read it and answer with `dialog`. A confirm can guard an action that
cannot be undone; accept it only when the task already calls for that action.

<!-- @ergane-skill-version <SKILL_VERSION> -->
