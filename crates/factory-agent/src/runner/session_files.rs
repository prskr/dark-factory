//! The harness session files of a run with a read-only workspace: validating the declared
//! directories, restoring the stored state before the harness starts and packing the files when
//! the run ends (`read-only-workspace-emptydir` design D3, D4, D5).

use df_proto::agent::v1::SessionState;
use df_proto::transcript::v1::{Notice, NoticeLevel};

use super::{Collected, RunContext, TurnLoopOutcome, emit_notice};
use crate::harness::acp_harness;
use crate::session_state::{
    NOTICE_RESTORE_FAILED, NOTICE_SKIPPED, Packed, check_session_state_dir, pack, restore,
};

/// The directories below `HOME` that hold the harness session; empty: nothing to restore or pack.
fn declared_dirs(ctx: &RunContext) -> &[String] {
    acp_harness(&ctx.assign).map_or(&[], |acp| acp.session_state_dirs.as_slice())
}

/// Checks the declared directories and restores the stored state into the fresh `HOME`. Returns
/// whether the restore failed: then `session/load` must be skipped and a new session starts with
/// the summary. The error is the failure detail of the run (an invalid directory).
pub(super) async fn restore_state(
    ctx: &RunContext,
    collected: &mut Collected,
) -> Result<bool, String> {
    let dirs = declared_dirs(ctx);
    for dir in dirs {
        check_session_state_dir(dir).map_err(|error| error.to_string())?;
    }
    let state = ctx
        .assign
        .continuation
        .as_ref()
        .map(|continuation| continuation.session_state.clone())
        .filter(|state| !state.is_empty());
    let Some(state) = state.filter(|_| !dirs.is_empty()) else {
        return Ok(false);
    };
    let (home, dirs) = (ctx.home_dir.clone(), dirs.to_vec());
    let restored = tokio::task::spawn_blocking(move || {
        // `HOME` of a fresh volume does not exist before the harness files are written.
        std::fs::create_dir_all(&home)?;
        restore(&home, &dirs, &state)
    })
    .await
    .map_err(|error| error.to_string())
    .and_then(|result| result.map_err(|error| format!("{error:#}")));
    let Err(reason) = restored else {
        return Ok(false);
    };
    tracing::warn!(reason, "the session state could not be restored");
    let notice = Notice {
        level: NoticeLevel::Warning as i32,
        code: NOTICE_RESTORE_FAILED.to_string(),
        message: format!("The session of the previous run could not be restored: {reason}"),
    };
    collected.notices.push(notice.clone());
    emit_notice(&ctx.outbound_tx, notice).await;
    Ok(true)
}

/// Packs the session files after the harness has stopped. `None` (unset) unless the harness
/// declared directories and at least one turn started in this run: the control plane keeps its
/// stored state then. Otherwise the state is set, with an empty archive when packing produced
/// nothing usable.
pub(super) async fn pack_state(
    ctx: &RunContext,
    collected: &mut Collected,
    loop_outcome: &TurnLoopOutcome,
) -> Option<SessionState> {
    let dirs = declared_dirs(ctx);
    if dirs.is_empty() || !loop_outcome.started_a_turn {
        return None;
    }
    let (home, dirs) = (ctx.home_dir.clone(), dirs.to_vec());
    let joined = tokio::task::spawn_blocking(move || pack(&home, &dirs)).await;
    let (state, notices) = session_state_of(joined);
    for notice in notices {
        collected.notices.push(notice.clone());
        emit_notice(&ctx.outbound_tx, notice).await;
    }
    Some(state)
}

/// The report field and notices for the result of the packing task. A packing task that panicked
/// produced nothing usable: the field is set with an empty archive, as for every failed packing
/// (design D5), and a notice says why.
pub(super) fn session_state_of(
    joined: Result<Packed, tokio::task::JoinError>,
) -> (SessionState, Vec<Notice>) {
    match joined {
        Ok(packed) => (
            SessionState {
                archive: packed.archive.into(),
            },
            packed.notices,
        ),
        Err(error) => {
            tracing::error!(%error, "packing the session files failed");
            let notice = Notice {
                level: NoticeLevel::Warning as i32,
                code: NOTICE_SKIPPED.to_string(),
                message: format!("The session files could not be packed: {error}"),
            };
            (SessionState::default(), vec![notice])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_packing_task_that_panics_reports_an_empty_archive_and_says_so() {
        let joined = tokio::task::spawn_blocking(|| -> Packed { panic!("boom") }).await;

        let (state, notices) = session_state_of(joined);

        assert!(state.archive.is_empty());
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].code, NOTICE_SKIPPED);
    }

    #[tokio::test]
    async fn a_packed_archive_is_reported_even_when_it_is_empty() {
        let joined = tokio::task::spawn_blocking(Packed::default).await;

        let (state, notices) = session_state_of(joined);

        assert!(state.archive.is_empty());
        assert!(notices.is_empty());
    }
}
