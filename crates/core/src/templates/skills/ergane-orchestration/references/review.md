# Review

How to keep the ledger is under 'Ledger' in `SKILL.md`. Quoted section names not
in this file are in `SKILL.md`.

## Reviewers

- The implementer runs the tests and checks its own change before it reports.
  That self-check does not replace review. Review is done by a session other
  than the implementer.
- The reviewer rule: the reviewer's tier is the review tier in the 'Choosing a
  sub' role table — the nature of the diff. Among the harnesses you can use,
  choose in this order: a model from another vendor, then another model from
  the same vendor, then a new session of the same model.
- One review sub per stage. Do not skip mechanical work — review it on `light`.
  Work that takes judgment, a large diff, a risk area (money, permissions,
  migrations, concurrency, external input) and the plan review before work
  starts are reviewed at the tier in the 'Choosing a sub' role table. The
  review sub finds candidate findings; you check them and give the verdict. In
  the plan review you wrote the plan, so you count as the implementer when
  choosing the reviewer. Review the plan again only when the review changed it
  substantially.
- The unit of review is the parallel batch. When several implementation subs
  ran in parallel, put one review sub on the batch, not one per sub; when a
  single sub ran, put one on that sub. Review a batch once on the single merged
  diff, after merging and committing all of the batch.
- Only the final whole review can have multiple reviewers: one per harness the
  user uses, at the tier in
  the 'Choosing a sub' role table. It has no single implementer to go by — each
  task had its own. When one of the user's harnesses cannot be used right now
  (a usage limit, for one), reduce the number of reviewers by that many — never
  fill its place from the remaining harnesses.
- The reviewers of the final whole review do not see each other's results.
  Do not have them debate.
- Combine the findings. Group only findings that are the same, and keep a
  finding that only one reviewer made. How many reviewers found something is
  not grounds for a verdict.
- Re-check the findings yourself, against the code, however many there are.
  Do not hand the re-check to a sub: whether a finding holds turns on the
  spec's decisions, the interfaces earlier tasks fixed and the verdicts
  already given, and that context is yours. The verdict is yours too.
- Do not tell a reviewer "do not raise this". Tell reviewers to treat the
  implementer's report as unverified claims.

## Review procedure

1. Before handing off: write down the base commit. Then run `agent list`
   and close every sub whose part is over by step 12.
2. When a report arrives: sort it by its state. A DONE_WITH_CONCERNS whose
   concern is about correctness or scope is settled before review.
   NEEDS_CONTEXT: add the context and hand the work off again. BLOCKED:
   choose one of more context, a higher model, splitting the task, or
   changing the plan. Never send the same model back with nothing changed.
   Guessing words in the report ("probably", "should") are written down as
   unverified claims.
3. Merging: merge the implementation sub's result with `agent merge` and
   commit it (for a parallel batch, merge all of the batch and commit). After
   merging, run the integration tests and List B once, then run the batch
   review ('Reviewers') on that merged diff. Do not close an implementation
   sub before that review's verdict: its fixes go back to it (step 10).
4. Scope: check that every changed file is on the owned-files list, that no
   file of the handed-off scope is missing and none appeared unasked, and
   that there is no trace of a forbidden git command. A change to a file off
   the list is a finding in itself.
5. Against the spec: pull the requirements out one line at a time — from the
   spec's clauses, the plan's interfaces and tests, and the reasons for
   decisions in PROGRESS. For each, point to the diff lines that implement it
   and mark it implemented, partial or missing. Then the other way: look for
   behavior no requirement asks for, and for places the sub misread. Where
   the spec is silent, the requirement is what a reasonable person would
   expect. An item the diff alone cannot settle is marked 'cannot verify',
   and you verify it yourself.
6. Tests: read the test output in the implementer's report as the evidence (do
   not rerun List A yourself — you run the full suite once after merging).
   Look for new skips and xfails. In the diff of the test files, check the
   reason for every line where an assertion changed: a fixed expectation
   turned into 'not empty', an exact comparison into a tolerance, a waiting
   assertion into an immediate one, and the like. Check that every new
   behavior has a test that catches it, and what stands in for each deleted
   test. Where the sub judged that something 'cannot be done' or 'brings no
   gain', reproduce the grounds.
7. Quality: look for the same pattern as the one fixed, elsewhere in the
   code. Ask for the line that grounds every claim of 'safe' or 'no effect'.
   Check that it is safe when run again, when it fails halfway, and when the
   file already exists. Check that names, error handling and the use of
   existing helpers match the code around them.
8. In a risk area, give the review sub the viewpoint of an attacker and of
   someone causing an outage.
9. Verdict: every finding gets its file:line grounds and a severity. A
   defect the plan itself asked for is still important. Set the severity
   again yourself, by the real effect on users.
   - critical — not moving on to the next batch or the final review until
     fixed.
   - important — this work cannot be trusted; fixed in this batch's fix
     rounds.
   - minor — you rule whether to fix it; a finding that is not needed is not
     fixed. A minor you rule to fix goes into this batch's fix bundle when the
     batch has a critical or important finding, and otherwise into the final
     review's fix bundle. Minor findings alone never open a fix round.
   A minor you rule not to fix goes in the ledger as 'awaiting permission',
   with the finding, its file:line grounds and why you are not fixing it; then
   carry on without stopping. A verdict that rejects a reviewer's critical or
   important finding as wrong is asked of the user on the spot.
10. Fixes: bundle the findings and send them to the original implementation
    sub with `agent send` — its context is still there. An isolated sub takes
    the merged result and fixes on top of it, then commits. Only when that sub
    is gone or stopped on a usage limit, start a new sub from the committed
    merge. Each round, re-review only that fix diff, at the tier its nature
    calls for. A fix report goes to re-review only when it has the tests, the
    commands and the output. At most three rounds; findings left after round 3
    go by 'Escalating to the user' — you rule on them, or ask.
11. Final whole review: hand the reviewers — one per harness the user uses
    ('Reviewers') — the ledger's deferred findings and verdicts along with the
    work. Once you have ruled on what they find, and before sending the fix
    bundle, ask the user about every finding marked 'awaiting permission', all
    at once. Bundle what the reviewers found, the minor findings you ruled to
    fix, and whatever the user told you to fix into one sub; re-review happens
    once.
    Heavy tests (the whole suite, model or machine tests) run once, after all
    fixes are in. A fix after that reruns only the tests that failed.
12. Closing: close each sub with `agent close <name>` the moment no more
    work will go to it. Do not wait for the rest of its batch or for the end
    of the round.
    - An implementation sub: right after the batch verdict when none of the
      fixes are its own; otherwise right after its own fix diff passes
      re-review. The final whole review's fixes go to a new sub (step 11), so
      they are no reason to keep it.
    - A sub whose work you drop or hand to another sub (a stalled one, for
      one): when you decide that.
    - A review sub: once you have read its report and ruled.
    - A sub whose result is not merged, such as a mockup or research: once you
      decide to use or drop its result.

<!-- @ergane-skill-version <SKILL_VERSION> -->
