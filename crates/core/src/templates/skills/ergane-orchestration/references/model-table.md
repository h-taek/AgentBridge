# Filling in the model table

## The source

There is one source: the llm-stats.com leaderboard,
https://llm-stats.com/leaderboards/llm-leaderboard. Coding, reasoning and
agent are its Coding, Reasoning and Agent index; price is USD per million
tokens. Do not use its Data API — that needs a key.

The indices have no bands and no split by effort. Each one combines figures
the vendor published with third-party measurements, weighted by how much
evidence there is, so read them as an order between models.

## Looking a model up

1. Fetch the raw page with
   `curl -sL https://llm-stats.com/leaderboards/llm-leaderboard`. Do not use
   a page-reading tool (WebFetch and the like) — it summarizes what the page
   shows and loses the numbers.
2. In the raw text, turn every `\"` into `"`, then find
   `{"model_id":"<model id>"`. The raw page holds every model, including
   the ones its visible table does not show (456 on 2026-11-29).
3. That model's record ends just before the next `{"model_id":"`. Read
   values only inside that span — past it you are reading the next model's
   values.
4. `index_code` is coding, `index_reasoning` is reasoning, `index_agents`
   is agent, and `input_price` / `output_price` are the price. Do not write
   a value that is `null`.
5. If the id in the harness's list ends in an effort suffix (agy's `-high`,
   `-low` and so on), drop the suffix and search again. If there is still no
   record, look for the one that matches by name; if there is none, say so in
   the note.

## Writing it down

Write through `agent models set` — its flags and value rules are in
`references/subagents.md` of the `ergane-cli` skill. Never edit the file.

- For the model id, use the name exactly as `agent models` shows it, even
  where llm-stats spells its `model_id` differently.
- If the source does not have the model, write no scores — it stays
  `표에 없음` — and say so in the note.
- If the source lacks a price or has only one of input and output, do not
  write a price; say so in the note.
- A note is for what saves the next lookup, such as why a score or price is
  blank; once noted, do not look that model up again until the seven-day
  refresh.
- Write a tier only from the user's answer
  ('Check the model table first' in `SKILL.md`).

<!-- @ergane-skill-version <SKILL_VERSION> -->
