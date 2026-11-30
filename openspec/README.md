# OpenSpec

Specs and change proposals for Dark Factory.

| Path | Content |
|---|---|
| `specs/<capability>/spec.md` | What is built: one spec per capability (requirements and scenarios). The source of truth for current behaviour. |
| `changes/<name>/` | In-flight changes: proposal, design, delta specs, tasks. |
| `changes/archive/<date>-<name>/` | Applied changes; their delta specs are merged into `specs/`. |
| `config.yaml` | Rules for writing artifacts and per-operation guidance (apply, archive). |

Planned work that has no change yet is in the backlog (skill `backlog`). Workflow: skills `openspec-propose`, `openspec-apply-change`, `openspec-archive-change`; `openspec validate --all --strict` runs in the pre-commit hook.
