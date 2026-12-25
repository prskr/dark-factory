//! Generated Protobuf and gRPC bindings for Dark Factory contracts.
#![expect(
    clippy::all,
    clippy::pedantic,
    clippy::allow_attributes,
    clippy::allow_attributes_without_reason,
    clippy::map_err_ignore,
    unused_qualifications,
    reason = "generated code"
)]

pub use pbjson_types;
pub use prost;

pub mod transcript {
    pub mod v1 {
        tonic::include_proto!("darkfactory.transcript.v1");
        include!(concat!(
            env!("OUT_DIR"),
            "/darkfactory.transcript.v1.serde.rs"
        ));

        impl ContentBlock {
            /// A visible text block.
            pub fn text(text: impl Into<String>) -> Self {
                Self {
                    kind: Some(content_block::Kind::Text(TextContent { text: text.into() })),
                    hidden: false,
                }
            }

            /// A text block the transcript view hides (system instructions).
            pub fn hidden_text(text: impl Into<String>) -> Self {
                Self {
                    hidden: true,
                    ..Self::text(text)
                }
            }
        }
    }
}

pub mod agent {
    pub mod v1 {
        tonic::include_proto!("darkfactory.agent.v1");
        include!(concat!(env!("OUT_DIR"), "/darkfactory.agent.v1.serde.rs"));
    }
}

pub mod inference {
    pub mod v1 {
        tonic::include_proto!("darkfactory.inference.v1");
        include!(concat!(
            env!("OUT_DIR"),
            "/darkfactory.inference.v1.serde.rs"
        ));
    }
}

pub mod gateway {
    pub mod v1 {
        tonic::include_proto!("darkfactory.gateway.v1");
        include!(concat!(env!("OUT_DIR"), "/darkfactory.gateway.v1.serde.rs"));

        impl std::fmt::Debug for ForgeCredential {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct("ForgeCredential")
                    .field("username", &self.username)
                    .field("password", &"<redacted>")
                    .finish()
            }
        }

        impl std::fmt::Debug for ProviderCredential {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct("ProviderCredential")
                    .field("value", &"<redacted>")
                    .finish()
            }
        }
        impl std::fmt::Debug for mcp_server::CredentialScheme {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    Self::Bearer(scheme) => f.debug_tuple("Bearer").field(scheme).finish(),
                    Self::Header(scheme) => f.debug_tuple("Header").field(scheme).finish(),
                    Self::Query(scheme) => f.debug_tuple("Query").field(scheme).finish(),
                }
            }
        }

        impl std::fmt::Debug for McpServer {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                // The query may hold a token or a file id: print scheme, host and path only.
                let url = self.url.split(['?', '#']).next().unwrap_or_default();
                f.debug_struct("McpServer")
                    .field("id", &self.id)
                    .field("name", &self.name)
                    .field("url", &url)
                    .field("credential_ref", &self.credential_ref)
                    .field("credential_scheme", &self.credential_scheme)
                    .field("private_network", &self.private_network)
                    .field("config_version", &self.config_version)
                    .finish()
            }
        }
    }
}

/// The link between the webhook receiver and the control plane. No JSON form: nothing needs one.
pub mod webhook {
    pub mod v1 {
        tonic::include_proto!("darkfactory.webhook.v1");

        impl std::fmt::Debug for Route {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct("Route")
                    .field("plugin", &self.plugin)
                    .field("scheme", &self.scheme)
                    .field("secret", &"<redacted>")
                    .finish()
            }
        }
    }
}

pub mod push_reasons;
pub mod time;

#[cfg(test)]
mod tests {
    use super::agent::v1::{
        agent_channel_client::AgentChannelClient,
        agent_channel_server::{AgentChannel, AgentChannelServer},
    };
    use super::transcript::v1::*;
    use bytes::Bytes;
    use pbjson_types::Timestamp;
    use serde_json::Value;

    #[test]
    fn text_block_constructors_set_the_hidden_flag() {
        let visible = ContentBlock::text("x");
        let hidden = ContentBlock::hidden_text("x");

        assert!(!visible.hidden);
        assert!(hidden.hidden);
        assert_eq!(visible.kind, hidden.kind);
        assert_eq!(
            visible.kind,
            Some(content_block::Kind::Text(TextContent { text: "x".into() }))
        );
    }

    #[test]
    fn released_prompts_keep_queue_order_and_author_names_on_the_wire() {
        use super::agent::v1::{ControlMessage, Prompt, Prompts, control_message};
        use prost::Message as _;

        let message = ControlMessage {
            ack: 7,
            body: Some(control_message::Body::Prompts(Prompts {
                prompts: vec![
                    Prompt {
                        prompt_id: "first".into(),
                        author_name: "Peter Kurfer".into(),
                        ..Default::default()
                    },
                    Prompt {
                        prompt_id: "second".into(),
                        author_name: "Request decision".into(),
                        ..Default::default()
                    },
                ],
            })),
        };

        let encoded = message.encode_to_vec();
        assert_eq!(ControlMessage::decode(encoded.as_slice()).unwrap(), message);
        let json = serde_json::to_value(&message).unwrap();
        assert_eq!(json["prompts"]["prompts"][0]["promptId"], "first");
        assert_eq!(json["prompts"]["prompts"][0]["authorName"], "Peter Kurfer");
        assert_eq!(json["prompts"]["prompts"][1]["promptId"], "second");
        assert_eq!(
            json["prompts"]["prompts"][1]["authorName"],
            "Request decision"
        );
        assert_eq!(
            serde_json::from_value::<ControlMessage>(json).unwrap(),
            message
        );
    }

    #[test]
    fn agent_channel_client_and_server_types_exist() {
        fn _assert_types<T: AgentChannel>(svc: T) {
            let _server = AgentChannelServer::new(svc);
        }
        let _client_type: Option<AgentChannelClient<tonic::transport::Channel>> = None;
    }

    #[test]
    fn gateway_services_and_flow_event_json_exist() {
        use super::gateway::v1::{
            FlowEvent, Verdict, gateway_log_server::GatewayLogServer,
            gateway_policy_client::GatewayPolicyClient,
        };
        let _client_type: Option<GatewayPolicyClient<tonic::transport::Channel>> = None;
        fn _server<T: super::gateway::v1::gateway_log_server::GatewayLog>(svc: T) {
            let _ = GatewayLogServer::new(svc);
        }
        let event = FlowEvent {
            host: "example.com".into(),
            verdict: Verdict::Denied.into(),
            reason: "not-allowlisted".into(),
            ..Default::default()
        };
        let json = serde_json::to_string(&event).unwrap();
        assert_eq!(serde_json::from_str::<FlowEvent>(&json).unwrap(), event);
        assert!(json.contains("VERDICT_DENIED"), "{json}");
    }

    #[test]
    fn gateway_git_client_and_server_types_exist() {
        use super::gateway::v1::{
            gateway_git_client::GatewayGitClient,
            gateway_git_server::{GatewayGit, GatewayGitServer},
        };
        fn _server<T: GatewayGit>(svc: T) {
            let _ = GatewayGitServer::new(svc);
        }
        let _client_type: Option<GatewayGitClient<tonic::transport::Channel>> = None;
    }

    #[test]
    fn forge_credential_debug_redacts_the_password() {
        use super::gateway::v1::{ForgeCredential, Snapshot};
        let credential = ForgeCredential {
            username: "factory-bot".into(),
            password: "s3cret-token".into(),
        };
        let snapshot = Snapshot {
            forge_credentials: [("forgejo".to_owned(), credential.clone())].into(),
            ..Default::default()
        };
        for debug in [format!("{credential:?}"), format!("{snapshot:#?}")] {
            assert!(!debug.contains("s3cret-token"), "{debug}");
            assert!(debug.contains("factory-bot"), "{debug}");
        }
    }

    #[test]
    fn provider_credential_debug_redacts_the_value() {
        use super::gateway::v1::{ProviderCredential, Snapshot};
        let snapshot = Snapshot {
            provider_credentials: [(
                "anthropic".to_owned(),
                ProviderCredential {
                    value: "sk-ant-secret".into(),
                },
            )]
            .into(),
            ..Default::default()
        };
        for debug in [
            format!("{:?}", snapshot.provider_credentials["anthropic"]),
            format!("{snapshot:#?}"),
        ] {
            assert!(!debug.contains("sk-ant-secret"), "{debug}");
        }
    }

    #[test]
    fn webhook_route_debug_omits_the_secret() {
        use super::webhook::v1::{Route, Routes};
        let route = Route {
            plugin: "github".into(),
            secret: "sekret".into(),
            ..Default::default()
        };
        let routes = Routes {
            routes: vec![route.clone()],
        };
        for debug in [format!("{route:?}"), format!("{routes:#?}")] {
            assert!(!debug.contains("sekret"), "{debug}");
            assert!(debug.contains("github"), "{debug}");
        }
    }

    #[test]
    fn mcp_server_debug_omits_the_url_query() {
        use super::gateway::v1::{McpServer, Snapshot};
        let server = McpServer {
            id: "s1".into(),
            name: "penpot".into(),
            url: "https://design.example.com/mcp/stream?file=abc&token=sekret".into(),
            ..Default::default()
        };
        let snapshot = Snapshot {
            mcp_servers: [("s1".to_owned(), server.clone())].into(),
            ..Default::default()
        };
        for debug in [format!("{server:?}"), format!("{snapshot:#?}")] {
            assert!(!debug.contains("sekret"), "{debug}");
            assert!(!debug.contains("file=abc"), "{debug}");
            assert!(
                debug.contains("https://design.example.com/mcp/stream"),
                "{debug}"
            );
            assert!(debug.contains("penpot"), "{debug}");
        }
    }

    #[test]
    fn forge_credentials_have_no_json_form() {
        use super::gateway::v1::{ForgeCredential, PolicyUpdate, Snapshot};
        use std::marker::PhantomData;

        // Inherent consts win over the blanket trait const only when `T: Serialize` holds.
        trait NotSerialize {
            const SERIALIZE: bool = false;
        }
        struct Probe<T>(PhantomData<T>);
        impl<T> NotSerialize for Probe<T> {}
        impl<T: serde::Serialize> Probe<T> {
            const SERIALIZE: bool = true;
        }

        let serializable = [
            Probe::<super::gateway::v1::PushRecord>::SERIALIZE,
            Probe::<ForgeCredential>::SERIALIZE,
            Probe::<Snapshot>::SERIALIZE,
            Probe::<PolicyUpdate>::SERIALIZE,
        ];
        assert_eq!(serializable, [true, false, false, false]);
    }

    fn base_event(kind: event::Kind) -> Event {
        Event {
            schema_version: 1,
            occurred_at: Some(Timestamp {
                seconds: 1_760_000_000,
                nanos: 123_000_000,
            }),
            turn_id: "turn-01".to_string(),
            kind: Some(kind),
        }
    }

    fn assert_roundtrip(event: &Event) -> Value {
        let json_str = serde_json::to_string(event).expect("serialise Event to canonical JSON");
        let value: Value = serde_json::from_str(&json_str).expect("parse JSON value");
        let decoded: Event =
            serde_json::from_str(&json_str).expect("deserialise Event from canonical JSON");
        assert_eq!(&decoded, event);

        assert_eq!(value["schemaVersion"], 1);
        assert_eq!(value["turnId"], "turn-01");
        assert!(value["occurredAt"].is_string());
        value
    }

    #[test]
    fn roundtrip_all_event_kinds_in_canonical_protobuf_json() {
        // 1. TurnStarted
        let v = assert_roundtrip(&base_event(event::Kind::TurnStarted(TurnStarted {
            prompt_ids: vec!["p-1".into(), "p-2".into()],
        })));
        assert_eq!(
            v["turnStarted"]["promptIds"],
            serde_json::json!(["p-1", "p-2"])
        );

        // 2. UserMessage (with Human, Agent, System principals and ContentBlock kinds)
        let v = assert_roundtrip(&base_event(event::Kind::UserMessage(UserMessage {
            prompt_id: "p-1".into(),
            author: Some(Principal {
                kind: Some(principal::Kind::Human(HumanPrincipal {
                    user_id: "u-1".into(),
                    display_name: "Peter".into(),
                })),
            }),
            content: vec![
                ContentBlock::text("Hello world"),
                ContentBlock {
                    kind: Some(content_block::Kind::Image(ImageContent {
                        mime_type: "image/png".into(),
                        data: Some(BlobData {
                            source: Some(blob_data::Source::Sha256("deadbeef".into())),
                        }),
                    })),
                    ..Default::default()
                },
                ContentBlock {
                    kind: Some(content_block::Kind::ResourceLink(ResourceLink {
                        uri: "file:///README.md".into(),
                        name: "README.md".into(),
                        mime_type: "text/markdown".into(),
                        title: Some("Readme".into()),
                        size_bytes: Some(4096),
                    })),
                    ..Default::default()
                },
                ContentBlock {
                    kind: Some(content_block::Kind::Resource(EmbeddedResource {
                        uri: "file:///blob.bin".into(),
                        mime_type: "application/octet-stream".into(),
                        contents: Some(embedded_resource::Contents::Blob(BlobData {
                            source: Some(blob_data::Source::Inline(Bytes::from_static(b"abc"))),
                        })),
                    })),
                    ..Default::default()
                },
            ],
        })));
        assert_eq!(v["userMessage"]["promptId"], "p-1");
        assert_eq!(v["userMessage"]["author"]["human"]["displayName"], "Peter");
        // uint64 size_bytes must serialize as a string in canonical protobuf JSON
        assert_eq!(
            v["userMessage"]["content"][2]["resourceLink"]["sizeBytes"],
            "4096"
        );

        // 3. AgentMessageChunk
        let v = assert_roundtrip(&base_event(event::Kind::AgentMessageChunk(
            AgentMessageChunk {
                message_id: "m-1".into(),
                content: Some(ContentBlock::text("Working on it...")),
            },
        )));
        assert_eq!(v["agentMessageChunk"]["messageId"], "m-1");

        // 4. AgentThoughtChunk
        let v = assert_roundtrip(&base_event(event::Kind::AgentThoughtChunk(
            AgentThoughtChunk {
                message_id: "t-1".into(),
                content: Some(ContentBlock::text("Thinking...")),
            },
        )));
        assert_eq!(v["agentThoughtChunk"]["messageId"], "t-1");

        // 5. ToolCall
        let v = assert_roundtrip(&base_event(event::Kind::ToolCall(ToolCall {
            tool_call_id: "tc-1".into(),
            title: "Edit src/lib.rs".into(),
            kind: ToolKind::Edit as i32,
            status: ToolCallStatus::InProgress as i32,
            content: vec![ToolCallContent {
                kind: Some(tool_call_content::Kind::Diff(Diff {
                    path: "src/lib.rs".into(),
                    old_text: Some("old".into()),
                    new_text: "new".into(),
                    truncated: true,
                })),
            }],
            locations: vec![Location {
                path: "src/lib.rs".into(),
                line: Some(42),
            }],
            raw_input_json: r#"{"path":"src/lib.rs"}"#.into(),
            raw_output_json: String::new(),
            origin: ToolOrigin::Harness as i32,
            factory_call_id: String::new(),
            truncated: false,
        })));
        assert_eq!(v["toolCall"]["toolCallId"], "tc-1");
        assert_eq!(v["toolCall"]["kind"], "TOOL_KIND_EDIT");
        assert_eq!(v["toolCall"]["status"], "TOOL_CALL_STATUS_IN_PROGRESS");
        assert_eq!(v["toolCall"]["origin"], "TOOL_ORIGIN_HARNESS");

        // 6. ToolCallUpdate
        let v = assert_roundtrip(&base_event(event::Kind::ToolCallUpdate(ToolCallUpdate {
            tool_call_id: "tc-1".into(),
            title: Some("Edited src/lib.rs".into()),
            kind: Some(ToolKind::Edit as i32),
            status: Some(ToolCallStatus::Completed as i32),
            content: Some(ToolCallContentList { items: vec![] }),
            locations: Some(LocationList { items: vec![] }),
            raw_input_json: None,
            raw_output_json: Some(r#"{"ok":true}"#.into()),
            truncated: Some(true),
        })));
        assert_eq!(v["toolCallUpdate"]["toolCallId"], "tc-1");
        assert_eq!(v["toolCallUpdate"]["status"], "TOOL_CALL_STATUS_COMPLETED");
        assert_eq!(v["toolCallUpdate"]["truncated"], true);

        // 7. Plan
        let v = assert_roundtrip(&base_event(event::Kind::Plan(Plan {
            entries: vec![PlanEntry {
                content: "Write unit tests".into(),
                priority: PlanEntryPriority::High as i32,
                status: PlanEntryStatus::InProgress as i32,
            }],
        })));
        assert_eq!(
            v["plan"]["entries"][0]["priority"],
            "PLAN_ENTRY_PRIORITY_HIGH"
        );
        assert_eq!(
            v["plan"]["entries"][0]["status"],
            "PLAN_ENTRY_STATUS_IN_PROGRESS"
        );

        // 8. TurnEnded (checking enum names)
        let v = assert_roundtrip(&base_event(event::Kind::TurnEnded(TurnEnded {
            stop_reason: StopReason::EndTurn as i32,
            detail: "finished".into(),
            interrupted_by: "Peter Kurfer".into(),
        })));
        assert_eq!(v["turnEnded"]["stopReason"], "STOP_REASON_END_TURN");
        assert_eq!(v["turnEnded"]["detail"], "finished");
        assert_eq!(v["turnEnded"]["interruptedBy"], "Peter Kurfer");

        // 9. Notice
        let v = assert_roundtrip(&base_event(event::Kind::Notice(Notice {
            level: NoticeLevel::Warning as i32,
            code: "workspace.diverged".into(),
            message: "Task branch diverged from origin".into(),
        })));
        assert_eq!(v["notice"]["level"], "NOTICE_LEVEL_WARNING");
        assert_eq!(v["notice"]["code"], "workspace.diverged");
    }
}
