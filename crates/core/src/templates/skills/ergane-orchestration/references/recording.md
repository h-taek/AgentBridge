# Recording how a model did

After reviewing a sub, ask whether its result says something about the model
and effort it ran on — not about your prompt, the environment, or the harness
(a turn that ended early, a report that did not land). Record a case only
when one of these holds:

- you ran the same work on another model or effort and can compare them
- the same model and effort showed the same tendency a second time
- the user judged the sub's result in words about the model

One result on its own is not an evaluation. Judge from the diff and the test
results, not from the sub's report.

Every evaluation goes into one memory: `--scope global --type feedback
--name sub-evaluation`. Its body has one section per harness and model, and
each section is a one-paragraph conclusion followed by its cases. A case
carries the date, the effort, the kind of work (implement, review, research,
...), and what the diff and tests showed. The description is the conclusion so
far, in one line: which work each model and effort suit, and which they do not.

- The first time, `memory add`.
- After that, `memory read sub-evaluation`, then `memory update` it with the
  whole body — `--body` replaces everything, so pass what you read with the
  new case added.
- Keep the body within 20,000 characters: keep each model's recent cases and
  fold the older ones into that section's conclusion.
- Remove the section of a model `agent models` no longer lists — but only
  for a harness whose list that lookup actually returned. Leave the sections
  of a harness whose lookup failed, and of one left out with `--harness`.

How to run the memory commands is in `references/memory.md` of the `ergane-cli`
skill.

<!-- @ergane-skill-version <SKILL_VERSION> -->
