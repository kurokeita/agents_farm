//! Which project holds a work item, so that two projects on one tracker never work on the same one.

use std::collections::{BTreeMap, BTreeSet};

use axum::http::StatusCode;

use crate::poll::PollResult;
use crate::projects::{AppState, Failure, Project, refuse};
use crate::stages::Stage;
use crate::work_items::{LinkedPullRequest, WorkItem};

/// What one project holds. Tracker URLs are in lowercase here, since both trackers ignore case.
pub struct Holder {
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
    /// The work items of its last good poll, each with all its linked pull requests. `None` before
    /// the first one, which may list any.
    listed: Option<BTreeMap<i64, Vec<LinkedPullRequest>>>,
}

pub struct Holds(Vec<Holder>);

impl Holder {
    fn lists(&self, number: i64) -> bool {
        let listed = self.listed.as_ref();
        listed.is_none_or(|listed| listed.contains_key(&number))
    }

    fn linked(&self, number: i64) -> &[LinkedPullRequest] {
        let linked = self.listed.as_ref().and_then(|l| l.get(&number));
        linked.map_or(&[], Vec::as_slice)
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

    fn refusal(&self, number: i64, works_on_it: bool) -> Failure {
        let why = if works_on_it {
            "it has an unfinished run or a worktree for it"
        } else {
            "a linked pull request is in the repository of that project"
        };
        let message = format!("The project {} holds #{number}: {why}", self.name);
        refuse(StatusCode::CONFLICT, message)
    }
}

impl Holds {
    fn of(&self, project: i64) -> Option<&Holder> {
        self.0.iter().find(|holder| holder.project == project)
    }

    fn other(&self, project: i64, is_wanted: impl Fn(&Holder) -> bool) -> Option<&Holder> {
        let mut others = self.0.iter().filter(|holder| holder.project != project);
        others.find(|h| is_wanted(h))
    }

    /// The projects that a pull request can belong to when that is not `here`: those of its repository
    /// that list the work item.
    fn owners_besides(
        &self,
        here: &Holder,
        number: i64,
        pull_request: &LinkedPullRequest,
    ) -> impl Iterator<Item = &Holder> {
        self.0.iter().filter(move |other| {
            other.project != here.project
                && !here.has_repository_of(pull_request)
                && other.tracker_url == here.tracker_url
                && other.has_repository_of(pull_request)
                // No poll lists a Hidden one, so there it says nothing that `other` does not.
                && (other.lists(number) || !here.lists(number))
        })
    }

    fn owner_besides(
        &self,
        here: &Holder,
        number: i64,
        pull_request: &LinkedPullRequest,
    ) -> Option<&Holder> {
        self.owners_besides(here, number, pull_request).next()
    }

    /// The pull requests that `own` leaves out but that can count here after all, each with the
    /// projects that it can belong to: none of them has had a good poll, so nobody knows yet whether
    /// one lists the work item.
    fn guesses<'a>(
        &'a self,
        here: &'a Holder,
        number: i64,
        linked: &'a [LinkedPullRequest],
    ) -> impl Iterator<Item = (&'a LinkedPullRequest, Vec<&'a Holder>)> {
        linked
            .iter()
            .map(move |pr| (pr, Vec::from_iter(self.owners_besides(here, number, pr))))
            .filter(|(_, owners)| !owners.is_empty() && owners.iter().all(|o| o.listed.is_none()))
    }

    /// See `guesses`.
    pub fn guessed(&self, project: i64, number: i64) -> Vec<LinkedPullRequest> {
        let Some(here) = self.of(project) else {
            return vec![];
        };
        let guesses = self.guesses(here, number, here.linked(number));
        guesses.map(|(pr, _)| pr.clone()).collect()
    }

    /// The names of the projects of `guesses`, for the pull requests that make a difference.
    fn awaited_for(
        &self,
        here: &Holder,
        number: i64,
        linked: &[LinkedPullRequest],
        matters: impl Fn(&LinkedPullRequest) -> bool,
    ) -> BTreeSet<String> {
        let guesses = self.guesses(here, number, linked);
        let owners = guesses.filter(|(pr, _)| matters(pr)).flat_map(|(_, o)| o);
        owners.map(|owner| owner.name.clone()).collect()
    }

    /// What a teardown waits for. Not for the pull requests in `merged`: with those, it is due
    /// whether they count or not.
    pub fn awaited(
        &self,
        project: i64,
        number: i64,
        merged: &BTreeMap<String, String>,
    ) -> BTreeSet<String> {
        let Some(here) = self.of(project) else {
            return BTreeSet::new();
        };
        let is_open = |pr: &LinkedPullRequest| !merged.contains_key(&pr.handle);
        self.awaited_for(here, number, here.linked(number), is_open)
    }

    /// Refuses a run start or a move that only a guess allows, or that only a guess keeps from the
    /// work item.
    pub fn check_guess(&self, project: i64, item: &WorkItem) -> Result<(), Failure> {
        let number = item.number;
        let own = self.own(project, item.clone());
        let can_start = own.can_start(Stage::Triage) || own.can_start(Stage::Verify);
        let Some(here) = self.of(project).filter(|_| can_start) else {
            return Ok(());
        };
        let linked = &item.pull_requests;
        let is_kept_out = !here.worktrees.contains(&number)
            && self.linked_elsewhere(here, number, linked).is_some();
        // A closed one that counts lets go of the work item, but changes nothing about its state.
        let matters = |pr: &LinkedPullRequest| is_kept_out || !pr.is_closed();
        let awaited = Vec::from_iter(self.awaited_for(here, number, linked, matters));
        if awaited.is_empty() {
            return Ok(());
        }
        let message = format!(
            "#{number} waits for the first good poll of {}: until then nobody knows whether a linked pull request counts for this project",
            awaited.join(", ")
        );
        Err(refuse(StatusCode::CONFLICT, message))
    }

    /// The project that a pull request holds the work item for, when none holds it for `here`.
    fn linked_elsewhere(
        &self,
        here: &Holder,
        number: i64,
        linked: &[LinkedPullRequest],
    ) -> Option<&Holder> {
        // Until `here` knows its repository, any of them can be its own.
        if here.repository.is_none() || linked.iter().any(|pr| here.has_repository_of(pr)) {
            return None;
        }
        let mut linked = linked.iter();
        linked.find_map(|pr| self.owner_besides(here, number, pr))
    }

    /// The project that keeps the work item out of `project`. `None` when nobody holds it, or when
    /// `project` holds it too.
    pub fn elsewhere(&self, project: i64, number: i64) -> Option<&Holder> {
        let here = self.of(project).filter(|here| !here.holds(number))?;
        let linked = here.linked(number);
        if linked.iter().any(|pr| here.has_repository_of(pr)) {
            return None;
        }
        self.other(project, |other| {
            other.tracker_url == here.tracker_url && other.holds(number)
        })
        .or_else(|| self.linked_elsewhere(here, number, linked))
    }

    /// The project that stops a run start or a move in `project`. Beside `elsewhere`, that is any
    /// other one with an unfinished run, also one that it left behind under its old Tracker URL.
    pub fn blocker(&self, project: i64, number: i64) -> Option<&Holder> {
        let here = self.of(project)?;
        self.other(project, |other| other.has_run(&here.tracker_url, number))
            .or_else(|| self.elsewhere(project, number))
    }

    /// For a run start and a move.
    pub fn check(&self, project: i64, number: i64) -> Result<(), Failure> {
        let found = self.of(project).zip(self.blocker(project, number));
        let Some((here, holder)) = found else {
            return Ok(());
        };
        let works_on_it = holder.worktrees.contains(&number);
        let works_on_it = works_on_it || holder.has_run(&here.tracker_url, number);
        Err(holder.refusal(number, works_on_it))
    }

    /// The part of `check` that a fresh read of the work item can change, for a run start whose own
    /// run, and later its worktree, would hold the work item there.
    pub fn check_links(&self, project: i64, item: &WorkItem) -> Result<(), Failure> {
        let here = self.of(project);
        let holder =
            here.and_then(|here| self.linked_elsewhere(here, item.number, &item.pull_requests));
        holder.map_or(Ok(()), |holder| Err(holder.refusal(item.number, false)))
    }

    pub fn has_worktree(&self, project: i64, number: i64) -> bool {
        let here = self.of(project);
        here.is_some_and(|here| here.worktrees.contains(&number))
    }

    /// The work item as `project` counts it: without the pull requests in the repositories of the
    /// other projects that list it.
    pub fn own(&self, project: i64, item: WorkItem) -> WorkItem {
        let Some(here) = self.of(project) else {
            return item;
        };
        let number = item.number;
        item.without_pull_requests(|pr| self.owner_besides(here, number, pr).is_some())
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

    /// A fresh read as `project` counts it, for a run start or a move that has begun. Locks as `own`.
    /// `had_worktree` is from before the start, which cuts one itself.
    pub fn own_unless_held(
        &self,
        project: i64,
        had_worktree: bool,
        item: &WorkItem,
    ) -> Result<WorkItem, Failure> {
        let polls = self.polls.lock().unwrap();
        let holds = self.holds(&polls);
        if !had_worktree {
            holds.check_links(project, item)?;
        }
        holds.check_guess(project, item)?;
        Ok(holds.own(project, item.clone()))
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
                listed: polls.get(&project.id).and_then(PollResult::linked),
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

    fn repo(name: &str) -> String {
        format!("https://github.com/acme/{name}")
    }

    fn pull_request(name: &str) -> LinkedPullRequest {
        LinkedPullRequest {
            url: format!("{}/pull/1", repo(name)),
            handle: String::new(),
            ids: None,
            status: PullRequestStatus::Published,
        }
    }

    #[test]
    fn a_pull_request_keeps_its_work_item_from_the_projects_of_other_repositories() {
        let all = Some(&[7][..]);
        for (case, linked, worktrees, repository, other, is_kept) in [
            (
                "its own",
                &["api", "web"][..],
                &[][..],
                Some("api"),
                (BOARD, all),
                false,
            ),
            (
                "only the other",
                &["tool", "web"],
                &[],
                Some("api"),
                (BOARD, all),
                true,
            ),
            (
                "no project",
                &["tool"],
                &[],
                Some("api"),
                (BOARD, all),
                false,
            ),
            (
                "a worktree here",
                &["web"],
                &[7],
                Some("api"),
                (BOARD, all),
                false,
            ),
            (
                "an unknown repository here",
                &["web"],
                &[],
                None,
                (BOARD, all),
                false,
            ),
            (
                "not polled yet",
                &["web"],
                &[],
                Some("api"),
                (BOARD, None),
                true,
            ),
            (
                "areas apart",
                &["web"],
                &[],
                Some("api"),
                (BOARD, Some(&[8])),
                false,
            ),
            (
                "another tracker",
                &["web"],
                &[],
                Some("api"),
                (OTHER, all),
                false,
            ),
        ] {
            let linked: Vec<_> = linked.iter().map(|name| pull_request(name)).collect();
            let listed = |numbers: &[i64]| numbers.iter().map(|n| (*n, vec![])).collect();
            let holds = Holds(vec![
                Holder {
                    repository: repository.map(repo),
                    listed: Some(BTreeMap::from([(7, linked)])),
                    ..holder(1, BOARD, &[], worktrees)
                },
                Holder {
                    repository: Some(repo("web")),
                    listed: other.1.map(listed),
                    ..holder(2, other.0, &[], &[])
                },
            ]);
            assert_eq!(holds.elsewhere(1, 7).is_some(), is_kept, "{case}");
            assert_eq!(holds.check(1, 7).is_err(), is_kept, "{case}");
        }
    }

    #[test]
    fn a_pull_request_counts_unless_another_project_of_its_repository_lists_the_work_item() {
        let project = |id, url, name: &str, listed: Option<&[i64]>| Holder {
            repository: Some(repo(name)),
            listed: listed.map(|numbers| numbers.iter().map(|n| (*n, vec![])).collect()),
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
    fn what_a_project_counts_is_a_guess_until_a_project_that_can_own_a_pull_request_was_polled() {
        let (none, seven, eight) = (None, Some(&[7][..]), Some(&[8][..]));
        for (case, here, others, awaited) in [
            ("not polled yet", seven, &[("web", none)][..], &["P2"][..]),
            ("listed there", seven, &[("web", seven)], &[]),
            ("areas apart", seven, &[("web", eight)], &[]),
            ("one of two", seven, &[("web", none), ("web", seven)], &[]),
            (
                "neither yet",
                seven,
                &[("web", none), ("web", eight)],
                &["P2"],
            ),
            (
                "two yet",
                seven,
                &[("web", none), ("web", none)],
                &["P2", "P3"],
            ),
            ("no linked one", seven, &[("tool", none)], &[]),
            ("the same repo", seven, &[("api", none)], &[]),
            ("a Hidden one", eight, &[("web", none)], &[]),
            ("alone", seven, &[], &[]),
        ] {
            let linked = || ["api", "web"].map(pull_request).to_vec();
            let project = |id, name: &str, listed: Option<&[i64]>| Holder {
                repository: Some(repo(name)),
                listed: listed.map(|numbers| numbers.iter().map(|n| (*n, linked())).collect()),
                ..holder(id, BOARD, &[], &[])
            };
            let others = (2..).zip(others);
            let others = others.map(|(id, (name, listed))| project(id, name, *listed));
            let mut holds = Holds(vec![project(1, "api", here)]);
            holds.0.extend(others);

            let found = holds.awaited(1, 7, &BTreeMap::new());
            assert_eq!(found.into_iter().collect::<Vec<_>>(), awaited, "{case}");
            let merged = BTreeMap::from([(pull_request("web").handle, "c1".into())]);
            assert_eq!(holds.awaited(1, 7, &merged), BTreeSet::new(), "{case}");
        }
    }

    #[test]
    fn a_start_or_a_move_waits_only_for_a_poll_that_can_change_what_the_dev_may_do() {
        use PullRequestStatus::{Closed, Draft, Published};
        let merged = || Closed {
            merged: Some("c1".into()),
        };
        let (mine, closed) = (Category::InProgress, Closed { merged: None });
        for (case, category, own, in_web, worktrees, is_polled, waits) in [
            ("open", mine, Some(&closed), Published, &[][..], false, true),
            ("a draft", mine, Some(&closed), Draft, &[], false, true),
            ("polled", mine, Some(&closed), Published, &[], true, false),
            ("merged", mine, Some(&closed), merged(), &[], false, false),
            ("held by it", mine, None, merged(), &[], false, true),
            ("a worktree", mine, None, merged(), &[7], false, false),
            ("both", mine, None, Published, &[7], false, true),
            (
                "in review",
                mine,
                Some(&Draft),
                Published,
                &[],
                false,
                false,
            ),
            (
                "done",
                Category::Completed,
                Some(&closed),
                Published,
                &[],
                false,
                false,
            ),
        ] {
            let linked = |name: &str, status: &PullRequestStatus| LinkedPullRequest {
                status: status.clone(),
                ..pull_request(name)
            };
            let own = own.map(|status| linked("api", status));
            let pull_requests: Vec<_> = own.into_iter().chain([linked("web", &in_web)]).collect();
            let item = derive_shown(Facts {
                number: 7,
                title: String::new(),
                url: String::new(),
                kind: String::new(),
                body: String::new(),
                body_format: Format::Markdown,
                labels: vec![],
                assignees: vec![],
                owner: Owner::Mine,
                category,
                pull_requests: pull_requests.clone(),
                place: None,
            });
            let listed = || Some(BTreeMap::from([(7, pull_requests.clone())]));
            let holds = Holds(vec![
                Holder {
                    repository: Some(repo("api")),
                    listed: listed(),
                    ..holder(1, BOARD, &[], worktrees)
                },
                Holder {
                    repository: Some(repo("web")),
                    listed: listed().filter(|_| is_polled),
                    ..holder(2, BOARD, &[], &[])
                },
            ]);

            assert_eq!(holds.check_guess(1, &item).is_err(), waits, "{case}");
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
            let name = |found: Option<&Holder>| found.map(|holder| holder.name.clone());
            let found = [holds.elsewhere(1, 7), holds.blocker(1, 7)].map(name);
            let expected = [elsewhere, blocker].map(|is_there| is_there.then(|| "P2".into()));
            assert_eq!(found, expected, "{case}");
        }
    }
}
