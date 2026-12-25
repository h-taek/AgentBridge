# Saving, changing and deleting memories

If your Ergane instructions say you are a subagent, do not use this
file — a subagent does not save memories.

Save to Ergane memory with `memory add`, `memory update` and
`memory delete`. They take effect at once; there is no approval step.

    memory add --scope global|project --type <t> \
        --name "..." --description "..." --body "..."
    memory update <name> [--type] [--name] [--description] [--body]
    memory delete <name>

## Where a memory goes

- global: what holds across projects — who the user is and how they work
- project: what holds only for this repository

## One memory

A memory holds one fact. It has:

- name: a short kebab-case name of at most 60 characters. It is the memory's
  id.
- description: one line of at most 150 characters. The index shows it,
  and it decides later whether the memory gets opened, so say when it is needed.
- type: one of the four below.
- body: the fact. For feedback and project, follow it with a `**Why:**` line
  and a `**How to apply:**` line. Link related memories with `[[name]]`; a name
  that does not exist yet is fine.

## Types

- user: who the user is — role, expertise, preferences
- feedback: guidance the user has given on how to work — both corrections and
  approaches they confirmed. Include why.
- project: ongoing work, goals or constraints that the code and git history do
  not show. Turn relative dates into absolute ones.
- reference: where things are outside — URLs, dashboards, tickets

## Saving, changing, deleting

- Before saving, look in the index for a memory that already covers it. If one
  does, change it with `memory update`; otherwise use `memory add`.
- Delete a memory that turned out wrong or no longer holds, with
  `memory delete`.
- Do not save what the repository already records (code structure, past fixes,
  git history, CLAUDE.md, AGENTS.md, GEMINI.md) or what matters only to this
  conversation. If asked to remember one of those, ask what was not obvious
  about it and save that.
- Do not save what a connector or MCP server returned; save only where it is
  (a URL, a ticket id). When the user decides or confirms something about it,
  save that decision, with only as much of the rest as it needs to make sense.
  A request to save it is not by itself such a decision.

<!-- @ergane-skill-version <SKILL_VERSION> -->
