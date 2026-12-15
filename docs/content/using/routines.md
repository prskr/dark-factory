---
title: Routines
weight: 7
---

A **routine** creates a task in a project on a schedule: a nightly dependency check, a weekly sweep
of stale pull requests. Each firing creates an ordinary [task](tasks.md) with the routine's persona
and prompt. Routines are managed by board members in the UI; agents have no tool for them.

Open **Routines** in the navigation rail (on a phone, the fourth entry of the bottom bar, between
Chats and Projects). The page lists the routines of all projects; the select **All projects** above
the list narrows it to one project (`/routines?project=DF`).

## Fields

| Field | Default | Meaning |
| --- | --- | --- |
| Project | the filtered project, if any | Where the task is created. It cannot change after the routine exists. |
| Persona | | Who the task is assigned to. |
| Name | | At most one routine per name in a project. The title of a created task is `<name> <local date of the firing>`, for example `Nightly deps 2026-11-03`. A name over 69 characters is cut in the title so that the date fits. |
| Prompt | | The description of every task the routine creates. |
| Schedule | | A cron expression with five fields: minute, hour, day of month, month, day of week. `0 2 * * *` is every day at 02:00. No seconds field, no `@daily` aliases. |
| Timezone | `UTC` | An IANA name such as `Europe/Berlin` or `America/New_York`. |
| Enabled | on | A disabled routine does not fire on its schedule. Run now still works. |

The form shows the next firing in the routine's timezone while you type, for example
`Wed, Nov 4, 2026, 02:00 (Europe/Berlin)`. It shows `—` and the reason while the schedule or the
timezone is invalid. A schedule that is not five fields, or a timezone that is not known, is refused
at its field, and everything you entered stays in the form. A name that the project already has is
refused at the name field.

### Daylight saving time

The schedule is evaluated in the routine's timezone, so `0 2 * * *` stays 02:00 local time across
clock changes. On the day the clocks jump forward there is no 02:00: the routine fires at the next
valid time. On the day they go back and a time occurs twice, it fires once.

## What a firing does

```mermaid
flowchart TD
    due["Routine is due<br/>(next firing reached)"] --> open{"Last task of the<br/>routine still open?"}
    open -- yes --> skip["Skip: no task,<br/>outcome 'skipped'"]
    open -- no --> create["Create the task<br/>(queued, persona, prompt)"]
    skip --> next["Next firing = first schedule<br/>time after now"]
    create --> next
```

- **Open** means any status except `in_review`, `completed`, `failed` and `cancelled`. A task that
  waits for a subtask counts as open. A task in review does not: the next firing creates a new one.
- A skipped firing creates nothing and is logged by the control plane (`routine_id`, project,
  outcome and the key of the open task).
- Each due routine fires once, also when several control plane replicas run. If several firing
  times passed while the control plane was down, the routine fires once and the next firing is the
  first schedule time after that moment: an hourly routine that was due at 02:00, 03:00 and 04:00
  during downtime creates one task when the control plane starts at 04:30, and fires next at 05:00.
- Saving a routine whose schedule or timezone changed, or that you enable, computes the next firing
  from the moment of saving. Disabling clears it.

## The list

The columns are Routine (name, persona below), Project, Schedule (expression, timezone below),
Enabled (a switch that saves on change), Next firing, Last firing and Last outcome, then the actions
**Run now**, **Edit** and **Delete**. Firing times are in the routine's timezone. On a phone every
routine is a card.

| Last outcome | Meaning |
| --- | --- |
| `created DF-41` | The last firing created task `DF-41` (a link). |
| `skipped: DF-37 still open` | The last firing was skipped because `DF-37` is open. |
| `—` | The routine never fired. |

A disabled routine shows `—` as next firing; one that never fired shows `Never` as last firing.

## Run now

**Run now** fires the routine immediately, also when it is disabled. It follows the overlap rule: if
the last task is still open, it creates nothing and the row shows `skipped: DF-37 still open`. A toast
names the result. Run now does not change the next scheduled firing.

## Delete

**Delete** asks for confirmation. The routine stops firing and is removed. Tasks it already created
stay and show `Routine · <name>` as creator in their details; the name links to the routines page
while the routine exists.

## Audit

Creating, changing and deleting a routine are audited as `routine.create`, `routine.update` and
`routine.delete`, with the values before and after. Run now is audited as `routine.run_now` with its
outcome. The switch writes `routine.update`.

## Check stale Renovate PRs with a CEO routine

A CEO persona sweeps the open Renovate pull requests of a project every night and starts a task for
each one whose checks fail.

Prerequisites:

- The CEO can read the CI result of a pull request ([CI reads](../integrations/forges/ci-reads.md))
  and start a task on an existing branch ([Existing branches](existing-branches.md)).
- A persona that coordinates, for example `CEO`, and a project whose agent branch globs include
  `renovate/**` (the default).

Steps:

1. Open **Routines**, choose **New routine**.
2. Select the project and the persona `CEO`. Name it `Renovate sweep`.
3. Set the schedule `0 2 * * *` and your timezone. The preview shows the next night.
4. Paste a prompt such as:

   ```text
   List the open pull requests from Renovate in this repository. For each one whose CI checks
   failed, create a task on its branch with create_task and ask the assigned persona to fix the
   failure. Skip pull requests that already have an open task. Report what you started.
   ```

5. Leave **Enabled** on and choose **Create routine**. Choose **Run now** once to try it: the new
   task `Renovate sweep <date>` appears in the task list with `Routine · Renovate sweep` as creator.

If a sweep is still running when the next night comes, the firing is skipped: the row shows
`skipped: DF-37 still open` and no second sweep starts. The sweep after the one that finished fires
as usual.
