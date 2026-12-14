# Proposal

## Why

Models do not count characters. A `persona-description` answer is almost always longer than 500 characters, so the sanitizer cut it at character 500, usually inside a word.

## What Changes

- **Prompt**: the `persona-description` and `skill-description` instructions ask for a number of sentences and words, which models follow, plus a character ceiling with a margin below the limit.
- **One retry with feedback**: when the flattened answer of a `persona-description` or `skill-description` job is over the limit, the host sends one more `Complete` call with the previous answer and its exact length and asks for at most 90 % of the limit. The retry gets only what is left of the job deadline and is skipped when less than 10 seconds are left. A failed or empty retry keeps the first answer.
- **Boundary cut**: an answer that is still too long is cut after the last sentence end in the second half of the limit (an earlier one, such as `e.g. `, would drop most of the text), else at the last word with `…` appended, the `…` counted inside the limit. Never inside a word.
- The job stays tool-less and makes at most two calls. Task titles and continuation summaries keep their rules.

## Out of Scope

- A retry for task titles: they already tolerate the cut at a word with `…`.
