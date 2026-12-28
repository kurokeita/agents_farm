//! The live cases of GitHub, on this repository's own issues. Only the standing issue is written to.

use tokio::process::Command;
use tokio::sync::Mutex;

use super::*;
use crate::live::recording::{self, OWNER};
use crate::live::{
    MARK, can_write, finding, is_restored, names_to_check, place, reads_as_logged_out,
    replace_fixture, require_opt_in, skipped, undone,
};
use crate::projects::{auth_check, run_command};
use crate::work_items::RelatedItem;

const URL: &str = "https://github.com/kurokeita/agents_farm";
/// The tests lean on the issues up to this one.
const LAST_ISSUE: i64 = 45;
const TRACKING_ISSUE: i64 = 35;

fn repo() -> Repo {
    require_opt_in();
    Repo::of(URL).unwrap()
}

/// Refuses an issue that does not link the standing draft, so a wrong number is never written to.
async fn standing_issue() -> Option<WorkItem> {
    let issue = place("AGENTS_FARM_LIVE_GITHUB_ISSUE")?;
    let pull_request = place("AGENTS_FARM_LIVE_GITHUB_PULL_REQUEST")?;
    let number = issue.parse().expect("the issue is a number");
    let item = derive_shown(repo().read_issue(number).await.unwrap());
    let draft = format!("{URL}/pull/{pull_request}");
    assert!(
        item.open_pull_requests(true).any(|url| url == draft),
        "issue {number} does not list {draft} as a draft that closes it"
    );
    Some(item)
}

#[tokio::test]
#[ignore = "live"]
async fn an_issue_lists_the_draft_that_closes_it() {
    standing_issue().await;
}

#[tokio::test]
#[ignore = "live"]
async fn the_standing_draft_has_an_unresolved_review_thread() {
    let Some(item) = standing_issue().await else {
        return;
    };
    let draft = place("AGENTS_FARM_LIVE_GITHUB_PULL_REQUEST").unwrap();
    let link = format!("{URL}/pull/{draft}");

    let threads = repo().threads(&item, &link).await.unwrap();

    let threads = threads.expect("the draft is an open pull request of the issue");
    let is_whole = |t: &Thread| t.file.is_some() && !t.comments.is_empty();
    assert!(
        threads.iter().any(is_whole),
        "{link} has no unresolved thread on a file"
    );
}

#[tokio::test]
#[ignore = "live"]
async fn the_tracking_issue_lists_its_sub_issues() {
    let related = repo().related(TRACKING_ISSUE).await.unwrap();

    let sub_issues = related.iter().find(|r| r.kind == "Sub-issues");
    let sub_issues = sub_issues.expect("the tracking issue has sub-issues");
    assert!(sub_issues.items.iter().any(|item| item.closed));
    let is_ours = |item: &RelatedItem| item.url == format!("{URL}/issues/{}", item.number);
    assert!(sub_issues.items.iter().all(is_ours));
}

#[tokio::test]
#[ignore = "live"]
async fn the_auth_check_passes() {
    let path = repo().path();
    assert_eq!(auth_check(&path, &path).await, None);
}

#[tokio::test]
#[ignore = "live"]
async fn a_run_start_claims_and_untags_and_its_undo_takes_both_back() {
    if !can_write() {
        return;
    }
    let Some(seed) = standing_issue().await else {
        return;
    };
    assert!(
        seed.owner == Owner::Unassigned && !seed.ready_tags().is_empty() && !seed.is_done(),
        "{} has to be open and unassigned, with the label ready-for-agent",
        seed.url
    );
    let repo = repo();
    let now = async || repo.read_issue(seed.number).await.map(derive_shown);
    let written = Mutex::new(StartWrites::default());
    let case = async {
        let mut written = written.lock().await;
        // As if both went through: an edit that fails can have done so all the same.
        *written = Tracker::GitHub(repo.clone())
            .plan_writes(&seed, Stage::Verify)
            .unwrap();
        repo.start_writes(&seed, &mut written).await.unwrap();
        let now = now().await.unwrap();
        assert!(now.owner == Owner::Mine, "the claim is missing");
        assert_eq!(now.ready_tags(), [""; 0]);
    };
    let undo = async {
        repo.undo_start(seed.number, &*written.lock().await).await?;
        is_restored(&seed, &now().await?)
    };
    let writes = format!("the claim and the labels of {}", seed.url);
    undone(&writes, case, undo).await;
}

/// The ids of the comments with our mark on a pull request: `issues` for its own, `pulls` for those in
/// its review threads.
async fn posted(of: &str, draft: &str) -> Result<Vec<String>, String> {
    let list = format!("repos/{}/{of}/{draft}/comments", repo().path());
    let ours = format!(".[] | select(.body | contains(\"{MARK}\")) | .id");
    let read = gh(&["api", "--paginate", &list, "--jq", &ours]).await?;
    Ok(read.lines().map(String::from).collect())
}

async fn take_back(of: &str, draft: &str) -> Result<(), String> {
    for id in posted(of, draft).await? {
        let comment = format!("repos/{}/{of}/comments/{id}", repo().path());
        write(&["api", "--method", "DELETE", &comment]).await?;
    }
    let left = posted(of, draft).await?.len();
    (left == 0)
        .then_some(())
        .ok_or(format!("{left} comments are still there"))
}

/// GitHub keeps the uploaded file itself, which no `gh` command deletes.
#[tokio::test]
#[ignore = "live"]
async fn a_clip_goes_on_the_standing_draft_as_one_comment() {
    if !can_write() || standing_issue().await.is_none() {
        return;
    }
    let draft = place("AGENTS_FARM_LIVE_GITHUB_PULL_REQUEST").unwrap();
    let case = async {
        let clip = crate::live::clip();
        let number = draft.parse().unwrap();
        repo().post_clip(number, MARK, &clip).await.unwrap();
        assert_eq!(posted("issues", &draft).await.unwrap().len(), 1);
    };
    let writes = format!("a comment with {MARK} on {URL}/pull/{draft}");
    undone(&writes, case, take_back("issues", &draft)).await;
}

#[tokio::test]
#[ignore = "live"]
async fn a_reply_goes_into_a_thread_of_the_standing_draft_and_leaves_it_open() {
    if !can_write() {
        return;
    }
    let Some(item) = standing_issue().await else {
        return;
    };
    let draft = place("AGENTS_FARM_LIVE_GITHUB_PULL_REQUEST").unwrap();
    let link = format!("{URL}/pull/{draft}");
    let reviews = format!("repos/{}/pulls/{draft}/reviews", repo().path());
    let pending = ".[] | select(.state == \"PENDING\") | .id";
    let pending = gh(&["api", "--paginate", &reviews, "--jq", pending]).await;
    if !pending.unwrap().is_empty() {
        // The reply could land in it, where the undo does not find it.
        return skipped("you have a pending review on the standing draft");
    }
    let threads = async || repo().threads(&item, &link).await.unwrap().unwrap();
    let thread = threads().await.remove(0).id;
    let text = format!("{MARK} `code` \"$(id)\"\n\n- a list");
    let case = async {
        assert_eq!(reply(&thread, &text).await, Ok(true));
        assert_eq!(posted("pulls", &draft).await.unwrap().len(), 1);
        let now = threads().await.into_iter().find(|now| now.id == thread);
        let last = now.expect("the thread is still unresolved").comments.pop();
        assert_eq!(last.unwrap().body, text);
    };
    let writes = format!("a reply with {MARK} in a review thread of {link}");
    undone(&writes, case, take_back("pulls", &draft)).await;
}

/// The APIs that a `gh` command called.
fn apis(debug_output: &str) -> BTreeSet<&'static str> {
    let requests = debug_output
        .lines()
        .filter_map(|line| line.trim().strip_prefix("* Request to "));
    let api = |url: &str| match url {
        url if url.contains("/graphql") => "GraphQL",
        url if url.contains("/search/") => "Search",
        _ => "REST",
    };
    requests.map(api).collect()
}

#[test]
fn the_api_of_each_request_is_read_from_the_debug_output() {
    let output = "* Request at 2026-12-25 10:00:00\n* Request to https://api.github.com/graphql\n\
        > POST /graphql HTTP/1.1\n* Request to https://api.github.com/search/issues?q=x\n\
        * Request to https://api.github.com/repos/acme/widgets\n";
    assert_eq!(apis(output), ["GraphQL", "REST", "Search"].into());
    assert!(apis("").is_empty());
}

#[tokio::test]
#[ignore = "live"]
async fn which_api_each_gh_command_calls() {
    let path = repo().path();
    let list = ["issue", "list", "--repo", &path, "--limit", "1"];
    let mut commands = vec![
        [&list[..], &["--json", "number"]].concat(),
        [&list[..], &["--search", "poll", "--json", "number"]].concat(),
        vec!["repo", "view", &path, "--json", "nameWithOwner"],
    ];
    // It takes the dev off an issue that nobody has, so it changes nothing.
    let item = if can_write() {
        standing_issue().await
    } else {
        None
    };
    let number = item
        .filter(|item| item.owner == Owner::Unassigned)
        .map(|item| item.number.to_string());
    if let Some(number) = &number {
        let edit = ["issue", "edit", number, "--repo", &path];
        commands.push([&edit[..], RELEASE].concat());
    }
    for args in commands {
        let mut gh = Command::new("gh");
        let out = gh.args(&args).env("GH_DEBUG", "api").output().await;
        let out = out.unwrap();
        // Never the output itself: it holds every header.
        assert!(out.status.success(), "gh {} failed", args[..2].join(" "));
        let output = String::from_utf8_lossy(&out.stderr);
        let apis = apis(&output);
        assert!(!apis.is_empty(), "gh shows no requests any more");
        let searches = args.contains(&"--search");
        let command = [&args[..2], if searches { &["--search"] } else { &[] }].concat();
        finding(&format!("gh {} calls {apis:?}", command.join(" ")));
    }
}

#[tokio::test]
#[ignore = "live"]
async fn how_gh_api_reports_a_304() {
    let path = format!("repos/{}/issues/1", repo().path());
    let first = gh(&["api", "-i", &path]).await.unwrap();
    let tag = first.lines().find_map(|line| {
        line.to_lowercase()
            .starts_with("etag: ")
            .then(|| &line[6..])
    });
    let header = format!("If-None-Match: {}", tag.expect("an ETag").trim());

    let args = ["api", "-i", &path, "-H", &header];
    let out = Command::new("gh").args(args).output().await.unwrap();

    let first_line = |text: &[u8]| {
        let text = String::from_utf8_lossy(text).into_owned();
        text.lines().next().unwrap_or_default().trim().to_string()
    };
    let (stdout, stderr) = (first_line(&out.stdout), first_line(&out.stderr));
    assert!(stdout.contains("304"), "{stdout}");
    let code = out.status.code();
    finding(&format!(
        "gh api exits with {code:?} on a 304, prints {stdout:?} and the error {stderr:?}"
    ));
}

#[tokio::test]
#[ignore = "live"]
async fn a_login_error_is_told_from_another_failure() {
    let path = repo().path();
    let none = tempfile::tempdir().unwrap();
    let no_login = format!("GH_CONFIG_DIR={}", none.path().display());
    let view = ["gh", "issue", "list", "--repo", &path];
    for environment in [
        &["GH_TOKEN=not-a-token"][..],
        &["-u", "GH_TOKEN", "-u", "GITHUB_TOKEN", &no_login],
    ] {
        let args = [environment, &view].concat();
        let logged_out = run_command("env", &args).await.unwrap_err();
        assert!(reads_as_logged_out(&logged_out), "{logged_out}");
    }
    let nowhere = Repo::of("https://github.com/kurokeita/no-such-repository").unwrap();
    let missing = nowhere.read_issues().await.err().unwrap();
    assert!(!reads_as_logged_out(&missing), "{missing}");
}

/// The poll as the fixture holds it. Bodies go, since the tests need none, and so does every login
/// but the owner's.
fn recorded(poll: &str) -> Value {
    let mut pages: Vec<Value> = serde_json::from_str(poll).unwrap();
    let me = pages[0]["data"]["viewer"]["login"].clone();
    for page in &mut pages {
        page["data"]["viewer"]["login"] = OWNER.into();
        let issues = &mut page["data"]["repository"]["issues"];
        issues["pageInfo"] = json!({"hasNextPage": true, "endCursor": "cursor"});
        let nodes = issues["nodes"].as_array_mut().unwrap();
        nodes.retain(|issue| issue["number"].as_i64() <= Some(LAST_ISSUE));
        for issue in nodes {
            issue.as_object_mut().unwrap().remove("body");
            for assignee in issue["assignees"]["nodes"].as_array_mut().unwrap() {
                let is_me = assignee["login"] == me;
                assignee["login"] = if is_me { OWNER } else { "someone" }.into();
            }
        }
    }
    let nodes = |page: &Value| page["data"]["repository"]["issues"]["nodes"] != json!([]);
    pages.retain(nodes);
    if let Some(last) = pages.last_mut() {
        last["data"]["repository"]["issues"]["pageInfo"]["hasNextPage"] = false.into();
    }
    pages.into()
}

#[test]
fn a_recorded_poll_keeps_the_issues_that_the_tests_know_and_no_other_login() {
    let issue = |number: i64, login: &str| {
        json!({"number": number, "title": "T", "body": "ann@corp.io",
            "assignees": {"nodes": [{"login": login}]}})
    };
    let page = |issues: &[Value]| {
        json!({"data": {"viewer": {"login": "ann"}, "repository": {"issues": {
            "pageInfo": {"hasNextPage": true, "endCursor": "c2VjcmV0"}, "nodes": issues}}}})
    };
    let poll = json!([
        page(&[issue(1, "ann"), issue(2, "bob")]),
        page(&[issue(LAST_ISSUE, "bob"), issue(LAST_ISSUE + 1, "ann")]),
        page(&[issue(LAST_ISSUE + 2, "ann")]),
    ]);

    let recorded = recorded(&poll.to_string());

    let text = recorded.to_string();
    let private = ["ann", "bob", "c2VjcmV0"].map(String::from);
    assert_eq!(recording::leaks(&text, &private), [""; 0], "{text}");
    let of = |page: usize| &recorded[page]["data"]["repository"]["issues"];
    assert_eq!(recorded.as_array().unwrap().len(), 2);
    assert_eq!(of(0)["nodes"][0]["assignees"]["nodes"][0]["login"], OWNER);
    assert_eq!(of(1)["nodes"].as_array().unwrap().len(), 1);
    let more = [0, 1].map(|page| of(page)["pageInfo"]["hasNextPage"].clone());
    assert_eq!(more, [true, false]);
}

#[tokio::test]
#[ignore = "live"]
async fn refresh_the_github_poll() {
    let private_names = names_to_check();
    let query = ISSUES_QUERY.replace("issues(first: 100,", "issues(first: 20,");
    assert_ne!(query, ISSUES_QUERY);
    let [owner, name, query] = [
        format!("owner={OWNER}"),
        format!("name={}", repo().name),
        format!("query={query}"),
    ];
    let mut args = vec!["api", "graphql", "--paginate", "--slurp"];
    args.extend(["-f", &owner, "-f", &name, "-f", "operationName=Issues"]);
    args.extend(["-f", &query]);
    let poll = gh(&args).await.unwrap();

    let recorded = recorded(&poll).to_string() + "\n";

    replace_fixture("github-issues-paged.json", &recorded, &private_names);
}
