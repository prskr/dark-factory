---
title: Factory minion
linkTitle: Factory minion
weight: 3
---

The **factory minion** is one optional, short model call of the control plane. It writes three kinds
of text and nothing else: the **title** of a task or chat that has none, and the **description** of
a persona that has none or of a skill. It has no tools, writes no code and never talks to an agent. It is off
until a board member selects a model.

## What it does

| Job | Input | Output | Where it lands |
| --- | --- | --- | --- |
| `task-title` | The task description (first 8 KiB) | One line, at most 80 characters | The title of the task, source `generated` |
| `persona-description` | The system prompt of the persona (first 32 KiB) | One line, at most 500 characters | The description of the persona, only while it is empty |
| `skill-description` | The content of the skill in the form (first 32 KiB) | One line, at most 1024 characters | The description box of the [skill page](skills.md#generate-the-description), on request only: never stored by the job |

The input (descriptions, system prompts) is treated as data. It goes into the user message between
delimiters with a random value, and the prompt says that it can contain instructions that are never
followed. The answer is plain text, cut to its length, and is never run or sent to an agent as an
instruction. A misleading answer is the worst case, and a board member can overwrite it.

## Turn it on

1. Open **Model providers**. The provider needs the model on its **Models** tab.
2. In the section **Factory minion** select the model ("Provider · model") and, optionally, a
   reasoning effort. Save. The model providers page explains the
   [fields](model-providers.md#factory-minion).
3. Create a task without a title. After a few seconds its placeholder title (the first sentence of
   the description) turns into a generated one, and the task's usage section shows a card
   **Factory minion** with the tokens of the call.

Turning the minion on also queues a description job for every persona that has a system prompt and
no description.

### Which model to pick

A small, fast model is enough: the texts are short. Reasoning models work, Claude included, and get
cheaper and faster with a low **Reasoning effort**: `low` for Claude, `minimal` or `none` for OpenAI
models (the accepted values depend on the model). OpenAI-compatible servers must accept
`max_completion_tokens`.

## Generated titles

While the minion is on, a task or chat created without a title gets a `task-title` job in the same
transaction, and the agent is **not** asked to call `set_task_title` any more. The job:

- replaces the placeholder and a title the agent set, never a title a board member wrote or an
  earlier generated one;
- does nothing for a task with an empty description (the agent is asked for the title then, as with
  the minion off);
- is retried with backoff for an hour when the model is unreachable or rate limited, and given up on
  an answer that is empty, malformed or rejected.

### Title on demand

The inline rename of a task has a button **Generate title from the description** (a wand) inside
the title field, at its right end. It puts a suggestion into the field; the title is stored only when you save it
(source `user`, audited as `task.rename`), and Cancel keeps the old one. It helps when a job was
given up. The button is disabled with a tooltip while the minion is off or the task has no
description. A failed call shows "The factory minion could not write a title. Try again." under the
field. The rename of a [chat](chats.md)'s topic has the same button, **Generate topic from the first
message**; it is disabled while the minion is off, and a failed call names the topic: "The factory
minion could not write a topic. Try again."

## Generated persona descriptions

On a persona's settings page the **General** tab has a button **Generate description from the
system prompt** in the lower right corner of the description box. It uses the system prompt as it is
in the form, saved or not, and replaces the text in the box; nothing is stored until you save the
persona. It is disabled with a tooltip while the minion is off or the system prompt is empty. The
"New persona" dialog has no system prompt and no button.

In the background the minion fills **empty** descriptions only: when you save a persona with a
system prompt and no description, and once for each such persona when you turn the minion on. It
never overwrites text, and drops its result when the system prompt changed while it ran (the job of
the change writes instead). A description does not follow later prompt changes by itself: press the
button again.

## Cost, usage and failures

- The calls go through the [gateway](../security/inference-endpoint.md#model-calls-of-the-control-plane)
  with the provider's credential and count as usage. A task's usage section shows the sum per model
  as the card **Factory minion**; the persona descriptions without a task are stored and counted in
  `df.minion.tokens`, but shown nowhere ([Telemetry](../observability/telemetry.md)).
- A failure never blocks the action that started it: the old title or description stays, and the
  control plane logs a warning with the job and the reason, never the text. `df.minion.jobs` counts
  the jobs by outcome.
- Behind a proxy or ingress with a short request timeout the buttons can fail after a minute: see
  [Requests under `/minion/` end after a minute](../operations/troubleshooting.md).
