//! Questions to the parent (`iter3-parent-questions`, `just e2e-local`): a chat creates a subtask
//! that asks its parent, the chat, a blocking question. The chat answers it with
//! `answer_question` and the subtask's next turn receives the answer; when the chat is archived
//! instead, the question moves to the inbox and a board member answers it on the subtask's page.
//! The script is `crates/fake-acp-agent/scripts/chat.yaml` (markers `[pq-chat]` and
//! `[pq-chat-archive]`).

use std::sync::Arc;

use anyhow::Result;
use df_core::{Principal, TaskStatus};
use df_e2e::browser::{expect_text_in, option_in, press_answer};
use df_e2e::fixture::{self, World};
use df_e2e::wait::{RUN_TIMEOUT, UI_TIMEOUT};
use df_e2e::{data, db};
use playwright_rs::protocol::AriaRole;

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn a_subtask_asks_its_chat_and_the_chat_answers() -> Result<()> {
    fixture::run(
        "a_subtask_asks_its_chat_and_the_chat_answers",
        |world: Arc<World>| async move {
            let chat = world
                .session
                .create_chat(
                    &world.env,
                    data::CHAT_PROJECT_KEY,
                    "[pq-chat] Find out which greeting to use.",
                )
                .await?;
            let subtask = world.child_of(&chat, "[pq-sub]").await?;
            let asked = db::question(&world.pool, &subtask, "Which greeting do you want?").await?;
            assert_eq!(
                asked.addressee.as_ref().map(|a| a.key.as_str()),
                Some(chat.as_str())
            );

            // The chat is woken by the question and answers it.
            let answered = db::answered_question(&world.pool, asked.id).await?;
            assert!(
                matches!(answered.decided_by, Some(Principal::Agent { .. })),
                "{:?}",
                answered.decided_by
            );

            // The subtask's next turn received the answer; its page names the chat as decider.
            world.session.open_task(&world.env, &subtask).await?;
            world
                .session
                .expect_region_text(
                    "#transcript",
                    "The subtask got the hello greeting.",
                    RUN_TIMEOUT,
                )
                .await?;
            expect_text_in(
                &world.session.request_card(asked.id),
                &format!("Answered by {chat}"),
                UI_TIMEOUT,
            )
            .await?;
            Ok(())
        },
    )
    .await
}

#[tokio::test]
#[ignore = "needs the cluster of `just e2e-local`"]
async fn archiving_the_chat_moves_its_subtasks_question_to_the_inbox() -> Result<()> {
    fixture::run(
        "archiving_the_chat_moves_its_subtasks_question_to_the_inbox",
        |world: Arc<World>| async move {
            let chat = world
                .session
                .create_chat(
                    &world.env,
                    data::CHAT_PROJECT_KEY,
                    "[pq-chat-archive] Find out which farewell to use.",
                )
                .await?;
            let subtask = world.child_of(&chat, "[pq-sub-archive]").await?;
            let asked = db::question(&world.pool, &subtask, "Which farewell do you want?").await?;
            world.wait_for_status(&subtask, TaskStatus::Blocked).await?;

            // The chat leaves the question alone; the board member archives the chat.
            world
                .session
                .expect_region_text(
                    "#transcript",
                    "Left the farewell question for the board.",
                    RUN_TIMEOUT,
                )
                .await?;
            world.wait_for_status(&chat, TaskStatus::Waiting).await?;
            world.session.archive_chat().await?;

            // The inbox lists it with the parent that ended.
            let card = world.session.open_inbox_card(&world.env, asked.id).await?;
            expect_text_in(
                &card,
                &format!("Asked humans, parent {chat} ended"),
                UI_TIMEOUT,
            )
            .await?;

            // The board member answers on the subtask's page; its next turn receives it.
            world.session.open_task(&world.env, &subtask).await?;
            let card = world.session.request_card(asked.id);
            option_in(&card, AriaRole::Radio, "Goodbye")
                .click(None)
                .await?;
            press_answer(&card).await?;
            expect_text_in(&card, "Answered by", UI_TIMEOUT).await?;
            world
                .session
                .expect_region_text("#transcript", "The subtask got the goodbye.", RUN_TIMEOUT)
                .await?;
            Ok(())
        },
    )
    .await
}
