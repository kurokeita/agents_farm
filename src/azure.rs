//! Azure DevOps through `az`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::poll::StartWrites;
use crate::projects::{run_tracker, run_with_input};
use crate::runs::clip;
use crate::stages::Stage;
use crate::tracker_writes;
use crate::work_items::{
    Action, Category, Comment, Discussion, Facts, Format, ItemComment, LinkedPullRequest, Owner,
    Place, PullRequestStatus, READY_FOR_AGENT, READY_FOR_HUMAN, Related, RelatedItem, Thread,
    WorkItem, derive, derive_shown, is_hidden,
};

#[cfg(test)]
mod live;

/// How many ids one query asks for. The server fails a query that finds over 20,000.
const PAGE: usize = 5_000;
/// The most ids that `workItemsBatch` takes.
const BATCH: usize = 200;
/// How many related work items of one kind the Overview tab lists.
const RELATED: usize = 100;
/// Low, since a server cap under it would end the list early.
const PULL_REQUESTS: usize = 100;
/// How often an update starts over because someone else changed the work item.
const ATTEMPTS: usize = 3;
/// What a token is for: the id of Azure DevOps, the same in every organization.
const AZURE_DEVOPS: &str = "499b84ac-1321-427f-aa17-267ca6975798";
/// The linked projects, each with its organization, that answered `VS800075` since the start.
static UNREADABLE: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

const URL_PART: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Iteration {
    #[default]
    Current,
    Any,
    /// This path and its children.
    Under(String),
}

/// The part of a tracker scope that only an Azure DevOps project has.
#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Scope {
    pub area_path: String,
    pub iteration: Iteration,
    /// Whose current iteration it is. Empty is the project's default team.
    pub team: String,
}

impl Scope {
    /// `None` is a row from before there were Azure DevOps projects.
    pub fn stored(json: Option<String>) -> Scope {
        json.and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    pub fn checked(self) -> Result<Scope, String> {
        let path = |text: String| text.trim().trim_matches('\\').to_string();
        let area_path = path(self.area_path);
        if area_path.is_empty() {
            return Err("Area path is required".into());
        }
        let (iteration, team) = match self.iteration {
            Iteration::Current => (Iteration::Current, self.team.trim().into()),
            Iteration::Any => (Iteration::Any, String::new()),
            Iteration::Under(under) => (Iteration::Under(path(under)), String::new()),
        };
        if iteration == Iteration::Under(String::new()) {
            return Err("Iteration path is required for a fixed iteration".into());
        }
        Ok(Scope {
            area_path,
            iteration,
            team,
        })
    }

    /// Whether one area path is the other, or lies under it. Iterations move, so they never keep
    /// two scopes apart.
    pub fn overlaps(&self, other: &Scope) -> bool {
        let [a, b] = [self, other].map(|s| format!("{}\\", s.area_path.to_lowercase()));
        a.starts_with(&b) || b.starts_with(&a)
    }
}

/// The organization and the decoded path after it, of a web address or a git remote.
fn organization_and_path(url: &str) -> Option<(String, Vec<String>)> {
    let url = url.trim();
    let (host, path) = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?,
        None => url.split_once('@')?.1.split_once(':')?,
    };
    let host = host.rsplit('@').next()?.split(':').next()?.to_lowercase();
    let mut parts = path
        .split(['?', '#'])
        .next()?
        .split('/')
        .filter(|part| !part.is_empty())
        .map(|part| Some(percent_decode_str(part).decode_utf8().ok()?.into_owned()))
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .peekable();
    let organization = match host.as_str() {
        "dev.azure.com" => parts.next()?,
        "ssh.dev.azure.com" | "vs-ssh.visualstudio.com" => {
            parts.next_if(|part| part == "v3")?;
            parts.next()?
        }
        old => {
            let organization = old.strip_suffix(".visualstudio.com")?.to_string();
            parts.next_if(|part| part.eq_ignore_ascii_case("DefaultCollection"));
            organization
        }
    };
    let is_name = organization
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-');
    (is_name && !organization.is_empty()).then(|| (organization, parts.collect()))
}

pub fn organization_url(organization: &str) -> String {
    format!("https://dev.azure.com/{organization}")
}

fn encoded(part: &str) -> String {
    utf8_percent_encode(part, URL_PART).to_string()
}

pub struct Repo {
    pub organization: String,
    pub project: String,
    pub name: String,
}

impl Repo {
    pub fn of(origin: &str) -> Option<Repo> {
        let (organization, path) = organization_and_path(origin)?;
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let (project, name) = match path[..] {
            // The short form, for a repo that is named after its project.
            ["_git", name] => (name, name),
            [project, "_git", name] | [project, name] => (project, name),
            _ => return None,
        };
        Some(Repo {
            organization,
            project: project.into(),
            name: name.into(),
        })
    }

    pub fn url(&self) -> String {
        let organization = organization_url(&self.organization);
        let (project, name) = (encoded(&self.project), encoded(&self.name));
        format!("{organization}/{project}/_git/{name}")
    }

    /// Every thread that a person wrote in, open or resolved.
    pub async fn discussions(&self, pull_request: u64) -> Result<Vec<Discussion>, String> {
        let repo = (&*self.project, &*self.name);
        let threads: List<CommentThread> =
            pull_request_threads(&self.organization, repo, pull_request, None).await?;
        let url = format!("{}/pullrequest/{pull_request}?discussionId=", self.url());
        let threads = threads.value.into_iter().filter(|t| !t.is_deleted);
        let threads = threads.map(|thread| Discussion {
            resolved: thread.is_resolved(),
            unread: 0,
            thread: thread.into_thread(&url),
        });
        Ok(threads.filter(|t| !t.thread.comments.is_empty()).collect())
    }

    async fn show(&self) -> Result<Value, String> {
        let args = [
            "repos",
            "show",
            "--project",
            &self.project,
            "--repository",
            &self.name,
        ];
        az(&self.organization, &args, None).await
    }

    /// As the link of a pull request names it.
    pub async fn id(&self) -> Result<String, String> {
        let shown = self.show().await?;
        let id = shown["id"].as_str().map(String::from);
        id.ok_or_else(|| "unexpected az output: a repo without an id".into())
    }

    /// The thread is closed, so a policy on open comments does not hold the pull request up. An inner
    /// error is one of the thread, an outer one comes before it.
    pub async fn post_clip(
        &self,
        pull_request: u64,
        text: &str,
        clip: &Path,
        name: &str,
    ) -> Result<Result<(), String>, String> {
        if !tracker_writes::allow(&format!("the clip on pull request {pull_request}")) {
            return Ok(Ok(()));
        }
        let url = self.attach(pull_request, clip, name).await?;
        let content = format!("{text}\n\n[{name}]({url})");
        let comment = json!({"parentCommentId": 0, "content": content, "commentType": "text"});
        let thread = json!({"comments": [comment], "status": "closed"});
        let repository = (&*self.project, &*self.name);
        let body = Some(thread);
        let added =
            pull_request_threads::<Value>(&self.organization, repository, pull_request, body).await;
        Ok(added.map(drop))
    }

    /// Leaves the thread as open as it was. `false` when tracker writes are off.
    pub async fn reply(&self, pull_request: u64, thread: &str, text: &str) -> Result<bool, String> {
        if !tracker_writes::allow(&format!("a reply on pull request {pull_request}")) {
            return Ok(false);
        }
        let project = format!("project={}", self.project);
        let repository = format!("repositoryId={}", self.name);
        let pull_request = format!("pullRequestId={pull_request}");
        let thread = format!("threadId={thread}");
        let mut args = vec!["devops", "invoke", "--area", "git"];
        args.extend(["--resource", "pullRequestThreadComments"]);
        args.extend(["--api-version", "7.1", "--route-parameters"]);
        args.extend([&*project, &repository, &pull_request, &thread]);
        // 1 is the comment that began the thread.
        let comment = json!({"parentCommentId": 1, "content": text, "commentType": "text"});
        let posted = az::<Value>(&self.organization, &args, Some(comment)).await;
        posted.map(|_| true)
    }

    /// The address of the attachment. The organization can be in any tenant of the login, and the
    /// azure-devops extension tries them all too.
    async fn attach(&self, pull_request: u64, clip: &Path, name: &str) -> Result<String, String> {
        let refused = match self.attach_as(None, pull_request, clip, name).await {
            Ok(ended) => return ended,
            Err(refused) => refused,
        };
        let default = ["account", "show", "--query", "tenantId", "-o", "tsv"];
        let default = run_tracker("az", &default, "").await.unwrap_or_default();
        let all = ["account", "list", "--query", "[].tenantId", "-o", "tsv"];
        let all = run_tracker("az", &all, "").await.unwrap_or_default();
        let mut tried = BTreeSet::from([default.trim()]);
        for tenant in all.lines() {
            if tried.insert(tenant)
                && let Ok(ended) = self.attach_as(Some(tenant), pull_request, clip, name).await
            {
                return ended;
            }
        }
        Err(refused)
    }

    /// An outer error is a refused login, so nothing was uploaded and another tenant may do.
    ///
    /// `az` can only send text, so `curl` sends the file with the login of `az`. It reads the token
    /// from stdin, since every process can read its arguments.
    async fn attach_as(
        &self,
        tenant: Option<&str>,
        pull_request: u64,
        clip: &Path,
        name: &str,
    ) -> Result<Result<String, String>, String> {
        let mut args = vec!["account", "get-access-token", "--resource", AZURE_DEVOPS];
        args.extend(["--query", "accessToken", "-o", "tsv"]);
        if let Some(tenant) = tenant {
            args.extend(["--tenant", tenant]);
        }
        let token = run_tracker("az", &args, "").await?;
        let login = format!("header = \"Authorization: Bearer {}\"\n", token.trim());
        let url = format!(
            "{}/{}/_apis/git/repositories/{}/pullRequests/{pull_request}/attachments/{}?api-version=7.1",
            organization_url(&self.organization),
            encoded(&self.project),
            encoded(&self.name),
            encoded(name),
        );
        let clip = clip.display().to_string();
        // Only as the first argument does `--disable` skip `~/.curlrc`, which could print the token.
        let mut args = vec!["--disable", "--config", "-", "--silent", "--show-error"];
        args.extend(["--globoff", "--request", "POST"]);
        args.extend(["--header", "Content-Type: application/octet-stream"]);
        args.extend(["--upload-file", &clip]);
        args.extend(["--write-out", "\n%{http_code}", &url]);
        let out = match run_with_input("curl", &args, &login).await {
            Ok(out) => out,
            Err(e) => return Ok(Err(e)),
        };
        let (body, code) = out.rsplit_once('\n').unwrap_or_default();
        let attached: Option<Value> = serde_json::from_str(body).ok();
        let answer = Answer {
            code: code.parse().unwrap_or_default(),
            body: body.into(),
        };
        let error = answer.error().chars().take(500).collect();
        // A login that it does not take can get a sign-in page. A page with an error code can come
        // from a proxy after the upload got through.
        let is_sign_in = attached.is_none() && answer.code < 400;
        if matches!(answer.code, 401 | 403) || is_sign_in {
            return Err(error);
        }
        let url = attached.and_then(|attached| attached["url"].as_str().map(String::from));
        Ok(url.ok_or(error))
    }
}

/// `body` reaches `az` as `/dev/stdin`.
async fn az<T: DeserializeOwned>(
    organization: &str,
    args: &[&str],
    body: Option<Value>,
) -> Result<T, String> {
    let organization = organization_url(organization);
    let mut args = args.to_vec();
    if body.is_some() {
        args.extend(["--http-method", "POST", "--in-file", "/dev/stdin"]);
    }
    // Without `--detect false`, `az` can take values from the git remote of the host's folder.
    args.extend(["--org", &organization, "--detect", "false", "-o", "json"]);
    let input = body.map(|body| body.to_string()).unwrap_or_default();
    let out = run_tracker("az", &args, &input).await.map_err(cause)?;
    serde_json::from_str(&out).map_err(|e| format!("unexpected az output: {e}"))
}

/// A crashed `az` prints a Python traceback, with the line that says why right before it.
fn cause(error: String) -> String {
    let said = error.split_once("\nTraceback (most recent call last)");
    let why = said.and_then(|(said, _)| said.lines().rfind(|line| line.starts_with("ERROR:")));
    why.map(String::from).unwrap_or(error)
}

fn readable(text: String, is_markdown: bool) -> (String, Format) {
    if is_markdown {
        // Azure DevOps hands out quotes in Markdown as entities, and code would show them so.
        (text.replace("&quot;", "\""), Format::Markdown)
    } else {
        (text, Format::Html)
    }
}

/// Reads the threads of a pull request, or adds `new` to them. The project and the repository go by
/// name or by id.
async fn pull_request_threads<T: DeserializeOwned>(
    organization: &str,
    (project, repository): (&str, &str),
    pull_request: u64,
    new: Option<Value>,
) -> Result<T, String> {
    let project = format!("project={project}");
    let repository = format!("repositoryId={repository}");
    let pull_request = format!("pullRequestId={pull_request}");
    let mut args = vec!["devops", "invoke", "--area", "git"];
    args.extend(["--resource", "pullRequestThreads", "--api-version", "7.1"]);
    args.extend(["--route-parameters", &project, &repository, &pull_request]);
    az(organization, &args, new).await
}

#[derive(Clone, PartialEq)]
pub struct Board {
    pub organization: String,
    pub project: String,
    scope: Scope,
}

impl Board {
    /// Takes the address of any page of the project.
    pub fn of(tracker_url: &str, scope: Scope) -> Option<Board> {
        let (organization, path) = organization_and_path(tracker_url)?;
        let mut path = path.into_iter();
        let project = path.next().filter(|p| !p.starts_with('_'))?;
        path.next()
            .is_none_or(|page| page.starts_with('_'))
            .then_some(Board {
                organization,
                project,
                scope,
            })
    }

    pub fn url(&self) -> String {
        let organization = organization_url(&self.organization);
        format!("{organization}/{}", encoded(&self.project))
    }

    pub fn url_of(&self, number: i64) -> String {
        format!("{}/_workitems/edit/{number}", self.url())
    }

    pub fn slug(&self) -> String {
        let project = self
            .project
            .replace(|c: char| !c.is_ascii_alphanumeric(), "-");
        format!("{}_{project}", self.organization)
    }

    async fn invoke<T: DeserializeOwned>(
        &self,
        resource: &str,
        options: &[&str],
        body: Option<Value>,
    ) -> Result<T, String> {
        let project = format!("project={}", self.project);
        let is_preview = resource == "comments";
        let version = if is_preview { "7.1-preview" } else { "7.1" };
        let mut args = vec!["devops", "invoke", "--area", "wit", "--resource", resource];
        args.extend(["--api-version", version, "--route-parameters", &project]);
        args.extend(options);
        az(&self.organization, &args, body).await
    }

    /// The ids after `after` that match `more`, in order.
    async fn page(&self, more: &str, after: i64, top: usize) -> Result<Vec<i64>, String> {
        let query = format!(
            "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project{more} \
             AND [System.Id] > {after} ORDER BY [System.Id]"
        );
        let team = format!("team={}", self.scope.team);
        let top = format!("$top={top}");
        let mut options = vec![];
        if !self.scope.team.is_empty() {
            options.push(&*team);
        }
        options.extend(["--query-parameters", &top]);
        let found: Found = self
            .invoke("wiql", &options, Some(json!({"query": query})))
            .await?;
        Ok(found.work_items.into_iter().map(|w| w.id).collect())
    }

    async fn ids(&self, more: &str) -> Result<Vec<i64>, String> {
        let mut ids = vec![];
        loop {
            let after = ids.last().copied().unwrap_or(0);
            let page = self.page(more, after, PAGE).await?;
            let is_last = page.len() < PAGE;
            ids.extend(page);
            if is_last {
                return Ok(ids);
            }
        }
    }

    /// As a WIQL condition. `kept` are work items to read wherever they are in the project.
    fn in_scope(&self, kept: &[i64]) -> String {
        let quoted = |text: &str| format!("'{}'", text.replace('\'', "''"));
        let mut scope = format!("[System.AreaPath] UNDER {}", quoted(&self.scope.area_path));
        match &self.scope.iteration {
            Iteration::Current => scope += " AND [System.IterationPath] = @CurrentIteration",
            Iteration::Any => {}
            Iteration::Under(path) => {
                scope += &format!(" AND [System.IterationPath] UNDER {}", quoted(path));
            }
        }
        if !kept.is_empty() {
            let ids: Vec<String> = kept.iter().map(i64::to_string).collect();
            scope += &format!(" OR [System.Id] IN ({})", ids.join(", "));
        }
        format!(" AND ({scope})")
    }

    /// Every work item in the scope and those in `kept`, or just the one numbered `only` of them.
    pub async fn read(&self, kept: &[i64], only: Option<i64>) -> Result<Vec<WorkItem>, String> {
        let facts = self.read_facts(kept, only).await?;
        Ok(facts.into_iter().filter_map(derive).collect())
    }

    /// Reads it wherever it is in the project, a Hidden one too. `None` is gone.
    pub async fn read_any(&self, number: i64) -> Result<Option<WorkItem>, String> {
        let facts = self.read_facts(&[number], Some(number)).await?.pop();
        Ok(facts.map(derive_shown))
    }

    /// The last commit of a merged pull request. `None` is one that was abandoned.
    pub async fn merged(&self, pull_request: &str) -> Result<Option<String>, String> {
        let args = ["repos", "pr", "show", "--id", pull_request];
        let shown: ClosedState = az(&self.organization, &args, None).await?;
        let head = shown.last_merge_source_commit.map(|c| c.commit_id);
        Ok(head.filter(|_| shown.status == "completed"))
    }

    /// See `Tracker::threads`.
    pub async fn threads(
        &self,
        item: &WorkItem,
        link: &str,
        repo_url: &str,
    ) -> Result<Option<Vec<Thread>>, String> {
        let pull_requests = Repo::of(repo_url).map(|repo| format!("{}/pullrequest/", repo.url()));
        let Some(pull_requests) = pull_requests else {
            return Ok(None);
        };
        let Ok(number) = clip::pull_request(link, &pull_requests) else {
            return Ok(None);
        };
        let open = item.open_pull_request(|id| id == number.to_string());
        let Some((project, repository)) = open.and_then(|pr| pr.ids.as_ref()) else {
            return Ok(None);
        };
        let threads: List<CommentThread> =
            pull_request_threads(&self.organization, (project, repository), number, None).await?;
        let unresolved = threads
            .value
            .into_iter()
            .filter(CommentThread::is_unresolved);
        let url = format!("{pull_requests}{number}?discussionId=");
        Ok(Some(unresolved.map(|t| t.into_thread(&url)).collect()))
    }

    /// See `Tracker::comments`.
    pub async fn comments(&self, number: i64) -> Result<Vec<ItemComment>, String> {
        let of_item = format!("workItemId={number}");
        let mut comments = vec![];
        let mut next = None;
        loop {
            let mut options = vec![&*of_item, "--query-parameters", "order=asc"];
            options.extend(next.as_deref());
            let page: CommentPage = self.invoke("comments", &options, None).await?;
            let shown = page.comments.into_iter().filter(|c| !c.is_deleted);
            comments.extend(shown.map(|comment| {
                let is_markdown = comment.format.eq_ignore_ascii_case("markdown");
                let (body, format) = readable(comment.text, is_markdown);
                let author = comment.created_by.display_name;
                ItemComment {
                    comment: Comment { author, body },
                    url: self.url_of(number),
                    format,
                }
            }));
            let Some(token) = page.continuation_token.filter(|t| !t.is_empty()) else {
                return Ok(comments);
            };
            next = Some(format!("continuationToken={token}"));
        }
    }

    /// See `Tracker::related`.
    pub async fn related(&self, item: &WorkItem) -> Result<Vec<Related>, String> {
        let Place { links, states, .. } = place(item)?;
        let mut kinds: BTreeMap<_, Vec<&Link>> = BTreeMap::new();
        for link in links {
            let known = LINK_TYPES.iter().position(|rel| *rel == link.rel);
            let order = known.unwrap_or(LINK_TYPES.len());
            kinds.entry((order, &link.kind)).or_default().push(link);
        }
        let first = kinds.values().flat_map(|links| links.iter().take(RELATED));
        let ids: BTreeSet<i64> = first.filter(|l| l.is_here).map(|l| l.number).collect();
        let ids: Vec<i64> = ids.into_iter().collect();
        let mut titles = BTreeMap::new();
        for ids in ids.chunks(BATCH) {
            let body = json!({"ids": ids, "fields": TITLE_FIELDS, "errorPolicy": "omit"});
            // Names no project, since a link can lead to any one of the organization.
            let mut args = vec!["devops", "invoke", "--area", "wit"];
            args.extend(["--resource", "workItemsBatch", "--api-version", "7.1"]);
            let batch: List<Option<Titled>> = az(&self.organization, &args, Some(body)).await?;
            let read = batch.value.into_iter().flatten();
            titles.extend(read.map(|titled| (titled.id, titled.fields)));
        }
        let related = |link: &Link| {
            let title = titles.get(&link.number).filter(|_| link.is_here);
            RelatedItem {
                number: link.number,
                url: title.map_or(link.url.clone(), |t| self.url_in(&t.project, link.number)),
                title: title.map(|t| t.title.clone()),
                kind: title.map(|t| t.kind.clone()),
                state: title.map(|t| t.state.clone()),
                closed: title.is_some_and(|t| t.is_closed(states)),
            }
        };
        let kinds = kinds.into_iter();
        Ok(kinds
            .map(|((_, kind), links)| Related {
                kind: kind.clone(),
                unread: links.len().saturating_sub(RELATED),
                items: links.into_iter().take(RELATED).map(related).collect(),
            })
            .collect())
    }

    /// Spelled as the poll does for its own project, so the page knows a work item that it shows.
    fn url_in(&self, project: &str, number: i64) -> String {
        let mut board = self.clone();
        if !project.eq_ignore_ascii_case(&self.project) {
            board.project = project.into();
        }
        board.url_of(number)
    }

    // shortcut: one batch after the other, about two seconds per 200 work items; run them side by
    // side once a scope of thousands polls too slowly.
    async fn read_facts(&self, kept: &[i64], only: Option<i64>) -> Result<Vec<Facts>, String> {
        let scope = match only {
            Some(number) if kept.contains(&number) => format!(" AND [System.Id] = {number}"),
            Some(number) => format!("{} AND [System.Id] = {number}", self.in_scope(kept)),
            None => self.in_scope(kept),
        };
        let (kinds, ids) = tokio::try_join!(
            self.invoke::<List<Kind>>("workItemTypes", &[], None),
            self.ids(&scope),
        )?;
        let mut items = vec![];
        for ids in ids.chunks(BATCH) {
            // `omit` answers null for a work item that was deleted since the query.
            let body = json!({"ids": ids, "$expand": "relations", "errorPolicy": "omit"});
            let batch: List<Option<Item>> = self.invoke("workItemsBatch", &[], Some(body)).await?;
            items.extend(batch.value.into_iter().flatten());
        }
        // No call names the account that `az` runs as, but a query knows it. It comes after the
        // revisions, so a write fails on an assignment that was made in between.
        let of_me = format!("{scope} AND [System.AssignedTo] = @Me");
        let (mine, drafts) = tokio::try_join!(self.ids(&of_me), self.open_pull_requests(&items))?;
        let evidence = Evidence {
            drafts,
            states: Arc::new(states(kinds.value)),
            mine: mine.into_iter().collect(),
        };
        let items = items.into_iter();
        Ok(items.map(|item| self.facts(item, &evidence)).collect())
    }

    /// Whether each open pull request is a draft, by its id, which is unique in the organization.
    async fn open_pull_requests(&self, items: &[Item]) -> Result<BTreeMap<i64, bool>, String> {
        let links = items.iter().flat_map(Item::pull_requests);
        let projects: BTreeSet<String> = links.map(|((project, _), _)| project).collect();
        let mut drafts = BTreeMap::new();
        let top = PULL_REQUESTS.to_string();
        for project in projects {
            let asked = (self.organization.clone(), project.clone());
            if UNREADABLE.lock().unwrap().contains(&asked) {
                continue;
            }
            let mut read = 0;
            loop {
                let skip = read.to_string();
                let mut args = vec!["repos", "pr", "list", "--project", &project];
                args.extend(["--status", "active", "--top", &top, "--skip", &skip]);
                let page: Vec<PullRequest> = match az(&self.organization, &args, None).await {
                    // The linked project was deleted, or the dev may not read it.
                    Err(e) if e.contains("VS800075") => {
                        // Two polls that start together can both get here.
                        if UNREADABLE.lock().unwrap().insert(asked) {
                            eprintln!("left out the pull requests of a linked project: {e}");
                        }
                        break;
                    }
                    page => page?,
                };
                read += page.len();
                drafts.extend(page.iter().map(|pr| (pr.pull_request_id, pr.is_draft)));
                if page.len() < PULL_REQUESTS {
                    break;
                }
            }
        }
        Ok(drafts)
    }

    fn facts(&self, item: Item, evidence: &Evidence) -> Facts {
        let pull_requests = item.pull_requests();
        let links = item.relations.iter();
        let links = links.filter_map(|r| r.link(&self.organization)).collect();
        let labels = item.fields.tags();
        let Item {
            id,
            rev,
            fields,
            multiline_fields_format: formats,
            ..
        } = item;
        let states = evidence
            .states
            .get(&fields.kind)
            .map_or(&[][..], Vec::as_slice);
        let first = |category| {
            let state = states.iter().find(|s| s.category == category)?;
            Some(state.name.clone())
        };
        // A state that its kind no longer has says nothing, so the other facts decide.
        let category = states
            .iter()
            .find(|s| s.name == fields.state)
            .map_or(Category::Proposed, |s| s.category);
        let repro_steps = fields.repro_steps.map(|text| (REPRO_STEPS, text));
        let description = fields.description.map(|text| (DESCRIPTION, text));
        let (field, body) = repro_steps.or(description).unwrap_or_default();
        let is_markdown = formats
            .get(field)
            .is_some_and(|format| format.eq_ignore_ascii_case("markdown"));
        let (body, body_format) = readable(body, is_markdown);
        Facts {
            number: id,
            title: fields.title,
            url: self.url_of(id),
            body,
            body_format,
            owner: match &fields.assigned_to {
                _ if evidence.mine.contains(&id) => Owner::Mine,
                None => Owner::Unassigned,
                Some(_) => Owner::Other,
            },
            labels,
            assignees: fields
                .assigned_to
                .map(|a| a.display_name)
                .into_iter()
                .collect(),
            category,
            pull_requests: pull_requests
                .into_iter()
                .map(|((project, name), id)| {
                    let repo = Repo {
                        organization: self.organization.clone(),
                        project: project.clone(),
                        name: name.clone(),
                    };
                    LinkedPullRequest {
                        url: format!("{}/pullrequest/{id}", repo.url()),
                        handle: id.to_string(),
                        ids: Some((project, name)),
                        status: match evidence.drafts.get(&id) {
                            Some(true) => PullRequestStatus::Draft,
                            Some(false) => PullRequestStatus::Published,
                            None => PullRequestStatus::Closed { merged: None },
                        },
                    }
                })
                .collect(),
            place: Some(Place {
                rev,
                state: fields.state,
                category,
                first_in_progress: first(Category::InProgress),
                first_proposed: first(Category::Proposed),
                links,
                states: evidence.states.clone(),
            }),
            kind: fields.kind,
        }
    }
}

fn set(field: &str, value: &str) -> Value {
    json!({"op": "add", "path": format!("/fields/{field}"), "value": value})
}

/// Not `add`, which only ever puts tags on top of those the work item has.
fn set_tags<'a>(tags: impl IntoIterator<Item = &'a str>) -> Value {
    let tags: Vec<&str> = tags.into_iter().collect();
    json!({"op": "replace", "path": "/fields/System.Tags", "value": tags.join("; ")})
}

fn tags_without<'a>(item: &'a WorkItem, gone: &[&str]) -> Vec<&'a str> {
    let tags = item.labels.iter().map(String::as_str);
    tags.filter(|tag| !gone.contains(tag)).collect()
}

fn without_ready_tags(item: &WorkItem) -> Value {
    set_tags(tags_without(item, &item.ready_tags()))
}

fn first_state<'a>(
    state: Option<&'a String>,
    item: &WorkItem,
    category: &str,
) -> Result<&'a str, String> {
    let missing = || {
        let number = item.number;
        format!("The kind of #{number} has no state in the {category} category")
    };
    state.map(String::as_str).ok_or_else(missing)
}

fn place(item: &WorkItem) -> Result<&Place, String> {
    let unread = || format!("#{} was not read from Azure DevOps", item.number);
    item.place.as_ref().ok_or_else(unread)
}

/// The states that a run start takes the work item from and to. `None` when it stays in its own.
/// Only a working run moves its work item.
pub fn start_move(item: &WorkItem, first: Stage) -> Result<Option<(String, String)>, String> {
    let at = place(item)?;
    if first != Stage::Verify || at.category == Category::InProgress {
        return Ok(None);
    }
    let to = first_state(at.first_in_progress.as_ref(), item, "In Progress")?;
    Ok(Some((at.state.clone(), to.to_string())))
}

/// `read_any` reads a Hidden work item like any other.
fn hides(item: &WorkItem) -> bool {
    let place = item.place.as_ref();
    place.is_some_and(|at| is_hidden(&item.labels, at.category))
}

fn still_fits(
    item: &WorkItem,
    action: Action,
    own: impl Fn(&WorkItem) -> Option<WorkItem>,
) -> Option<()> {
    (!hides(item) && own(item)?.target_of(action).is_some()).then_some(())
}

/// Each write answers `false` when tracker writes are off, so nothing was written. `own` gives a work
/// item as the project counts it, since `patch` reads it again with the pull requests of every
/// project. `None` is one that another project holds.
impl Board {
    /// The claim and the state go in one update, so a rule that blocks the move leaves nothing to
    /// undo. The ready tags take a second one: only this CLI command knows who the dev is, and it
    /// cannot remove a tag.
    pub async fn start_writes(
        &self,
        item: &WorkItem,
        first: Stage,
        written: &mut StartWrites,
        own: impl Fn(&WorkItem) -> Option<WorkItem>,
    ) -> Result<(), String> {
        let mut item = item.clone();
        let moved = start_move(&item, first)?;
        let claims = item.owner == Owner::Unassigned;
        let mut changes = vec![];
        if claims {
            changes.extend(["--assigned-to", "me"]);
        }
        if let Some((_, state)) = &moved {
            changes.extend(["--state", state]);
        }
        let number = item.number.to_string();
        let mut args = vec!["boards", "work-item", "update", "--id", &number];
        args.extend(&changes);
        // Each write counts before its answer: one that fails can have gone through all the same.
        // `undo_start` looks at the work item to see.
        if !changes.is_empty() {
            written.claimed = claims;
            written.moved = moved.clone();
            match self.write::<Updated>(&args, None).await? {
                Some(updated) => {
                    // Someone may have added a tag since the read.
                    item.labels = updated.fields.tags();
                    if let Some(place) = &mut item.place {
                        place.rev = updated.rev;
                    }
                }
                None => *written = StartWrites::default(),
            }
        }
        let ready_tags = item.ready_tags().into_iter().map(String::from).collect();
        written.untagged = ready_tags;
        if !written.untagged.is_empty() {
            let untag = |item: &WorkItem| {
                let fits = !hides(item) && own(item)?.can_start(first);
                fits.then(|| vec![without_ready_tags(item)])
            };
            if !self.patch(item, untag).await? {
                written.untagged.clear();
            }
        }
        Ok(())
    }

    pub async fn undo_start(&self, number: i64, written: &StartWrites) -> Result<(), String> {
        if !(written.claimed || written.moved.is_some() || !written.untagged.is_empty()) {
            return Ok(());
        }
        let undo = |now: &WorkItem, state_too: bool| {
            let mut changes = vec![];
            if written.claimed && now.owner == Owner::Mine {
                changes.push(set("System.AssignedTo", ""));
            }
            if let Some((from, to)) = &written.moved
                && state_too
                && *to == now.place.as_ref()?.state
            {
                changes.push(set("System.State", from));
            }
            let lost = written.untagged.iter().filter(|tag| !now.has_label(tag));
            let lost: Vec<_> = lost.map(String::as_str).collect();
            if !lost.is_empty() {
                let tags = now.labels.iter().map(String::as_str);
                changes.push(set_tags(tags.chain(lost)));
            }
            Some(changes)
        };
        let Some(now) = self.read_any(number).await? else {
            return Ok(());
        };
        let undone = self.patch(now.clone(), |now| undo(now, true)).await;
        if undone.is_err() && written.moved.is_some() {
            // A rule can allow a state change one way only. The claim and the tags still go back.
            self.patch(now, |now| undo(now, false)).await?;
        }
        undone.map(drop)
    }

    /// Leaves an assignment to anyone else alone, such as one made during the run.
    pub async fn release(&self, number: i64) -> Result<(), String> {
        // Before the read, so a Stop with nothing to write cannot fail on it.
        if !tracker_writes::allow(&format!("release the claim on #{number}")) {
            return Ok(());
        }
        let unassign = |item: &WorkItem| {
            let is_mine = item.owner == Owner::Mine;
            Some(
                is_mine
                    .then(|| set("System.AssignedTo", ""))
                    .into_iter()
                    .collect(),
            )
        };
        match self.read_any(number).await? {
            Some(item) => self.patch(item, unassign).await.map(drop),
            None => Ok(()),
        }
    }

    pub async fn make_move(
        &self,
        item: &WorkItem,
        action: Action,
        own: impl Fn(&WorkItem) -> Option<WorkItem>,
    ) -> Result<bool, String> {
        match action {
            Action::Publish | Action::Unpublish => {
                let publishes = matches!(action, Action::Publish);
                let draft = if publishes { "false" } else { "true" };
                for id in item.open_pull_requests(publishes) {
                    let args = ["repos", "pr", "update", "--id", id, "--draft", draft];
                    if self.write::<Value>(&args, None).await?.is_none() {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Action::ReadyForAgent => {
                self.set_triage_tag(item, action, READY_FOR_AGENT, own)
                    .await
            }
            Action::ReadyForHuman => {
                self.set_triage_tag(item, action, READY_FOR_HUMAN, own)
                    .await
            }
            Action::New => {
                let untag = |item: &WorkItem| {
                    still_fits(item, action, &own)?;
                    Some(vec![without_ready_tags(item)])
                };
                self.patch(item.clone(), untag).await
            }
            Action::SendBack => {
                let state = place(item)?.first_proposed.as_ref();
                let state = first_state(state, item, "Proposed")?;
                let send_back = |item: &WorkItem| {
                    still_fits(item, action, &own)?;
                    Some(vec![set("System.State", state)])
                };
                self.patch(item.clone(), send_back).await
            }
        }
    }

    async fn set_triage_tag(
        &self,
        item: &WorkItem,
        action: Action,
        tag: &str,
        own: impl Fn(&WorkItem) -> Option<WorkItem>,
    ) -> Result<bool, String> {
        let retag = |item: &WorkItem| {
            still_fits(item, action, &own)?;
            let mut tags = tags_without(item, &item.triage_tags_besides(tag));
            if !item.has_label(tag) {
                tags.push(tag);
            }
            Some(vec![set_tags(tags)])
        };
        self.patch(item.clone(), retag).await
    }

    /// Makes the changes only to the revision they were worked out for, so an edit that someone
    /// else makes at the same moment is never lost: `changes` then gets the fresh work item. `None`
    /// from it is a work item that the changes no longer fit.
    async fn patch(
        &self,
        mut item: WorkItem,
        changes: impl Fn(&WorkItem) -> Option<Vec<Value>>,
    ) -> Result<bool, String> {
        let number = item.number;
        for _ in 0..ATTEMPTS {
            let outdated = || format!("#{number} was changed on Azure DevOps at the same moment");
            let changes = changes(&item).ok_or_else(outdated)?;
            if changes.is_empty() {
                return Ok(true);
            }
            let mut patch = vec![json!({"op": "test", "path": "/rev", "value": place(&item)?.rev})];
            patch.extend(changes);
            let request = json!([{
                "method": "PATCH",
                "uri": format!("/_apis/wit/workitems/{number}?api-version=7.1"),
                "headers": {"Content-Type": "application/json-patch+json"},
                "body": patch,
            }]);
            // `az devops invoke` cannot send a patch by itself, but a batch can hold one.
            let mut args = vec!["devops", "invoke", "--area", "wit", "--resource", "batch"];
            args.extend(["--api-version", "7.1"]);
            let Some(answers) = self.write::<List<Answer>>(&args, Some(request)).await? else {
                return Ok(false);
            };
            match answers.value.first() {
                Some(answer) if answer.code == 412 => {}
                Some(answer) if !(200..300).contains(&answer.code) => return Err(answer.error()),
                Some(_) => return Ok(true),
                None => return Err("Azure DevOps gave no answer to the update".into()),
            }
            let gone = || format!("#{number} is gone from Azure DevOps");
            item = self.read_any(number).await?.ok_or_else(gone)?;
        }
        Err(format!(
            "#{number} keeps changing on Azure DevOps, so it could not be updated"
        ))
    }

    async fn write<T: DeserializeOwned>(
        &self,
        args: &[&str],
        body: Option<Value>,
    ) -> Result<Option<T>, String> {
        if !tracker_writes::allow(&format!("az {}", args.join(" "))) {
            return Ok(None);
        }
        az(&self.organization, args, body).await.map(Some)
    }
}

/// Two read calls, one against the tracker scope and one against the repo, as a warning to show. Also
/// the id of the repo, as in `Repo::id`.
pub async fn auth_check(board: &Board, repo: &Repo) -> (Option<String>, Option<String>) {
    let scope = board.in_scope(&[]);
    let (tracker, repo_read) = tokio::join!(board.page(&scope, 0, 1), repo.show());
    let repo_id = (repo_read.as_ref().ok()).and_then(|shown| shown["id"].as_str().map(Into::into));
    let tracker = tracker
        .err()
        .map(|e| format!("Auth check failed for the tracker scope: {e}"));
    let repo_read = repo_read
        .err()
        .map(|e| format!("Auth check failed for the repo {}: {e}", repo.name));
    let failures: Vec<String> = tracker.into_iter().chain(repo_read).collect();
    let warning = (!failures.is_empty()).then(|| failures.join(" "));
    (warning, repo_id)
}

/// What a poll knows besides the work items themselves.
struct Evidence {
    states: Arc<States>,
    mine: BTreeSet<i64>,
    drafts: BTreeMap<i64, bool>,
}

/// By kind, in the order of the process.
pub type States = BTreeMap<String, Vec<KindState>>;

fn states(kinds: Vec<Kind>) -> States {
    kinds.into_iter().map(|k| (k.name, k.states)).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    work_items: Vec<Reference>,
}

#[derive(Deserialize)]
struct Reference {
    id: i64,
}

#[derive(Deserialize)]
struct List<T> {
    value: Vec<T>,
}

#[derive(Deserialize)]
struct Kind {
    name: String,
    states: Vec<KindState>,
}

#[derive(Deserialize, PartialEq, Debug)]
pub struct KindState {
    name: String,
    category: Category,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: i64,
    rev: i64,
    fields: Fields,
    #[serde(default)]
    relations: Vec<Relation>,
    /// Holds only the fields that are not HTML.
    #[serde(default)]
    multiline_fields_format: BTreeMap<String, String>,
}

impl Item {
    /// Each linked pull request: the ids of its project and repository, and its number.
    fn pull_requests(&self) -> Vec<((String, String), i64)> {
        let links = self.relations.iter().filter(|r| r.rel == "ArtifactLink");
        links
            .filter_map(|link| {
                let path = link.url.strip_prefix("vstfs:///Git/PullRequestId/")?;
                let path = percent_decode_str(path).decode_utf8().ok()?;
                let mut parts = path.split('/');
                let mut id = || {
                    let id = parts.next()?;
                    let is_id = id.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
                    is_id.then(|| id.to_string())
                };
                let repository = (id()?, id()?);
                Some((repository, parts.next()?.parse().ok()?))
            })
            .collect()
    }
}

#[derive(Deserialize)]
struct Relation {
    rel: String,
    url: String,
    #[serde(default)]
    attributes: Value,
}

impl Relation {
    /// `None` leads to something else than a work item.
    fn link(&self, organization: &str) -> Option<Link> {
        if ["ArtifactLink", "AttachedFile", "Hyperlink"].contains(&&*self.rel) {
            return None;
        }
        let (at, path) = organization_and_path(&self.url)?;
        let name = self.attributes["name"].as_str();
        Some(Link {
            rel: self.rel.clone(),
            kind: name.unwrap_or(&self.rel).into(),
            number: path.last()?.parse().ok()?,
            is_here: at.eq_ignore_ascii_case(organization),
            url: self
                .url
                .replace("/_apis/wit/workItems/", "/_workitems/edit/"),
        })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Link {
    rel: String,
    /// The tracker's name for `rel`.
    kind: String,
    number: i64,
    /// Of its page, with the id of its project.
    url: String,
    /// In the organization of the board. The numbers of another one mean other work items.
    is_here: bool,
}

/// The order of the kinds in the Overview tab. Any other comes after them.
const LINK_TYPES: [&str; 7] = [
    "System.LinkTypes.Hierarchy-Reverse",
    "System.LinkTypes.Hierarchy-Forward",
    "System.LinkTypes.Related",
    "System.LinkTypes.Dependency-Reverse",
    "System.LinkTypes.Dependency-Forward",
    "System.LinkTypes.Duplicate-Forward",
    "System.LinkTypes.Duplicate-Reverse",
];

const TITLE_FIELDS: [&str; 5] = [
    "System.TeamProject",
    "System.WorkItemType",
    "System.Title",
    "System.State",
    "Microsoft.VSTS.Common.ClosedDate",
];

#[derive(Deserialize)]
struct Titled {
    id: i64,
    fields: Title,
}

#[derive(Deserialize)]
struct Title {
    #[serde(rename = "System.TeamProject")]
    project: String,
    #[serde(rename = "System.WorkItemType")]
    kind: String,
    #[serde(rename = "System.Title")]
    title: String,
    #[serde(rename = "System.State")]
    state: String,
    #[serde(rename = "Microsoft.VSTS.Common.ClosedDate")]
    closed: Option<String>,
}

impl Title {
    /// `states` are those of the board's project. For a kind or state of another process only the date
    /// tells, and a removed work item has none, so it counts as open.
    fn is_closed(&self, states: &States) -> bool {
        let mut states = states.get(&self.kind).into_iter().flatten();
        match states.find(|s| s.name == self.state) {
            Some(state) => matches!(state.category, Category::Completed | Category::Removed),
            None => self.closed.is_some(),
        }
    }
}

const DESCRIPTION: &str = "System.Description";
const REPRO_STEPS: &str = "Microsoft.VSTS.TCM.ReproSteps";

#[derive(Deserialize)]
struct Fields {
    #[serde(rename = "System.WorkItemType")]
    kind: String,
    #[serde(rename = "System.State")]
    state: String,
    #[serde(rename = "System.Title")]
    title: String,
    #[serde(rename = "System.Tags")]
    tags: Option<String>,
    #[serde(rename = "System.AssignedTo")]
    assigned_to: Option<Account>,
    #[serde(rename = "System.Description")]
    description: Option<String>,
    #[serde(rename = "Microsoft.VSTS.TCM.ReproSteps")]
    repro_steps: Option<String>,
}

impl Fields {
    fn tags(&self) -> Vec<String> {
        let tags = self.tags.as_deref().unwrap_or_default().split(';');
        let tags = tags.map(|tag| tag.trim().to_string());
        tags.filter(|tag| !tag.is_empty()).collect()
    }
}

/// What `az boards work-item update` answers.
#[derive(Deserialize)]
struct Updated {
    rev: i64,
    fields: Fields,
}

/// What the `batch` resource says about one of its requests. It answers with success whatever
/// `code` is.
#[derive(Deserialize)]
struct Answer {
    code: u16,
    body: String,
}

impl Answer {
    fn error(&self) -> String {
        let body: Value = serde_json::from_str(&self.body).unwrap_or_default();
        let messages = [
            &body["errorMessage"],
            &body["message"],
            &body["value"]["Message"],
        ];
        match messages.into_iter().find_map(Value::as_str) {
            Some(message) => message.into(),
            None => format!("Azure DevOps answered {}: {}", self.code, self.body),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    display_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequest {
    pull_request_id: i64,
    is_draft: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentThread {
    id: i64,
    /// `None` for one that Azure DevOps wrote itself, such as about a push.
    status: Option<String>,
    #[serde(default)]
    is_deleted: bool,
    thread_context: Option<ThreadContext>,
    comments: Vec<ThreadComment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadContext {
    file_path: Option<String>,
    right_file_start: Option<FilePosition>,
    /// Of a line that the pull request removes.
    left_file_start: Option<FilePosition>,
}

#[derive(Deserialize)]
struct FilePosition {
    line: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadComment {
    author: Account,
    content: Option<String>,
    comment_type: String,
    #[serde(default)]
    is_deleted: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentPage {
    comments: Vec<WorkItemComment>,
    /// `None` on the last page.
    continuation_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkItemComment {
    text: String,
    #[serde(default)]
    format: String,
    created_by: Account,
    #[serde(default)]
    is_deleted: bool,
}

impl CommentThread {
    fn is_unresolved(&self) -> bool {
        !self.is_deleted && matches!(self.status.as_deref(), Some("active" | "pending"))
    }

    fn is_resolved(&self) -> bool {
        let status = self.status.as_deref();
        matches!(status, Some("fixed" | "wontFix" | "closed" | "byDesign"))
    }

    /// `url` is what its id comes after.
    fn into_thread(self, url: &str) -> Thread {
        let place = self.thread_context;
        let line = place
            .as_ref()
            .and_then(|at| at.right_file_start.as_ref().or(at.left_file_start.as_ref()));
        let comments = self.comments.into_iter();
        Thread {
            id: self.id.to_string(),
            url: format!("{url}{}", self.id),
            line: line.map(|at| at.line),
            file: place
                .and_then(|at| at.file_path)
                .map(|path| path.trim_start_matches('/').into()),
            comments: comments
                .filter(|comment| !comment.is_deleted && comment.comment_type != "system")
                .map(|comment| Comment {
                    author: comment.author.display_name,
                    body: comment.content.unwrap_or_default(),
                })
                .collect(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClosedState {
    status: String,
    last_merge_source_commit: Option<Commit>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    commit_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> Board {
        let scope = Scope {
            area_path: "Farm".into(),
            ..Scope::default()
        };
        Board::of("https://dev.azure.com/acme/Farm", scope).unwrap()
    }

    /// Pull request 1 is an open draft and 2 is open. Any other is abandoned or completed.
    /// Work item 7 is mine only when `mine` says so.
    fn derived(state: &str, tags: &str, assignee: Option<&str>, prs: &[i64]) -> Option<Value> {
        let link = |id: &i64| json!({"rel": "ArtifactLink", "url": format!("vstfs:///Git/PullRequestId/a1%2fb2%2f{id}")});
        let item = json!({
            "id": 7,
            "rev": 1,
            "fields": {
                "System.WorkItemType": "Story", "System.State": state, "System.Title": "T",
                "System.Tags": tags,
                "System.AssignedTo": assignee.map(|name| json!({"displayName": name})),
            },
            "relations": prs.iter().map(link).collect::<Vec<_>>(),
        });
        let kinds = json!([
            {"name": "Story", "states": [
                {"name": "Idea", "category": "Proposed"},
                {"name": "Digging", "category": "InProgress"},
                {"name": "In review", "category": "Resolved"},
                {"name": "Harvested", "category": "Completed"},
                {"name": "Composted", "category": "Removed"},
            ]},
            {"name": "Task", "states": [{"name": "Idea", "category": "Completed"}]},
        ]);
        let evidence = Evidence {
            states: Arc::new(states(serde_json::from_value(kinds).unwrap())),
            mine: (assignee == Some("me")).then_some(7).into_iter().collect(),
            drafts: BTreeMap::from([(1, true), (2, false)]),
        };
        let item = serde_json::from_value(item).unwrap();
        derive(board().facts(item, &evidence)).map(|item| json!(item))
    }

    fn state(state: &str, tags: &str, assignee: Option<&str>, prs: &[i64]) -> Value {
        derived(state, tags, assignee, prs).map_or(Value::Null, |item| item["state"].clone())
    }

    #[test]
    fn row_0_a_removed_state_or_wontfix_is_hidden() {
        assert_eq!(state("Composted", "", None, &[2]), Value::Null);
        assert_eq!(state("Idea", "a; wontfix", None, &[]), Value::Null);
        assert_eq!(state("Harvested", "wontfix", None, &[]), Value::Null);
    }

    #[test]
    fn row_1_a_renamed_completed_state_is_done() {
        assert_eq!(state("Harvested", "needs-info", Some("me"), &[1]), "done");
    }

    #[test]
    fn rows_2_and_3_only_open_pull_requests_count() {
        assert_eq!(state("Idea", "", None, &[2]), "ready-for-merge");
        assert_eq!(state("Idea", "ready-for-agent", None, &[2, 1]), "drafted");
        assert_eq!(state("Idea", "", None, &[3]), "new");
        assert_eq!(state("Idea", "", None, &[3, 2]), "ready-for-merge");
    }

    #[test]
    fn rows_6_to_8_the_furthest_triage_tag_beats_the_state() {
        let all = "needs-info; ready-for-agent; ready-for-human";
        assert_eq!(state("Digging", all, None, &[]), "ready-for-human");
        let two = "needs-info; ready-for-agent";
        assert_eq!(state("Digging", two, None, &[]), "ready-for-agent");
        assert_eq!(state("Digging", "needs-info", None, &[]), "needs-info");
    }

    #[test]
    fn row_9_in_progress_and_resolved_are_working() {
        assert_eq!(state("Digging", "", None, &[]), "working");
        assert_eq!(state("In review", "", Some("me"), &[]), "working");
    }

    #[test]
    fn row_10_everything_else_is_new() {
        assert_eq!(state("Idea", "needs-triage", None, &[]), "new");
        // On GitHub an assignee means in progress. Here the state says so, or not.
        assert_eq!(state("Idea", "", Some("me"), &[]), "new");
        assert_eq!(state("A state the kind lost", "", None, &[]), "new");
    }

    #[test]
    fn ownership_is_mine_unassigned_or_other() {
        let owner = |assignee| derived("Idea", "", assignee, &[]).unwrap()["owner"].clone();
        assert_eq!(owner(Some("me")), "mine");
        assert_eq!(owner(None), "unassigned");
        assert_eq!(owner(Some("someone")), "other");
    }

    #[test]
    fn a_tracker_url_is_any_page_of_a_project_on_either_host() {
        let url = |url: &str| Board::of(url, Scope::default()).map(|board| board.url());
        for same in [
            "https://dev.azure.com/acme/My%20Farm",
            " https://dev.azure.com/acme/My Farm/ ",
            "https://dev.azure.com/acme/My%20Farm/_workitems/recentlyupdated/?a=b",
            "https://acme.visualstudio.com/My%20Farm",
            "https://acme.visualstudio.com/DefaultCollection/My%20Farm/_boards",
        ] {
            let expected = Some("https://dev.azure.com/acme/My%20Farm".to_string());
            assert_eq!(url(same), expected, "{same}");
        }
        for refused in [
            "https://dev.azure.com/acme",
            "https://dev.azure.com/acme/_git/farm",
            "https://dev.azure.com/acme/farm/extra",
            "https://dev.azure.com/ac?me/farm",
            "https://github.com/acme/farm",
            "https://visualstudio.com/acme",
            "farm",
        ] {
            assert_eq!(url(refused), None, "{refused}");
        }
    }

    #[test]
    fn an_origin_is_read_in_every_form_and_without_its_login() {
        let url = |origin: &str| Repo::of(origin).map(|repo| repo.url());
        for origin in [
            "https://dev.azure.com/acme/My%20Farm/_git/barn",
            "https://dev:s3cret@dev.azure.com/acme/My%20Farm/_git/barn",
            "git@ssh.dev.azure.com:v3/acme/My%20Farm/barn",
            "ssh://git@ssh.dev.azure.com/v3/acme/My%20Farm/barn",
            "https://acme.visualstudio.com/DefaultCollection/My%20Farm/_git/barn",
            "acme@vs-ssh.visualstudio.com:v3/acme/My%20Farm/barn",
        ] {
            let expected = Some("https://dev.azure.com/acme/My%20Farm/_git/barn".to_string());
            assert_eq!(url(origin), expected, "{origin}");
        }
        assert_eq!(
            url("https://dev.azure.com/acme/_git/barn").as_deref(),
            Some("https://dev.azure.com/acme/barn/_git/barn")
        );
        assert_eq!(url("git@github.com:acme/barn.git"), None);
    }

    #[test]
    fn a_quote_in_a_path_cannot_end_its_wiql_string() {
        let mut board = board();
        board.scope.area_path = "Farm\\Dev's".into();
        board.scope.iteration = Iteration::Under("Farm\\It's".into());
        assert_eq!(
            board.in_scope(&[3, 4]),
            " AND ([System.AreaPath] UNDER 'Farm\\Dev''s' AND [System.IterationPath] \
             UNDER 'Farm\\It''s' OR [System.Id] IN (3, 4))"
        );
    }

    #[test]
    fn scopes_overlap_when_one_area_path_is_at_or_under_the_other() {
        let overlap = |a: &str, b: &str| {
            let [a, b] = [a, b].map(|area| Scope {
                area_path: area.into(),
                ..Scope::default()
            });
            a.overlaps(&b)
        };
        assert!(overlap("Farm", "farm"));
        assert!(overlap("Farm\\Barn", "Farm"));
        assert!(!overlap("Farm\\Barn", "Farm\\Barnyard"));
    }
}
