//! The live cases of Azure DevOps, on the scratch project of the dev.

use std::cell::Cell;

use tokio::sync::Mutex;

use super::*;
use crate::live::recording::{self, ORGANIZATION};
use crate::live::{
    MARK, can_write, finding, is_restored, names_to_check, reads_as_logged_out, replace_fixture,
    skipped, undone,
};
use crate::poll::Tracker;
use crate::projects::run_command;
use crate::stages::{Subject, triage_prompt};

const URL: &str = "AGENTS_FARM_LIVE_AZURE_URL";
const FIXTURE: &str = include_str!("../../fakes/fixtures/azure-poll.json");
/// Stands in for the name of the scratch project.
const PROJECT: &str = "agents-farm";

fn board() -> Option<Board> {
    let url = crate::live::place(URL)?;
    let scope = Scope {
        iteration: Iteration::Any,
        ..Scope::default()
    };
    let board = Board::of(&url, scope);
    let mut board = board.unwrap_or_else(|| panic!("{URL} is not an Azure DevOps project"));
    board.scope.area_path = board.project.clone();
    Some(board)
}

async fn work_items(board: &Board) -> Vec<WorkItem> {
    board.read(&[], None).await.unwrap()
}

/// One that a run start claims, moves and untags. An earlier case that left something behind makes it
/// unfit, so no case builds on that.
async fn seed() -> Option<(Board, WorkItem)> {
    if !can_write() {
        return None;
    }
    let board = board()?;
    let is_seed = |item: &WorkItem| {
        let is_proposed = place(item).is_ok_and(|at| at.category == Category::Proposed);
        let is_ready = item.can_start(Stage::Verify) && !item.ready_tags().is_empty();
        is_proposed && is_ready && item.owner == Owner::Unassigned
    };
    let seed = work_items(&board).await.into_iter().find(is_seed);
    if seed.is_none() {
        skipped("the scratch project has no unassigned, proposed work item with a ready tag");
    }
    Some((board, seed?))
}

async fn now(board: &Board, item: &WorkItem) -> Result<WorkItem, String> {
    let now = board.read_any(item.number).await?;
    now.ok_or_else(|| "it is gone".into())
}

#[tokio::test]
#[ignore = "live"]
async fn the_kinds_have_the_states_and_categories_that_the_fixture_shows() {
    let Some(board) = board() else { return };
    let recorded: Value = serde_json::from_str(FIXTURE).unwrap();
    let recorded: List<Kind> = serde_json::from_value(recorded["kinds"].clone()).unwrap();

    let read: List<Kind> = board.invoke("workItemTypes", &[], None).await.unwrap();

    let listed = |kinds: Vec<Kind>, kind: &str| -> Vec<String> {
        let kinds = states(kinds);
        let states = kinds.get(kind).into_iter().flatten();
        let state = |s: &KindState| format!("{}: {:?}", s.name, s.category);
        states.map(state).collect()
    };
    let kind = "Product Backlog Item";
    let (read, recorded) = (listed(read.value, kind), listed(recorded.value, kind));
    assert_eq!(read, recorded);
    assert!(read.iter().any(|state| state.ends_with("Removed")));
}

#[tokio::test]
#[ignore = "live"]
async fn a_poll_finds_my_work_items_the_linked_draft_and_markdown() {
    let Some(board) = board() else { return };

    let items = work_items(&board).await;

    let has = |fits: &dyn Fn(&WorkItem) -> bool| items.iter().any(fits);
    assert!(has(&|item| item.owner == Owner::Mine), "none is mine");
    assert!(
        has(&|item| item.open_pull_requests(true).next().is_some()),
        "none has a linked draft pull request"
    );
    assert!(
        has(&|item| json!(item)["bodyFormat"] == "markdown"),
        "none has a Markdown description"
    );
}

#[tokio::test]
#[ignore = "live"]
async fn a_linked_work_item_lists_its_related_ones_by_title() {
    let Some(board) = board() else { return };
    let is_linked =
        |item: &WorkItem| place(item).is_ok_and(|at| at.links.iter().any(|link| link.is_here));
    let Some(item) = work_items(&board).await.into_iter().find(is_linked) else {
        return skipped("no work item of the scratch project links to another one");
    };

    let related = board.related(&item).await.unwrap();

    let mut items = related.iter().flat_map(|kind| &kind.items);
    assert!(items.any(|item| item.title.is_some() && item.state.is_some()));
}

#[tokio::test]
#[ignore = "live"]
async fn a_query_knows_the_current_iteration() {
    let Some(mut board) = board() else { return };
    board.scope.iteration = Iteration::Current;
    board.read(&[], None).await.unwrap();
}

#[tokio::test]
#[ignore = "live"]
async fn the_auth_check_passes_and_names_a_missing_repo() {
    let Some(board) = board() else { return };
    let repo = |name: &str| Repo {
        organization: board.organization.clone(),
        project: board.project.clone(),
        name: name.into(),
    };
    assert_eq!(auth_check(&board, &repo(&board.project)).await.0, None);
    let warning = auth_check(&board, &repo(MARK)).await.0.unwrap();
    assert!(warning.starts_with("Auth check failed for the repo"));
}

#[tokio::test]
#[ignore = "live"]
async fn whether_the_time_of_day_counts_in_a_changed_date() {
    let Some(board) = board() else { return };
    let id = board.page("", 0, 1).await.unwrap()[0];
    let body = json!({"ids": [id], "fields": ["System.ChangedDate"]});
    let read: List<Value> = board
        .invoke("workItemsBatch", &[], Some(body))
        .await
        .unwrap();
    let changed = read.value[0]["fields"]["System.ChangedDate"].clone();
    // Both probes are in the minute of the change, which is one day in every time zone.
    let minute = changed.as_str().unwrap()[..16].to_string();
    let since = async |seconds: &str| {
        let date = format!("{minute}:{seconds}Z");
        let more = format!(" AND [System.Id] = {id} AND [System.ChangedDate] >= '{date}'");
        board.page(&more, 0, 1).await
    };

    let probes = (since("00").await, since("59.999").await);

    finding(&match probes {
        (Ok(before), Ok(after)) if before == [id] => match after.is_empty() {
            true => "the time of day in a ChangedDate counts".into(),
            false => "the time of day in a ChangedDate does not count".into(),
        },
        unclear => format!("it is not clear whether the time in a ChangedDate counts: {unclear:?}"),
    });
}

#[tokio::test]
#[ignore = "live"]
async fn a_completed_pull_request_keeps_its_last_commit_after_its_branch_is_gone() {
    let Some(board) = board() else { return };
    let mut args = vec!["repos", "pr", "list", "--status", "completed"];
    args.extend(["--project", &board.project]);
    let completed: Vec<Value> = az(&board.organization, &args, None).await.unwrap();
    let mut checked = 0;
    for pr in &completed {
        let branch = pr["sourceRefName"].as_str().unwrap();
        let repo = pr["repository"]["id"].as_str().unwrap();
        let filter = branch.trim_start_matches("refs/");
        let mut args = vec!["repos", "ref", "list", "--repository", repo];
        args.extend(["--filter", filter, "--project", &board.project]);
        let refs: Vec<Value> = az(&board.organization, &args, None).await.unwrap();
        if refs.iter().any(|found| found["name"] == branch) {
            continue;
        }
        let head = board
            .merged(&pr["pullRequestId"].to_string())
            .await
            .unwrap();
        assert!(head.is_some(), "it has no lastMergeSourceCommit any more");
        checked += 1;
    }
    if checked == 0 {
        skipped("the scratch project has no completed pull request whose branch is deleted");
    }
}

#[tokio::test]
#[ignore = "live"]
async fn a_login_error_is_told_from_another_failure() {
    let Some(mut board) = board() else { return };
    let organization = organization_url(&board.organization);
    let project = format!("project={}", board.project);
    let mut show = vec!["extension", "show", "--name", "azure-devops"];
    show.extend(["--query", "path", "-o", "tsv"]);
    let extension = run_command("az", &show).await.unwrap();
    let extensions = std::path::Path::new(extension.trim()).parent().unwrap();
    let extensions = format!("AZURE_EXTENSION_DIR={}", extensions.display());
    // The extension tries the login of `az login` before the token, and this folder holds none.
    let none = tempfile::tempdir().unwrap();
    let no_login = format!("AZURE_CONFIG_DIR={}", none.path().display());
    let mut args = vec![&*no_login, &extensions, "AZURE_DEVOPS_EXT_PAT=not-a-token"];
    args.extend(["az", "devops", "invoke"]);
    args.extend(["--area", "wit", "--resource", "workItemTypes"]);
    args.extend(["--api-version", "7.1", "--route-parameters", &project]);
    args.extend(["--org", &organization, "--detect", "false", "-o", "json"]);

    let logged_out = run_command("env", &args).await.unwrap_err();
    board.scope.area_path = format!("{}\\{MARK}", board.project);
    let no_such_area = board.read(&[], None).await.err().unwrap();

    assert!(reads_as_logged_out(&logged_out), "{logged_out}");
    assert!(!reads_as_logged_out(&no_such_area), "{no_such_area}");
}

#[tokio::test]
#[ignore = "live"]
async fn a_run_start_claims_moves_and_untags_and_its_undo_takes_all_of_it_back() {
    let Some((board, seed)) = seed().await else {
        return;
    };
    let written = Mutex::new(StartWrites::default());
    let case = async {
        let mut written = written.lock().await;
        board
            .start_writes(&seed, Stage::Verify, &mut written, |w| Some(w.clone()))
            .await
            .unwrap();
        let now = now(&board, &seed).await.unwrap();
        assert!(now.owner == Owner::Mine, "the claim is missing");
        assert_eq!(now.ready_tags(), [""; 0]);
        let state = Some(&place(&now).unwrap().state);
        assert_eq!(state, place(&seed).unwrap().first_in_progress.as_ref());
    };
    let undo = async {
        board
            .undo_start(seed.number, &*written.lock().await)
            .await?;
        is_restored(&seed, &now(&board, &seed).await?)
    };
    let writes = format!("the claim, the state and the tags of {}", seed.url);
    undone(&writes, case, undo).await;
}

#[tokio::test]
#[ignore = "live"]
async fn a_refused_state_leaves_the_work_item_as_it_was() {
    let Some((board, seed)) = seed().await else {
        return;
    };
    let mut wrong = seed.clone();
    wrong.place.as_mut().unwrap().first_in_progress = Some(MARK.into());
    let written = Mutex::new(StartWrites::default());
    let case = async {
        let mut written = written.lock().await;
        let started = board
            .start_writes(&wrong, Stage::Verify, &mut written, |w| Some(w.clone()))
            .await;
        let refused = started.unwrap_err();
        assert!(refused.contains(MARK), "{refused}");
        let now = now(&board, &seed).await.unwrap();
        assert_eq!(place(&now).unwrap().rev, place(&seed).unwrap().rev);
    };
    let undo = async {
        board
            .undo_start(seed.number, &*written.lock().await)
            .await?;
        is_restored(&seed, &now(&board, &seed).await?)
    };
    undone(&format!("the claim of {}", seed.url), case, undo).await;
}

#[tokio::test]
#[ignore = "live"]
async fn an_old_revision_is_refused_and_tags_are_added_by_add_and_removed_by_replace() {
    let Some((board, seed)) = seed().await else {
        return;
    };
    let tries = Cell::new(0);
    let case = async {
        let mut old = seed.clone();
        old.place.as_mut().unwrap().rev -= 1;
        let add = |_: &WorkItem| {
            tries.set(tries.get() + 1);
            Some(vec![set("System.Tags", MARK)])
        };
        board.patch(old, add).await.unwrap();
        assert_eq!(tries.get(), 2, "the old revision was not refused");
        let now = now(&board, &seed).await.unwrap();
        assert!(now.has_label(MARK), "the tag is missing");
        let mut kept = seed.labels.iter();
        assert!(kept.all(|tag| now.has_label(tag)), "`add` took a tag away");
    };
    let undo = async {
        let untag = |item: &WorkItem| Some(vec![set_tags(tags_without(item, &[MARK]))]);
        board.patch(now(&board, &seed).await?, untag).await?;
        is_restored(&seed, &now(&board, &seed).await?)
    };
    let writes = format!("the tag {MARK} on {}", seed.url);
    undone(&writes, case, undo).await;
}

/// The command that the triage prompt gives an agent for its comment, with `text` filled in.
fn comment_command(board: &Board, number: i64, text: &str) -> String {
    let tracker = Tracker::AzureDevOps(board.clone());
    let prompt = triage_prompt(&Subject {
        tracker: &tracker,
        number,
    });
    let start = prompt.rfind("az devops invoke --area wit --resource comments");
    let command = &prompt[start.unwrap()..];
    let end = command.find("\nJSON\n").unwrap() + "\nJSON\n".len();
    command[..end].replace("<Markdown as a JSON string>", text)
}

#[test]
fn the_comment_command_is_cut_whole_out_of_the_prompt() {
    let url = "https://dev.azure.com/acme/agents-farm";
    let board = Board::of(url, Scope::default()).unwrap();

    let command = comment_command(&board, 7, "**Hi**");

    let lines: Vec<&str> = command.lines().collect();
    assert!(lines[0].contains("workItemId=7 --query-parameters format=markdown"));
    assert!(lines[0].ends_with("<<'JSON'"), "{command}");
    assert_eq!(lines[1..], [r#"{"text": "**Hi**"}"#, "JSON"]);
}

#[tokio::test]
#[ignore = "live"]
async fn the_comment_command_of_the_triage_prompt_posts_markdown() {
    let Some((board, seed)) = seed().await else {
        return;
    };
    let project = format!("project={}", board.project);
    let number = format!("workItemId={}", seed.number);
    let mut args = vec!["devops", "invoke", "--area", "wit", "--resource"];
    args.extend(["comments", "--api-version", "7.1-preview"]);
    args.extend(["--route-parameters", &project, &number]);
    let posted = async || -> Result<Vec<Value>, String> {
        let read: Value = az(&board.organization, &args, None).await?;
        let comments = read["comments"].as_array().cloned().unwrap_or_default();
        let is_ours = |c: &Value| c["text"].as_str().is_some_and(|text| text.contains(MARK));
        Ok(comments.into_iter().filter(is_ours).collect())
    };
    let case = async {
        let command = comment_command(&board, seed.number, &format!("**{MARK}**"));
        run_command("bash", &["-c", &command]).await.unwrap();
        let posted = posted().await.unwrap();
        assert_eq!(posted.len(), 1);
        assert_eq!(posted[0]["format"], "markdown");
    };
    let undo = async {
        let organization = organization_url(&board.organization);
        for comment in posted().await? {
            let id = format!("commentId={}", comment["id"]);
            let mut args = args.clone();
            args.extend([&*id, "--http-method", "DELETE"]);
            args.extend(["--org", &organization, "--detect", "false"]);
            run_command("az", &args).await?;
        }
        let left = posted().await?.len();
        (left == 0)
            .then_some(())
            .ok_or(format!("{left} comments are still there"))
    };
    let writes = format!("a comment with {MARK} on {}", seed.url);
    undone(&writes, case, undo).await;
}

#[tokio::test]
#[ignore = "live"]
async fn a_linked_draft_has_an_unresolved_review_thread() {
    let Some(board) = board() else { return };
    let items = work_items(&board).await;
    let mut drafts = items.iter().flat_map(|item| {
        let ids = item.open_pull_requests(true);
        ids.map(move |id| (item, id))
    });
    let Some((item, draft)) = drafts.next() else {
        return skipped("the scratch project has no linked draft pull request");
    };
    let repo = format!("{}/_git/{}", board.url(), encoded(&board.project));
    let link = format!("{repo}/pullrequest/{draft}");

    let threads = board.threads(item, &link, &repo).await.unwrap();

    let threads = threads.expect("the draft is an open pull request of the work item");
    let is_whole = |t: &Thread| t.file.is_some() && !t.comments.is_empty();
    assert!(
        threads.iter().any(is_whole),
        "{link} has no active thread on a file"
    );
}

/// The repo of the scratch project, which has the project's name.
fn repo_of(board: &Board) -> Repo {
    Repo {
        organization: board.organization.clone(),
        project: board.project.clone(),
        name: board.project.clone(),
    }
}

#[tokio::test]
#[ignore = "live"]
async fn a_pull_request_link_names_its_repo_by_the_id_that_the_repo_has() {
    let Some(board) = board() else { return };
    let items = work_items(&board).await;
    let drafts = items.iter().flat_map(|item| &item.pull_requests);
    let mut drafts = drafts.filter(|pr| pr.status == PullRequestStatus::Draft);
    let Some(draft) = drafts.next() else {
        return skipped("the scratch project has no linked draft pull request");
    };

    let id = repo_of(&board).id().await.unwrap();

    assert!(id.eq_ignore_ascii_case(draft.repository()));
}

async fn invoke(repo: &Repo, draft: &str, resource: &str, more: &[&str]) -> Result<Value, String> {
    let organization = organization_url(&repo.organization);
    let route = [
        format!("project={}", repo.project),
        format!("repositoryId={}", repo.name),
        format!("pullRequestId={draft}"),
    ];
    let mut args = vec!["devops", "invoke", "--area", "git", "--resource", resource];
    args.extend(["--api-version", "7.1", "--route-parameters"]);
    args.extend(route.iter().map(String::as_str));
    args.extend(more);
    args.extend(["--org", &organization, "--detect", "false", "-o", "json"]);
    let out = run_command("az", &args).await?;
    // A delete answers with nothing.
    Ok(serde_json::from_str(&out).unwrap_or_default())
}

/// The entries of an answer with our mark in `text`, so an undo never takes what someone else wrote.
fn ours(mut read: Value, text: &str) -> Result<Vec<Value>, String> {
    let all = read["value"].as_array_mut().map(std::mem::take);
    let all = all.ok_or("the answer has no list")?;
    let has_mark = |entry: &Value| {
        let text = entry.pointer(text).and_then(Value::as_str);
        text.is_some_and(|text| text.contains(MARK))
    };
    Ok(all.into_iter().filter(has_mark).collect())
}

#[tokio::test]
#[ignore = "live"]
async fn a_reply_goes_into_a_thread_of_a_linked_draft_and_leaves_it_active() {
    if !can_write() {
        return;
    }
    let Some(board) = board() else { return };
    let items = work_items(&board).await;
    let mut drafts = items.iter().flat_map(|item| {
        let ids = item.open_pull_requests(true);
        ids.map(move |id| (item, id))
    });
    let Some((item, draft)) = drafts.next() else {
        return skipped("the scratch project has no linked draft pull request");
    };
    let repo = repo_of(&board);
    let link = format!("{}/pullrequest/{draft}", repo.url());
    let threads = async || {
        let threads = board.threads(item, &link, &repo.url()).await;
        threads.unwrap().unwrap()
    };
    let thread = threads().await.remove(0).id;
    let text = format!("{MARK} `code` \"$(id)\"\n\n- a list");
    let in_thread = format!("threadId={thread}");
    let comments = "pullRequestThreadComments";
    let replies = async || {
        ours(
            invoke(&repo, draft, comments, &[&in_thread]).await?,
            "/content",
        )
    };
    let case = async {
        let number = draft.parse().unwrap();
        assert_eq!(repo.reply(number, &thread, &text).await, Ok(true));
        assert_eq!(replies().await.unwrap().len(), 1);
        let now = threads().await.into_iter().find(|now| now.id == thread);
        let last = now.expect("the thread is still active").comments.pop();
        assert_eq!(last.unwrap().body, text);
    };
    let undo = async {
        for reply in replies().await? {
            let comment = format!("commentId={}", reply["id"]);
            let comment = [&*in_thread, &comment, "--http-method", "DELETE"];
            invoke(&repo, draft, comments, &comment).await?;
        }
        let left = replies().await?.len();
        (left == 0)
            .then_some(())
            .ok_or(format!("{left} replies are still there"))
    };
    let writes = format!("a reply with {MARK} in thread {thread} of pull request {draft}");
    undone(&writes, case, undo).await;
}

#[tokio::test]
#[ignore = "live"]
async fn a_clip_is_attached_and_linked_from_a_closed_thread() {
    if !can_write() {
        return;
    }
    let Some(board) = board() else { return };
    let items = work_items(&board).await;
    let mut drafts = items.iter().flat_map(|item| item.open_pull_requests(true));
    let Some(draft) = drafts.next() else {
        return skipped("the scratch project has no linked draft pull request");
    };
    let repo = repo_of(&board);
    let invoke = async |resource: &str, more: &[&str]| invoke(&repo, draft, resource, more).await;
    let threads = async || {
        let read = invoke("pullRequestThreads", &[]).await?;
        ours(read, "/comments/0/content")
    };
    let attachments = async || {
        let read = invoke("pullRequestAttachments", &[]).await?;
        ours(read, "/displayName")
    };
    let name = format!("{MARK}.webm");
    let case = async {
        let number = draft.parse().unwrap();
        let clip = crate::live::clip();
        let posted = repo.post_clip(number, MARK, &clip, &name).await;
        posted.unwrap().unwrap();
        let threads = threads().await.unwrap();
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0]["status"], "closed");
        assert_eq!(attachments().await.unwrap().len(), 1);
    };
    let undo = async {
        for thread in threads().await? {
            let thread = format!("threadId={}", thread["id"]);
            let comment = [&*thread, "commentId=1", "--http-method", "DELETE"];
            invoke("pullRequestThreadComments", &comment).await?;
        }
        if !attachments().await?.is_empty() {
            let file = format!("fileName={name}");
            let file = [&*file, "--http-method", "DELETE"];
            invoke("pullRequestAttachments", &file).await?;
        }
        let left = threads().await?.len() + attachments().await?.len();
        (left == 0)
            .then_some(())
            .ok_or(format!("{left} of the two are still there"))
    };
    let writes = format!("a thread and an attachment with {MARK} on pull request {draft}");
    undone(&writes, case, undo).await;
}

/// The numbers of `list` with those that the committed fixture has in their place, since the tests
/// lean on them.
fn renumbered(list: &Value, committed: &Value, key: &str) -> Result<BTreeMap<i64, i64>, String> {
    let numbers = |list: &Value| -> BTreeSet<i64> {
        let list = list.as_array().into_iter().flatten();
        list.filter_map(|entry| entry[key].as_i64()).collect()
    };
    let (read, committed) = (numbers(list), numbers(committed));
    if read.len() != committed.len() {
        return Err(format!(
            "the scratch project gave {} entries with a {key} and the tests need {}",
            read.len(),
            committed.len()
        ));
    }
    Ok(read.into_iter().zip(committed).collect())
}

/// Only what the host reads, so nothing else of the account gets into the fixture.
fn recorded(kinds: &Value, mine: &[i64], items: &Value, prs: &Value) -> Result<Value, String> {
    const FIELDS: [&str; 6] = [
        "System.WorkItemType",
        "System.State",
        "System.Title",
        "System.Tags",
        DESCRIPTION,
        REPRO_STEPS,
    ];
    let committed: Value = serde_json::from_str(FIXTURE).unwrap();
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let item_numbers = renumbered(&items["value"], &committed["items"]["value"], "id")?;
    let pr_numbers = renumbered(prs, &committed["prs"], "pullRequestId")?;
    let item = |item: Value| {
        let mut fields = recording::only(&item["fields"], &FIELDS);
        if item["fields"]["System.AssignedTo"].is_object() {
            fields["System.AssignedTo"] = json!({"displayName": "Dev One"});
        }
        let relations = list(&item["relations"]).into_iter().filter_map(|link| {
            let url = link["url"].as_str()?.to_lowercase();
            let (path, number) = url.rsplit_once("%2f")?;
            let path = path.strip_prefix("vstfs:///git/pullrequestid/")?;
            let number = pr_numbers.get(&number.parse().ok()?)?;
            let url = format!("vstfs:///Git/PullRequestId/{path}%2f{number}");
            Some(json!({"rel": "ArtifactLink", "url": url}))
        });
        json!({
            "id": item["id"].as_i64().map(|id| item_numbers[&id]),
            "rev": item["rev"],
            "fields": fields,
            "relations": relations.collect::<Vec<_>>(),
            "multilineFieldsFormat": recording::only(&item["multilineFieldsFormat"], &FIELDS),
        })
    };
    let kind = |kind: Value| {
        let states = list(&kind["states"]).into_iter();
        let states = states.map(|state| recording::only(&state, &["name", "category"]));
        json!({"name": kind["name"], "states": states.collect::<Vec<_>>()})
    };
    let pr = |pr: Value| {
        let number = pr["pullRequestId"].as_i64().map(|id| pr_numbers[&id]);
        json!({"pullRequestId": number, "isDraft": pr["isDraft"]})
    };
    let mine = mine.iter().filter_map(|id| item_numbers.get(id));
    let mine: Vec<Value> = mine.map(|id| json!({ "id": id })).collect();
    Ok(json!({
        "items": {"value": list(&items["value"]).into_iter().map(item).collect::<Vec<_>>()},
        "kinds": {"value": list(&kinds["value"]).into_iter().map(kind).collect::<Vec<_>>()},
        "mine": {"workItems": mine},
        "prs": list(prs).into_iter().map(pr).collect::<Vec<_>>(),
    }))
}

/// As the fixture is written: names replaced, and each GUID by a number.
fn as_fixture(mut recorded: Value, board: &Board) -> String {
    let encoded_project = encoded(&board.project);
    let names = [
        (board.organization.clone(), ORGANIZATION.into()),
        (board.project.clone(), PROJECT.into()),
        (encoded_project, PROJECT.into()),
    ];
    recording::clean(&mut recorded, &names);
    let text = serde_json::to_string_pretty(&recorded).unwrap() + "\n";
    recording::with_numbered_ids(&text)
}

#[test]
fn a_recorded_poll_holds_only_what_the_host_reads_under_the_numbers_of_the_fixture() {
    let committed: Value = serde_json::from_str(FIXTURE).unwrap();
    let mut read = committed.clone();
    let real = |n: &Value| json!(n.as_i64().unwrap() + 700);
    for item in read["items"]["value"].as_array_mut().unwrap() {
        item["id"] = real(&item["id"]);
        item["fields"]["System.AssignedTo"] = json!({"displayName": "Ann Lee",
            "uniqueName": "ann@globex.com", "descriptor": "aad.c2VjcmV0"});
        item["fields"]["Custom.Client"] = "Initech".into();
        item["fields"]["System.Title"] = "Ask ann@globex.com of Globex about /Users/ann/x".into();
        item["_links"] = json!({"self": "https://dev.azure.com/Globex/Barn"});
        for link in item["relations"].as_array_mut().into_iter().flatten() {
            let url = link["url"].as_str().unwrap();
            if let Some((path, number)) = url.rsplit_once("%2f") {
                let number: i64 = number.parse().unwrap();
                let path = path.replace("00000000", "ABCDEF01");
                link["url"] = format!("{path}%2F{}", number + 700).into();
            }
        }
    }
    for pr in read["prs"].as_array_mut().unwrap() {
        pr["pullRequestId"] = real(&pr["pullRequestId"]);
    }
    let board = Board::of("https://dev.azure.com/Globex/Barn", Scope::default()).unwrap();

    let new = recorded(&read["kinds"], &[702], &read["items"], &read["prs"]).unwrap();
    let text = as_fixture(new, &board);

    let private = ["Globex", "Barn", "Initech", "Ann Lee", "abcdef01"].map(String::from);
    assert_eq!(recording::leaks(&text, &private), [""; 0], "{text}");
    let new: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(new["mine"]["workItems"], json!([{"id": 2}]));
    let host_reads = |list: &Value| -> Vec<Value> {
        let list: List<Item> = serde_json::from_value(list.clone()).unwrap();
        let items = list.value.iter();
        items
            .map(|item| json!([item.id, item.fields.state, item.pull_requests()]))
            .collect()
    };
    assert_eq!(host_reads(&new["items"]), host_reads(&committed["items"]));

    let one_less = json!({"value": read["items"]["value"].as_array().unwrap()[1..]});
    let refused = recorded(&read["kinds"], &[], &one_less, &read["prs"]).unwrap_err();
    assert!(refused.contains("11 entries"), "{refused}");
}

#[tokio::test]
#[ignore = "live"]
async fn refresh_the_azure_devops_poll() {
    let mut private_names = names_to_check();
    let Some(mut board) = board() else { return };
    board.scope.area_path = format!("{}\\Greenhouse", board.project);
    board.scope.iteration = Iteration::Under(format!("{}\\Sprint 1", board.project));
    let scope = board.in_scope(&[]);
    let ids = board.ids(&scope).await.unwrap();
    let of_me = format!("{scope} AND [System.AssignedTo] = @Me");
    let mine = board.ids(&of_me).await.unwrap();
    let kinds: Value = board.invoke("workItemTypes", &[], None).await.unwrap();
    let body = json!({"ids": ids, "$expand": "relations", "errorPolicy": "omit"});
    let items: Value = board
        .invoke("workItemsBatch", &[], Some(body))
        .await
        .unwrap();
    let mut args = vec!["repos", "pr", "list", "--project", &board.project];
    args.extend(["--status", "active", "--top", "100"]);
    let prs: Value = az(&board.organization, &args, None).await.unwrap();

    let recorded = recorded(&kinds, &mine, &items, &prs).unwrap_or_else(|e| panic!("{e}"));

    for (name, instead) in [
        (&board.organization, ORGANIZATION),
        (&board.project, PROJECT),
    ] {
        if !name.eq_ignore_ascii_case(instead) {
            private_names.push(name.clone());
        }
    }
    let text = as_fixture(recorded, &board);
    replace_fixture("azure-poll.json", &text, &private_names);
}
