//! Which project holds a work item, so that two projects on one tracker never work on the same one.

use std::collections::{BTreeMap, BTreeSet};

use axum::http::StatusCode;

use crate::poll::PollResult;
use crate::projects::{AppState, Failure, Project, refuse};
use crate::work_items::{LinkedPullRequest, WorkItem};

/// What one project holds. Tracker URLs are in lowercase here, since both trackers ignore case.
struct Holder {
    project: i64,
    name: String,
    tracker_url: String,
    /// The work items with an unfinished run, by the Tracker URL that the run started under. The
    /// project can have another one by now.
    runs: BTreeMap<String, BTreeSet<i64>>,
    /// The work items with a worktree, or with a teardown that is not over.
    worktrees: BTreeSet<i64>,
    /// As `LinkedPullRequest::repository` spells it. `None` while the project does not know it.
    repository: Option<String>,
    /// The work items of its last good poll. `None` before the first one, which may list any.
    listed: Option<BTreeSet<i64>>,
}

pub struct Holds(Vec<Holder>);

impl Holder {
    fn lists(&self, number: i64) -> bool {
        let listed = self.listed.as_ref();
        listed.is_none_or(|listed| listed.contains(&number))
    }

    fn has_repository_of(&self, pull_request: &LinkedPullRequest) -> bool {
        let repository = self.repository.as_ref();
        repository.is_some_and(|r| r.eq_ignore_ascii_case(pull_request.repository()))
    }

    fn has_run(&self, tracker_url: &str, number: i64) -> bool {
        let runs = self.runs.get(tracker_url);
        runs.is_some_and(|runs| runs.contains(&number))
    }

    fn holds(&self, number: i64) -> bool {
        self.worktrees.contains(&number) || self.has_run(&self.tracker_url, number)
    }
}

impl Holds {
    fn of(&self, project: i64) -> Option<&Holder> {
        self.0.iter().find(|holder| holder.project == project)
    }

    fn other(&self, project: i64, is_wanted: impl Fn(&Holder) -> bool) -> Option<&str> {
        let mut others = self.0.iter().filter(|holder| holder.project != project);
        others.find(|h| is_wanted(h)).map(|h| h.name.as_str())
    }

    /// The project that keeps the work item out of `project`. `None` when nobody holds it, or when
    /// `project` holds it too.
    pub fn elsewhere(&self, project: i64, number: i64) -> Option<&str> {
        let here = self.of(project).filter(|here| !here.holds(number))?;
        self.other(project, |other| {
            other.tracker_url == here.tracker_url && other.holds(number)
        })
    }

    /// The project that stops a run start or a move in `project`. Beside `elsewhere`, that is any
    /// other one with an unfinished run, also one that it left behind under its old Tracker URL.
    pub fn blocker(&self, project: i64, number: i64) -> Option<&str> {
        let here = self.of(project)?;
        self.other(project, |other| other.has_run(&here.tracker_url, number))
            .or_else(|| self.elsewhere(project, number))
    }

    /// For a run start and a move.
    pub fn check(&self, project: i64, number: i64) -> Result<(), Failure> {
        let Some(holder) = self.blocker(project, number) else {
            return Ok(());
        };
        let message = format!(
            "The project {holder} holds #{number}: it has an unfinished run or a worktree for it"
        );
        Err(refuse(StatusCode::CONFLICT, message))
    }

    /// The work item as `project` counts it: without the pull requests in the repositories of the
    /// other projects that list it.
    pub fn own(&self, project: i64, item: WorkItem) -> WorkItem {
        let Some(here) = self.of(project) else {
            return item;
        };
        let number = item.number;
        // No poll lists a Hidden one, so there it says nothing that the others do not list it.
        let may_list = |other: &Holder| other.lists(number) || !here.lists(number);
        item.without_pull_requests(|pull_request| {
            let is_theirs = |other: &Holder| {
                other.tracker_url == here.tracker_url
                    && other.has_repository_of(pull_request)
                    && may_list(other)
            };
            !here.has_repository_of(pull_request) && self.other(project, is_theirs).is_some()
        })
    }

    /// Whether both read the same tracker, whatever their scopes.
    pub fn share_a_tracker(&self, a: i64, b: i64) -> bool {
        let [a, b] = [a, b].map(|id| self.of(id).map(|holder| &holder.tracker_url));
        a.is_some() && a == b
    }
}

impl AppState {
    /// Locks polls, so call it with none of the later locks. See `Holds::own`.
    pub fn own(&self, project: i64, item: WorkItem) -> WorkItem {
        let polls = self.polls.lock().unwrap();
        self.holds(&polls).own(project, item)
    }

    /// Locks chores and db, so call it before `moving` is locked.
    pub fn holds(&self, polls: &BTreeMap<i64, PollResult>) -> Holds {
        let projects = self.list();
        // Before the worktrees: a run cuts its worktree before it ends, so one of the two shows.
        let unfinished: Vec<(i64, String, i64)> = self.rows(
            "SELECT project_id, tracker_url, work_item FROM runs
             WHERE state NOT IN ('stopped', 'finished')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        );
        let holder = |project: Project| {
            let mut runs: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
            for (_, url, number) in unfinished.iter().filter(|(id, ..)| *id == project.id) {
                let numbers = runs.entry(url.to_ascii_lowercase()).or_default();
                numbers.insert(*number);
            }
            let mut worktrees = self.worktrees(project.id);
            worktrees.extend(self.torn_down(project.id));
            Holder {
                project: project.id,
                name: project.name,
                tracker_url: project.tracker_url.to_ascii_lowercase(),
                runs,
                worktrees,
                repository: match project.tracker.as_str() {
                    "github" => Some(project.repo_url),
                    _ => project.repo_id,
                },
                listed: polls.get(&project.id).and_then(PollResult::numbers),
            }
        };
        Holds(projects.into_iter().map(holder).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work_items::{Category, Facts, Format, Owner, PullRequestStatus, derive_shown};

    const BOARD: &str = "https://dev.azure.com/acme/farm";
    const OTHER: &str = "https://dev.azure.com/acme/other";

    fn holder(project: i64, tracker_url: &str, runs: &[(&str, i64)], worktrees: &[i64]) -> Holder {
        let mut by_url: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
        for (url, number) in runs {
            by_url.entry((*url).into()).or_default().insert(*number);
        }
        Holder {
            project,
            name: format!("P{project}"),
            tracker_url: tracker_url.into(),
            runs: by_url,
            worktrees: worktrees.iter().copied().collect(),
            repository: None,
            listed: None,
        }
    }

    #[test]
    fn a_pull_request_counts_unless_another_project_of_its_repository_lists_the_work_item() {
        let repo = |name: &str| format!("https://github.com/acme/{name}");
        let pull_request = |name: &str| LinkedPullRequest {
            url: format!("{}/pull/1", repo(name)),
            handle: String::new(),
            ids: None,
            status: PullRequestStatus::Published,
        };
        let project = |id, url, name: &str, listed: Option<&[i64]>| Holder {
            repository: Some(repo(name)),
            listed: listed.map(|numbers| numbers.iter().copied().collect()),
            ..holder(id, url, &[], &[])
        };
        let (all, both, not_web) = (
            ["api", "web", "tool"],
            &["api", "tool"][..],
            &["api", "web", "tool"][..],
        );
        for (case, here, other, counted) in [
            (
                "both list it",
                Some(&[7][..]),
                (BOARD, "Web", Some(&[7][..])),
                both,
            ),
            ("not polled yet", Some(&[7]), (BOARD, "web", None), both),
            (
                "areas apart",
                Some(&[7]),
                (BOARD, "web", Some(&[8])),
                not_web,
            ),
            // Such as a Hidden one, which no poll lists.
            (
                "nobody lists it",
                Some(&[8]),
                (BOARD, "web", Some(&[8])),
                both,
            ),
            (
                "another tracker",
                Some(&[7]),
                (OTHER, "web", Some(&[7])),
                not_web,
            ),
            (
                "the same repo",
                Some(&[7]),
                (BOARD, "API", Some(&[7])),
                not_web,
            ),
        ] {
            let (url, name, listed) = other;
            let holds = Holds(vec![
                project(1, BOARD, "api", here),
                project(2, url, name, listed),
            ]);
            let item = derive_shown(Facts {
                number: 7,
                title: String::new(),
                url: String::new(),
                kind: String::new(),
                body: String::new(),
                body_format: Format::Markdown,
                labels: vec![],
                assignees: vec![],
                owner: Owner::Unassigned,
                category: Category::Proposed,
                pull_requests: all.map(pull_request).into(),
                place: None,
            });

            let own = holds.own(1, item);

            let expected: Vec<_> = counted.iter().map(|name| pull_request(name)).collect();
            assert_eq!(own.pull_requests, expected, "{case}");
        }
    }

    #[test]
    fn a_work_item_is_kept_from_the_projects_that_do_not_hold_it() {
        let run = &[(BOARD, 7)][..];
        for (case, mine, other, elsewhere, blocker) in [
            (
                "nobody",
                (&[][..], &[][..]),
                (BOARD, &[][..], &[][..]),
                false,
                false,
            ),
            ("another run", (&[], &[]), (BOARD, run, &[]), true, true),
            (
                "another worktree",
                (&[], &[]),
                (BOARD, &[], &[7]),
                true,
                true,
            ),
            (
                "another item",
                (&[], &[]),
                (BOARD, &[(BOARD, 8)], &[8]),
                false,
                false,
            ),
            ("only this run", (run, &[]), (BOARD, &[], &[]), false, false),
            ("both runs", (run, &[]), (BOARD, run, &[]), false, true),
            (
                "a worktree here, a run there",
                (&[], &[7]),
                (BOARD, run, &[]),
                false,
                true,
            ),
            (
                "a run here, a worktree there",
                (run, &[]),
                (BOARD, &[], &[7]),
                false,
                false,
            ),
            (
                "both worktrees",
                (&[], &[7]),
                (BOARD, &[], &[7]),
                false,
                false,
            ),
            (
                "another tracker",
                (&[], &[]),
                (OTHER, &[(OTHER, 7)], &[7]),
                false,
                false,
            ),
            (
                "a run left behind",
                (&[], &[]),
                (OTHER, run, &[]),
                false,
                true,
            ),
        ] {
            let holds = Holds(vec![
                holder(1, BOARD, mine.0, mine.1),
                holder(2, other.0, other.1, other.2),
            ]);
            let named = |is_there: bool| is_there.then_some("P2");
            assert_eq!(holds.elsewhere(1, 7), named(elsewhere), "{case}");
            assert_eq!(holds.blocker(1, 7), named(blocker), "{case}");
        }
    }
}
