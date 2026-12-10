//! The "Skills" tab of the persona page and of the project settings page (`configuration-management`,
//! "Persona skills" and "Project skills"): a checkbox per instance skill, saved with the page.
//!
//! The checkboxes are `skill_<id>`; the hidden field `skills_tab` marks that the form carries the
//! tab, so a post without it (another client, an older page) leaves the assignment alone.

use std::collections::HashMap;

use df_core::skill::always_builtin_skills;
use df_db::DbError;
use df_db::skills::{SkillRecord, list_skills, persona_skill_ids, project_skill_ids};
use maud::{Markup, html};
use sqlx::PgPool;
use uuid::Uuid;

use crate::components::forms::form_group;

const MARKER: &str = "skills_tab";
const PREFIX: &str = "skill_";

/// The instance skills and which of them are checked.
#[derive(Debug, Clone, Default)]
pub(super) struct SkillChoice {
    skills: Vec<SkillRecord>,
    checked: Vec<Uuid>,
}

/// The ids checked in a posted form; `None` when the form does not carry the tab.
pub(super) fn posted_ids(raw: &HashMap<String, String>) -> Option<Vec<Uuid>> {
    raw.contains_key(MARKER).then(|| {
        raw.keys()
            .filter_map(|key| key.strip_prefix(PREFIX)?.parse().ok())
            .collect()
    })
}

impl SkillChoice {
    /// The skills with the ones `persona_id` has checked, or `posted` instead (a form that failed
    /// keeps what was typed).
    pub(super) async fn of_persona(
        pool: &PgPool,
        persona_id: Uuid,
        posted: Option<Vec<Uuid>>,
    ) -> Result<Self, DbError> {
        let stored = match posted {
            Some(ids) => ids,
            None => persona_skill_ids(pool, persona_id).await?,
        };
        Self::with_checked(pool, stored).await
    }

    /// Like [`Self::of_persona`] for a project.
    pub(super) async fn of_project(
        pool: &PgPool,
        project_id: Uuid,
        posted: Option<Vec<Uuid>>,
    ) -> Result<Self, DbError> {
        let stored = match posted {
            Some(ids) => ids,
            None => project_skill_ids(pool, project_id).await?,
        };
        Self::with_checked(pool, stored).await
    }

    async fn with_checked(pool: &PgPool, checked: Vec<Uuid>) -> Result<Self, DbError> {
        Ok(Self {
            skills: list_skills(pool).await?,
            checked,
        })
    }

    /// The tab: the intro, the built-in skills of every run (persona tab only) and a checkbox per
    /// instance skill.
    pub(super) fn panel(&self, intro: &str, with_builtins: bool) -> Markup {
        html! {
            (form_group("Skills", html! {
                p class="text-meta text-muted" { (intro) }
                input type="hidden" name=(MARKER) value="1";
                ul class="divide-y divide-border rounded-lg border border-border" {
                    @if with_builtins {
                        @for builtin in always_builtin_skills() {
                            li class="flex items-start gap-3 px-4 py-3" {
                                input type="checkbox" checked disabled class="mt-1 size-4" aria-label=(builtin.skill.name);
                                div class="min-w-0" {
                                    p class="flex items-baseline gap-2" {
                                        span class="text-sm font-medium text-muted" { (builtin.skill.name) }
                                        span class="text-xs text-faint" { "every run" }
                                    }
                                    p class="text-meta text-muted" { (builtin.skill.description) }
                                }
                            }
                        }
                    }
                    @for record in &self.skills {
                        li class="px-4 py-3" {
                            label class="flex items-start gap-3" {
                                input type="checkbox" name={(PREFIX) (record.id)} checked[self.checked.contains(&record.id)] class="mt-1 size-4";
                                span class="min-w-0" {
                                    span class="block text-sm font-medium" { (record.skill.name) }
                                    span class="block text-meta text-muted" { (record.skill.description) }
                                }
                            }
                        }
                    }
                }
                @if self.skills.is_empty() {
                    p class="text-sm text-muted" {
                        "No skills of your own yet. "
                        a href="/skills" class="underline" { "Create one on the Skills page." }
                    }
                }
            }))
        }
    }
}

/// The skills a posted form checked, to store with the page's save; `None` when the form does not
/// carry the tab. Ids of skills deleted since the page was rendered are left out.
pub(super) async fn posted_known(
    pool: &PgPool,
    raw: &HashMap<String, String>,
) -> Result<Option<Vec<Uuid>>, DbError> {
    let Some(posted) = posted_ids(raw) else {
        return Ok(None);
    };
    let known = list_skills(pool).await?;
    Ok(Some(
        known
            .iter()
            .map(|record| record.id)
            .filter(|id| posted.contains(id))
            .collect(),
    ))
}
