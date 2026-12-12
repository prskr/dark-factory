//! Commands the runtime sees again after a reconnect: an `Assign` of the run it holds, and tool
//! calls that the control plane has not answered (design D11).

use std::time::Duration;

use df_proto::agent::v1::{
    AgentMessage, Assign, ControlMessage, ToolCallRequest, agent_message, control_message,
};

use crate::connection::CommandFilter;
use crate::runtime_handler::TOOL_CALL_TIMEOUT;

fn call(call_id: &str) -> AgentMessage {
    AgentMessage {
        seq: 0,
        body: Some(agent_message::Body::ToolCallRequest(ToolCallRequest {
            call_id: call_id.into(),
            ..Default::default()
        })),
    }
}

fn assign_of(run_id: &str) -> ControlMessage {
    ControlMessage {
        ack: 0,
        body: Some(control_message::Body::Assign(Assign {
            run_id: run_id.into(),
            ..Default::default()
        })),
    }
}

#[test]
fn the_assign_of_a_run_passes_once_and_is_dropped_when_the_stream_reconnects() {
    let mut filter = CommandFilter::new();

    assert!(filter.filter_control_message(&mut assign_of("run-1")));
    // The control plane repeats the `Assign` (with its session state) on every connect.
    assert!(!filter.filter_control_message(&mut assign_of("run-1")));
    assert!(filter.filter_control_message(&mut assign_of("run-2")));
}

fn resent_ids(filter: &mut CommandFilter) -> Vec<String> {
    let mut ids: Vec<String> = filter
        .pending_requests_to_resend()
        .into_iter()
        .filter_map(|message| match message.body {
            Some(agent_message::Body::ToolCallRequest(request)) => Some(request.call_id),
            _ => None,
        })
        .collect();
    ids.sort();
    ids
}

#[tokio::test(start_paused = true)]
async fn a_tool_call_older_than_the_timeout_is_not_re_sent_and_a_younger_one_is() {
    let mut filter = CommandFilter::new();
    filter.track_outgoing_request(&call("old"));
    tokio::time::advance(TOOL_CALL_TIMEOUT).await;
    filter.track_outgoing_request(&call("young"));
    tokio::time::advance(Duration::from_secs(1)).await;

    assert_eq!(resent_ids(&mut filter), ["young"]);
    // The expired entry is gone for good.
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(resent_ids(&mut filter), ["young"]);
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_tool_call_within_the_timeout_is_re_sent_on_every_reconnect() {
    let mut filter = CommandFilter::new();
    filter.track_outgoing_request(&call("pending"));

    assert_eq!(resent_ids(&mut filter), ["pending"]);
    tokio::time::advance(TOOL_CALL_TIMEOUT.saturating_sub(Duration::from_secs(1))).await;
    assert_eq!(resent_ids(&mut filter), ["pending"]);
}
