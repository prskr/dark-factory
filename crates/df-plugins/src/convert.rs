//! Mapping between the `df-core` seam types and the generated WIT types.

use df_core::webhooks::{CredentialFormat, ParsedEvent, SignatureScheme, WebhookEvent};

use crate::host::{ci, contents, issues, pull_requests as prs, webhooks, wit};

pub(crate) fn repo(r: &df_core::RepoRef) -> wit::RepoRef {
    wit::RepoRef {
        owner: r.owner.clone(),
        name: r.name.clone(),
    }
}

fn from_repo(r: wit::RepoRef) -> df_core::RepoRef {
    df_core::RepoRef {
        owner: r.owner,
        name: r.name,
    }
}

pub(crate) fn pull_request_ref(repo_ref: &df_core::RepoRef, number: u64) -> wit::PullRequestRef {
    wit::PullRequestRef {
        repo: repo(repo_ref),
        number,
    }
}

pub(crate) fn issue_ref(repo_ref: &df_core::RepoRef, number: u64) -> wit::IssueRef {
    wit::IssueRef {
        repo: repo(repo_ref),
        number,
    }
}

pub(crate) fn new_pull_request(r: df_core::NewPullRequest) -> prs::NewPullRequest {
    prs::NewPullRequest {
        repo: repo(&r.repo),
        head: r.head,
        base: r.base,
        title: r.title,
        body: r.body,
        draft: r.draft,
    }
}

pub(crate) fn pull_request_update(c: df_core::PullRequestUpdate) -> prs::PullRequestUpdate {
    prs::PullRequestUpdate {
        title: c.title,
        body: c.body,
        draft: c.draft,
    }
}

pub(crate) fn from_pull_request(p: prs::PullRequest) -> df_core::PullRequest {
    df_core::PullRequest {
        id: df_core::PullRequestRef {
            repo: from_repo(p.id.repo),
            number: p.id.number,
        },
        url: p.url,
        head: p.head,
        base: p.base,
        title: p.title,
        body: p.body,
        draft: p.draft,
        state: match p.state {
            prs::PullRequestState::Open => df_core::PullRequestState::Open,
            prs::PullRequestState::Closed => df_core::PullRequestState::Closed,
            prs::PullRequestState::Merged => df_core::PullRequestState::Merged,
        },
        head_sha: p.head_sha,
    }
}

pub(crate) fn open_filter(head: Option<&str>, f: &df_core::PullRequestFilter) -> prs::OpenFilter {
    prs::OpenFilter {
        head: head.map(str::to_string),
        head_prefix: f.head_prefix.clone(),
        author: f.author.clone(),
        label: f.label.clone(),
        base: f.base.clone(),
    }
}

pub(crate) fn from_listed(l: prs::ListedPullRequest) -> df_core::ListedPullRequest {
    df_core::ListedPullRequest {
        pr: from_pull_request(l.pr),
        author: l.author,
        labels: l.labels,
    }
}

fn from_ci_state(s: ci::CiState) -> df_core::CiState {
    match s {
        ci::CiState::Success => df_core::CiState::Success,
        ci::CiState::Pending => df_core::CiState::Pending,
        ci::CiState::Failure => df_core::CiState::Failure,
        ci::CiState::None => df_core::CiState::None,
    }
}

pub(crate) fn from_ci_status(s: ci::CiStatus) -> df_core::CiStatus {
    df_core::CiStatus {
        state: from_ci_state(s.state),
        checks: s
            .checks
            .into_iter()
            .map(|c| df_core::CiCheck {
                name: c.name,
                state: from_ci_state(c.state),
                url: c.url,
                job_id: c.job_id,
            })
            .collect(),
    }
}

pub(crate) fn revision(rev: &df_core::Revision) -> contents::Revision {
    match rev {
        df_core::Revision::Branch(name) => contents::Revision::Branch(name.clone()),
        df_core::Revision::Tag(name) => contents::Revision::Tag(name.clone()),
        df_core::Revision::Commit(sha) => contents::Revision::Commit(sha.clone()),
    }
}

pub(crate) fn from_listing(l: contents::Listing) -> df_core::RepoListing {
    df_core::RepoListing {
        commit: l.commit,
        entries: l
            .entries
            .into_iter()
            .map(|e| df_core::RepoEntry {
                name: e.name,
                path: e.path,
                kind: match e.kind {
                    contents::EntryKind::File => df_core::RepoEntryKind::File,
                    contents::EntryKind::Dir => df_core::RepoEntryKind::Dir,
                    contents::EntryKind::Symlink => df_core::RepoEntryKind::Symlink,
                    contents::EntryKind::Submodule => df_core::RepoEntryKind::Submodule,
                },
                size: e.size,
                sha: e.sha,
            })
            .collect(),
        truncated: l.truncated,
    }
}

pub(crate) fn from_file(f: contents::File) -> df_core::RepoFile {
    df_core::RepoFile {
        commit: f.commit,
        sha: f.sha,
        size: f.size,
        content: match f.blob {
            contents::Blob::File(bytes) => df_core::RepoContent::File(bytes),
            contents::Blob::Symlink(target) => df_core::RepoContent::Symlink(target),
            contents::Blob::Submodule => df_core::RepoContent::Submodule,
        },
    }
}

pub(crate) fn from_issue(i: issues::Issue) -> df_core::Issue {
    df_core::Issue {
        id: df_core::IssueRef {
            repo: from_repo(i.id.repo),
            number: i.id.number,
        },
        url: i.url,
        title: i.title,
        body: i.body,
        state: match i.state {
            issues::IssueState::Open => df_core::IssueState::Open,
            issues::IssueState::Closed => df_core::IssueState::Closed,
        },
        labels: i.labels,
        pull_request: i.pull_request,
    }
}

pub(crate) fn issue_filter(f: &df_core::IssueFilter) -> issues::IssueFilter {
    issues::IssueFilter {
        state: match f.state {
            df_core::IssueStateFilter::Open => issues::StateFilter::Open,
            df_core::IssueStateFilter::Closed => issues::StateFilter::Closed,
            df_core::IssueStateFilter::All => issues::StateFilter::All,
        },
        labels: f.labels.clone(),
        query: f.query.clone(),
    }
}

pub(crate) fn new_issue(i: &df_core::NewIssue) -> issues::NewIssue {
    issues::NewIssue {
        title: i.title.clone(),
        body: i.body.clone(),
        labels: i.labels.clone(),
    }
}

pub(crate) fn from_issue_page(p: issues::IssuePage) -> df_core::IssuePage {
    df_core::IssuePage {
        issues: p.issues.into_iter().map(from_issue).collect(),
        next_cursor: p.next_cursor,
        truncated: p.truncated,
    }
}

pub(crate) fn from_comment(c: issues::Comment) -> df_core::Comment {
    df_core::Comment {
        id: c.id,
        url: c.url,
    }
}

pub(crate) fn from_posted_comment(c: prs::PostedComment) -> df_core::Comment {
    df_core::Comment {
        id: c.id,
        url: c.url,
    }
}

pub(crate) fn from_feedback(f: prs::Feedback) -> df_core::Feedback {
    df_core::Feedback {
        comments: f
            .comments
            .into_iter()
            .map(|c| df_core::PrComment {
                id: c.id,
                author: from_author(c.author),
                body: c.body,
                url: c.url,
                created_at: c.created_at,
                updated_at: c.updated_at,
            })
            .collect(),
        reviews: f
            .reviews
            .into_iter()
            .map(|r| df_core::Review {
                id: r.id,
                author: from_author(r.author),
                verdict: from_verdict(r.verdict),
                body: r.body,
                url: r.url,
                submitted_at: r.submitted_at,
                updated_at: r.updated_at,
            })
            .collect(),
        threads: f
            .threads
            .into_iter()
            .map(|t| df_core::ReviewThread {
                id: t.id,
                path: t.path,
                line: t.line,
                resolved: t.resolved,
                comments: t
                    .comments
                    .into_iter()
                    .map(|c| df_core::ReviewComment {
                        id: c.id,
                        author: from_author(c.author),
                        body: c.body,
                        url: c.url,
                        created_at: c.created_at,
                        updated_at: c.updated_at,
                    })
                    .collect(),
            })
            .collect(),
        truncated: f.truncated,
    }
}

fn from_author(a: prs::Author) -> df_core::Author {
    df_core::Author {
        login: a.login,
        role: from_role(a.role),
    }
}

pub(crate) fn from_role(role: prs::AuthorRole) -> df_core::AuthorRole {
    match role {
        prs::AuthorRole::Bot => df_core::AuthorRole::Bot,
        prs::AuthorRole::Member => df_core::AuthorRole::Member,
        prs::AuthorRole::Outside => df_core::AuthorRole::Outside,
    }
}

fn from_verdict(verdict: prs::ReviewVerdict) -> df_core::ReviewVerdict {
    match verdict {
        prs::ReviewVerdict::Approved => df_core::ReviewVerdict::Approved,
        prs::ReviewVerdict::ChangesRequested => df_core::ReviewVerdict::ChangesRequested,
        prs::ReviewVerdict::Commented => df_core::ReviewVerdict::Commented,
    }
}

pub(crate) fn from_scheme(scheme: webhooks::Scheme) -> SignatureScheme {
    match scheme {
        webhooks::Scheme::HmacSha256(s) => SignatureScheme::HmacSha256 {
            header: s.header,
            prefix: s.prefix,
        },
        webhooks::Scheme::StaticCredential(s) => SignatureScheme::StaticCredential {
            header: s.header,
            format: match s.format {
                webhooks::CredentialFormat::Basic => CredentialFormat::Basic,
                webhooks::CredentialFormat::Raw => CredentialFormat::Raw,
            },
        },
    }
}

pub(crate) fn from_parsed_event(p: webhooks::ParsedEvent) -> ParsedEvent {
    use webhooks::WebhookEvent as W;
    let event = match p.event {
        W::ReviewSubmitted(r) => WebhookEvent::ReviewSubmitted {
            number: r.pr.number,
            head: r.head,
            actor: r.actor,
            verdict: from_verdict(r.verdict),
        },
        W::PullRequestClosed(c) => WebhookEvent::PullRequestClosed {
            number: c.pr.number,
            head: c.head,
            actor: c.actor,
            merged: c.merged,
        },
        W::CiFailed(f) => WebhookEvent::CiFailed {
            head: f.head,
            check: f.check,
            url: f.url,
        },
        W::CommentCreated(c) => WebhookEvent::CommentCreated {
            number: c.issue.number,
            is_pull_request: c.is_pull_request,
            actor: c.actor,
            mentions: c.mentions,
        },
    };
    ParsedEvent {
        repo_url: p.repo_url,
        event,
    }
}

pub(crate) fn from_error(e: wit::Error) -> df_core::IntegrationError {
    use df_core::IntegrationError as E;
    match e {
        wit::Error::NotFound(m) => E::NotFound(m),
        wit::Error::Unauthorized(m) => E::Unauthorized(m),
        wit::Error::Conflict(m) => E::Conflict(m),
        wit::Error::InvalidInput(m) => E::InvalidInput(m),
        wit::Error::RateLimited(r) => E::RateLimited(df_core::RateLimit {
            retry_after_seconds: r.retry_after_seconds,
            message: r.message,
        }),
        wit::Error::Upstream(u) => E::Upstream(df_core::UpstreamError {
            status: u.status,
            message: u.message,
        }),
        wit::Error::Config(m) => E::Config(m),
        wit::Error::Transport(m) => E::Transport(m),
        wit::Error::Unsupported(m) => E::Unsupported(m),
        wit::Error::TooLarge(size) => E::TooLarge(size),
        wit::Error::Internal(m) => E::Internal(m),
    }
}
