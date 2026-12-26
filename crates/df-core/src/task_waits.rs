//! Dependencies that can never be satisfied (change `subtask-closing-and-deadlocks`, design D1):
//! the pure rule [`unsatisfiable`] checks one unsatisfied dependency target of a new task. A
//! target is refused when it is a chat, the new task's parent task or a task above it, or when
//! it waits, directly or through other tasks, for the parent task or a task above it.

use std::collections::{HashSet, VecDeque};
use std::fmt;

use crate::ids::TaskId;

/// Why a dependency of a new task can never be satisfied (`task-dependencies`, "Dependencies
/// that can never be satisfied"; design D2 names the problems of `DbError::InvalidDependency`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DependencyProblem {
    /// The target task does not exist in the project. Raised by the caller, not by
    /// [`unsatisfiable`].
    Unknown,
    /// The target is named twice in the dependency list. Raised by the caller, not by
    /// [`unsatisfiable`].
    Twice,
    /// The target is a chat, which never completes and can't be marked done.
    Chat,
    /// The target is the new task's parent task (scenario "Dependency on the parent").
    OwnTask,
    /// The target is a task above the new task's parent task (scenario "Dependency on a task
    /// above the parent").
    Above,
    /// The target waits, directly or through other tasks, for the parent task or a task above it
    /// (scenario "Dependency on a sibling that waits for the parent").
    WaitsForCaller,
}

impl fmt::Display for DependencyProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unknown => "it is not a task of this project",
            Self::Twice => "it is listed twice",
            Self::Chat => "a chat never completes",
            Self::OwnTask => "it is the parent task of the new task",
            Self::Above => "it is a task above the parent task of the new task",
            Self::WaitsForCaller => "it waits for the parent task or a task above it",
        })
    }
}

/// Checks one unsatisfied dependency target of a new task (design D1).
///
/// `target` is the dependency target and `target_is_chat` whether it is a chat. `above` lists the
/// new task's parent task and the tasks above it, parent first; it is empty when the new task has
/// no parent. `waits` holds the wait edges of the project as pairs `(waiter, waited_for)`: a task
/// in `awaiting_dependencies` waits for the targets of its unsatisfied dependencies, and a task
/// waits for each of its subtasks that is not `in_review`, `completed`, `failed` or `cancelled`.
///
/// Returns the problem the dependency has, or `None` when it is allowed. A dependency that is
/// already satisfied is not checked here: the caller runs the rule only for unsatisfied ones.
pub fn unsatisfiable(
    target: TaskId,
    target_is_chat: bool,
    above: &[TaskId],
    waits: &[(TaskId, TaskId)],
) -> Option<DependencyProblem> {
    if target_is_chat {
        return Some(DependencyProblem::Chat);
    }
    let Some((&parent, ancestors)) = above.split_first() else {
        // Without a parent nothing waits for the new task.
        return None;
    };
    if target == parent {
        return Some(DependencyProblem::OwnTask);
    }
    if ancestors.contains(&target) {
        return Some(DependencyProblem::Above);
    }
    // Breadth-first from the target over the wait edges, each task once, so a cycle that exists
    // already ends the search. Meeting the parent or a task above it means both would wait
    // forever.
    let mut visited = HashSet::from([target]);
    let mut queue = VecDeque::from([target]);
    while let Some(waiter) = queue.pop_front() {
        for &(from, to) in waits {
            if from == waiter && visited.insert(to) {
                if to == parent || ancestors.contains(&to) {
                    return Some(DependencyProblem::WaitsForCaller);
                }
                queue.push_back(to);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::too_many_lines,
        reason = "the scenario tables list every case of the rule"
    )]

    use super::*;

    /// One case of the refusal table: scenario, target, chat flag, the tasks above the new
    /// task's parent, the wait edges and the expected problem.
    type RefusedCase = (
        &'static str,
        TaskId,
        bool,
        Vec<TaskId>,
        Vec<(TaskId, TaskId)>,
        DependencyProblem,
    );

    /// One case of the allowed table: scenario, target, chat flag, the tasks above the new
    /// task's parent and the wait edges.
    type AllowedCase = (
        &'static str,
        TaskId,
        bool,
        Vec<TaskId>,
        Vec<(TaskId, TaskId)>,
    );

    fn id() -> TaskId {
        TaskId::new()
    }

    // Every refused case of the rule, named by its spec scenario (`task-dependencies`,
    // "Dependencies that can never be satisfied" and "Waiting for another task"; design D1).
    #[test]
    fn an_unsatisfiable_dependency_target_is_refused_with_its_problem() {
        let (parent, grandparent, top) = (id(), id(), id());
        let (sibling, above_sibling) = (id(), id());
        let chat = id();
        let (target, middle) = (id(), id());
        let (subtask_target, subtask) = (id(), id());
        let (a, b) = (id(), id());
        let cases: Vec<RefusedCase> = vec![
            (
                "Dependency on the parent",
                parent,
                false,
                vec![parent],
                vec![],
                DependencyProblem::OwnTask,
            ),
            (
                "Dependency on a task above the parent",
                grandparent,
                false,
                vec![parent, grandparent],
                vec![],
                DependencyProblem::Above,
            ),
            (
                "Dependency on a task above the parent, every task above counts",
                top,
                false,
                vec![parent, grandparent, top],
                vec![],
                DependencyProblem::Above,
            ),
            (
                "Dependency on a sibling that waits for the parent",
                sibling,
                false,
                vec![parent],
                vec![(sibling, parent)],
                DependencyProblem::WaitsForCaller,
            ),
            (
                "Dependency on a sibling that waits for a task above the parent",
                above_sibling,
                false,
                vec![parent, grandparent],
                vec![(above_sibling, grandparent)],
                DependencyProblem::WaitsForCaller,
            ),
            (
                "Dependency on a chat",
                chat,
                true,
                vec![],
                vec![],
                DependencyProblem::Chat,
            ),
            (
                "Dependency on a chat that is the parent task",
                chat,
                true,
                vec![chat],
                vec![],
                DependencyProblem::Chat,
            ),
            (
                "Through a dependency chain",
                target,
                false,
                vec![parent],
                vec![(target, middle), (middle, parent)],
                DependencyProblem::WaitsForCaller,
            ),
            (
                "Through an unfinished subtask",
                subtask_target,
                false,
                vec![parent],
                vec![(subtask_target, subtask), (subtask, parent)],
                DependencyProblem::WaitsForCaller,
            ),
            (
                "an existing cycle that reaches the parent",
                a,
                false,
                vec![parent],
                vec![(a, b), (b, a), (b, parent)],
                DependencyProblem::WaitsForCaller,
            ),
            (
                "a task without a parent, a chat target",
                id(),
                true,
                vec![],
                vec![],
                DependencyProblem::Chat,
            ),
        ];
        for (scenario, target, is_chat, above, waits, problem) in cases {
            assert_eq!(
                unsatisfiable(target, is_chat, &above, &waits),
                Some(problem),
                "{scenario}"
            );
        }
    }

    // Every allowed case of the rule, named by its spec scenario or its case.
    #[test]
    fn a_satisfiable_dependency_target_is_allowed() {
        let (grandparent, parent, sibling) = (id(), id(), id());
        let (target, other) = (id(), id());
        let (a, b, root) = (id(), id(), id());
        let cases: Vec<AllowedCase> = vec![
            // The grandparent waits for its unfinished subtasks, parent and sibling; the sibling
            // waits for no other task (scenario "Independent sibling").
            (
                "Independent sibling",
                sibling,
                false,
                vec![parent, grandparent],
                vec![(grandparent, parent), (grandparent, sibling)],
            ),
            (
                "a target that waits for an unrelated task",
                target,
                false,
                vec![parent],
                vec![(target, other)],
            ),
            // A and B wait for each other already: the search visits each task once and ends.
            (
                "an existing cycle ends the search",
                a,
                false,
                vec![root],
                vec![(a, b), (b, a)],
            ),
            // Without a parent nothing waits for the new task, whatever the target waits for.
            (
                "a task without a parent",
                target,
                false,
                vec![],
                vec![(target, other)],
            ),
        ];
        for (scenario, target, is_chat, above, waits) in cases {
            assert_eq!(
                unsatisfiable(target, is_chat, &above, &waits),
                None,
                "{scenario}"
            );
        }
    }
}
