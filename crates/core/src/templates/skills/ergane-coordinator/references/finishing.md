# Accepting, merging and stopping

## Accepting a change

A change is merged only after the user accepts it.

1. Say what works now and offer to run it. When they want to see it, have the
   thread run it from its worktree. Show one result at a time when they would
   share a port or a data folder, and have the thread stop it afterwards.
2. What the user wants changed goes back to the thread, word for word.
3. Once they accept: if the project folder has new commits since the thread
   branched, have the thread merge that branch into its own, run its tests
   again and commit. If that changed what the user looked at, show it again
   and wait until they accept it again.
4. Look at `git status` in the project folder. If a file the thread changed
   has uncommitted edits there, stop and ask the user what to do with those
   edits: merged on top, they would clash or end up in your commit.
5. Run `agent merge`. If it stops waiting with exit code 4, find out with
   `git status` whether the changes arrived before you run it again. If it
   does not apply, send the files that clashed to the thread and go back to
   step 3. If the thread changed no file, there is nothing to merge or commit.
6. Commit the files `agent merge` listed, and only those, by the project's
   commit rules. Write the documents git does not track from the thread's
   report. Pushing and publishing wait for the user to ask.

In a project without git there is no worktree, so the change is already in the
project folder: do steps 1 and 2, and skip the rest.

## When a thread is over

It is over when nobody owes it a next step, not when something was handed
over. If in doubt, keep it open.

| Result | Over when |
| --- | --- |
| an answer, or an action such as sending something | it is delivered or done, unless the user is expected to reply |
| a document, another file or a review | the user says it is good |
| a change | it is merged and committed (without git: the user accepted it), or the user drops it |

- When a later message shows that it is over, end it in that turn.
- End it with `agent stop`: its conversation stays, and `agent send` reopens it
  when the user comes back to that result.
- Once a thread with a worktree is stopped and its change is merged and
  committed, delete the worktree and then its branch. Otherwise the branch
  stays in the git graph as a side branch that repeats what you committed. In
  the project folder:

      git worktree list
      git worktree remove <the path that ends in /trees/<name>>
      git branch -D ergane/<name>

  If git refuses to remove the worktree because it holds changes, do not force
  it: look at what was left out, and merge it or ask the user. For an
  orchestrator, do the same for the subs it left. Delete a change that the user
  dropped only when they say so.
- `agent send` to such a thread creates the worktree again from the project's
  current commit and tells the thread so. If you kept the worktree, tell the
  thread in that message to merge the project's current branch into its own
  before it edits anything, and to take out any earlier change the user
  dropped.
- `agent close` deletes the conversation, the worktree and its branch, and for
  an orchestrator its subs as well. Use it only when the user asks you to
  delete threads. Name the ones that will go first, and say which of them hold
  work that was not merged. Never use `agent close --round` here: it deletes
  every thread but one.
- Threads belong to this session. Deleting it deletes them, and a new session
  does not see them. If the user wants a fresh start, suggest clearing this
  session's context instead.

<!-- @ergane-skill-version <SKILL_VERSION> -->
