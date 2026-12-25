//! Takes account and machine data out of a recording, and checks that none is left. The repository is
//! public, so the check never trusts the stripping: a recording that fails it replaces no fixture.

use std::ops::Range;
use std::path::Path;

use percent_encoding::percent_decode_str;
use serde_json::{Value, json};

use crate::stream::{Event, Line, parse};

/// Of this public repository, which the GitHub fixture is recorded from.
pub const OWNER: &str = "kurokeita";
/// Stands in for the scratch organization.
pub const ORGANIZATION: &str = "acme";
const EMAIL: &str = "dev@example.com";
const HOME: &str = "/work/dev";
/// Stand in for the real list in a Claude recording: the ones that the stages need.
pub const SKILLS: [&str; 4] = [
    "mattpocock-skills:triage",
    "mattpocock-skills:implement",
    "simplify",
    "code-review",
];

/// What to put in place of each private name.
pub type Names = [(String, String)];

fn length(text: &str, belongs: impl Fn(char) -> bool) -> usize {
    text.find(|c| !belongs(c)).unwrap_or(text.len())
}

fn emails(text: &str) -> Vec<Range<usize>> {
    let of_name = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
    let of_host = |c: char| c.is_alphanumeric() || ".-".contains(c);
    let found = text.match_indices('@').filter_map(|(at, _)| {
        let name = text[..at].rsplit(|c| !of_name(c)).next()?;
        let host = &text[at + 1..];
        let host = host[..length(host, of_host)].trim_end_matches(['.', '-']);
        let (_, top) = host.rsplit_once('.')?;
        let is_host = top.len() > 1 && top.chars().all(char::is_alphabetic);
        let is_remote =
            name.ends_with("git") && ["github.com", "ssh.dev.azure.com"].contains(&host);
        let is_private = is_host && !name.is_empty() && !is_remote && host != "example.com";
        is_private.then(|| at - name.len()..at + 1 + host.len())
    });
    found.collect()
}

/// Home folders, also spelled with dashes as the CLI names its session folders, and the folder that
/// macOS gives each account for temporary files.
fn homes(text: &str) -> Vec<Range<usize>> {
    // As long as `text`, byte for byte.
    let folded = text.to_ascii_lowercase().replace('\\', "/");
    let mut found = vec![];
    for marker in [
        "/users/",
        "/home/",
        "/var/folders/",
        "-users-",
        "-home-",
        "-var-folders-",
    ] {
        let dashed = ["-users-", "-home-"].contains(&marker);
        for (at, _) in folded.match_indices(marker) {
            let is_word = dashed && folded[..at].ends_with(char::is_alphanumeric);
            let of_name = |c: char| c.is_alphanumeric() || "._".contains(c) || c == '-' && !dashed;
            let rest = &folded[at + marker.len()..];
            let mut name = length(rest, of_name);
            // The id of the account is the second part of this one.
            if marker == "/var/folders/" && rest[name..].starts_with('/') {
                name += 1 + length(&rest[name + 1..], of_name);
            }
            if name > 0 && !is_word {
                found.push(at..at + marker.len() + name);
            }
        }
    }
    found.sort_by_key(|range| range.start);
    found
}

/// Whether an address names an organization or an owner that no fixture may name.
fn names_another_organization(text: &str) -> bool {
    const BEFORE: [&str; 6] = [
        "dev.azure.com/",
        "dev.azure.com/v3/",
        "dev.azure.com:v3/",
        "visualstudio.com:v3/",
        "github.com/",
        "github.com:",
    ];
    let text = text.to_lowercase();
    let of_name = |c: char| c.is_alphanumeric() || "-_.".contains(c);
    let after = BEFORE.iter().flat_map(|host| {
        let rests = text.match_indices(host).map(|(at, _)| at + host.len());
        rests.map(|at| &text[at..][..length(&text[at..], of_name)])
    });
    let old_hosts = text.match_indices(".visualstudio.com");
    let old = old_hosts.filter_map(|(at, _)| text[..at].rsplit(|c| !of_name(c)).next());
    after.chain(old).any(|name| {
        let name = name.trim_matches('.');
        !["", "v3", "vs-ssh", ORGANIZATION, OWNER].contains(&name)
    })
}

/// The character that an escape at the start of `text` stands for, and the length of the escape.
fn escape(text: &str) -> Option<(char, usize)> {
    let code = |digits: &str, radix| char::from_u32(u32::from_str_radix(digits, radix).ok()?);
    if let Some(entity) = text.strip_prefix('&') {
        let entity = &entity[..entity.find(';')?];
        let c = match entity {
            "amp" => '&',
            "quot" => '"',
            _ => match entity.strip_prefix('#')? {
                hex if hex.starts_with(['x', 'X']) => code(&hex[1..], 16)?,
                decimal => code(decimal, 10)?,
            },
        };
        return Some((c, entity.len() + 2));
    }
    match text[1..].chars().next()? {
        c @ ('\\' | '/' | '"') => Some((c, 2)),
        'n' | 'r' | 't' => Some((' ', 2)),
        'u' => Some((code(text.get(2..6)?, 16)?, 6)),
        'x' => Some((code(text.get(2..4)?, 16)?, 4)),
        _ => None,
    }
}

/// With one layer of percent, JSON and HTML escapes taken off.
fn unescaped(text: &str) -> String {
    let text = percent_decode_str(text).decode_utf8_lossy();
    let mut plain = String::with_capacity(text.len());
    let mut rest = &*text;
    while let Some(at) = rest.find(['\\', '&']) {
        plain.push_str(&rest[..at]);
        rest = &rest[at..];
        // Both are one byte long.
        let (c, length) = escape(rest).unwrap_or((rest.as_bytes()[0].into(), 1));
        plain.push(c);
        rest = &rest[length..];
    }
    plain + rest
}

/// `text`, and what is left of it each time that one more layer of escapes comes off.
fn layers(text: &str) -> Vec<String> {
    let mut layers = vec![];
    let mut next = text.to_string();
    // Every escape is longer than its character, so this ends.
    while layers.last() != Some(&next) {
        layers.push(next);
        next = unescaped(&layers[layers.len() - 1]);
    }
    layers
}

const PIECES: [&str; 3] = ["text", "partial_json", "thinking"];

/// The text of each streamed block with the places of its lines. It comes in pieces that hide what
/// they add up to.
fn streamed(lines: &[Value]) -> Vec<(Vec<usize>, String)> {
    let mut blocks: Vec<(Vec<usize>, String)> = vec![];
    for (place, line) in lines.iter().enumerate() {
        let event = &line["event"];
        if event["type"] == "content_block_start" || blocks.is_empty() {
            blocks.push(Default::default());
        }
        let mut pieces = PIECES.iter().filter_map(|key| event["delta"][key].as_str());
        if let (Some(piece), Some((places, text))) = (pieces.next(), blocks.last_mut()) {
            places.push(place);
            text.push_str(piece);
        }
    }
    blocks
}

/// Says which lines still hold something private, and of what sort. Never the thing itself, since
/// the answer can end up in a pull request.
pub fn leaks(recording: &str, private_names: &[String]) -> Vec<String> {
    let private_names: Vec<String> = private_names.iter().map(|n| n.to_lowercase()).collect();
    let parsed = |line| serde_json::from_str(line).unwrap_or_default();
    let lines: Vec<Value> = recording.lines().map(parsed).collect();
    let blocks = streamed(&lines).into_iter();
    let blocks = blocks.filter_map(|(places, text)| Some((*places.first()?, text)));
    let texts = recording.lines().map(String::from).enumerate();
    let mut leaks = vec![];
    for (place, text) in texts.chain(blocks) {
        let layers = layers(&text);
        let holds = |is_private: &dyn Fn(&str) -> bool| layers.iter().any(|l| is_private(l));
        for (found, what) in [
            (holds(&|l| !homes(l).is_empty()), "a home path"),
            (holds(&|l| !emails(l).is_empty()), "an email address"),
            (holds(&names_another_organization), "another organization"),
            (
                holds(&|l| {
                    let l = l.to_lowercase();
                    private_names.iter().any(|name| l.contains(name.as_str()))
                }),
                "a private name",
            ),
        ] {
            if found {
                leaks.push(format!("line {} holds {what}", place + 1));
            }
        }
    }
    leaks
}

fn cleaned(text: &str, names: &Names) -> String {
    let mut text = text.to_string();
    for (name, instead) in names.iter().filter(|(name, _)| !name.is_empty()) {
        text = text.replace(name, instead);
    }
    for (find, instead) in [(emails as fn(&str) -> Vec<_>, EMAIL), (homes, HOME)] {
        for range in find(&text).into_iter().rev() {
            text.replace_range(range, instead);
        }
    }
    text
}

/// Cleans every string of `value`, and empties each signature.
pub fn clean(value: &mut Value, names: &Names) {
    match value {
        Value::String(text) => *text = cleaned(text, names),
        Value::Array(values) => values.iter_mut().for_each(|v| clean(v, names)),
        Value::Object(fields) => {
            for (key, value) in fields {
                if key == "signature" {
                    *value = "".into();
                }
                clean(value, names);
            }
        }
        _ => {}
    }
}

/// `value` with those of `fields` that it has.
pub fn only(value: &Value, fields: &[&str]) -> Value {
    let has = |field: &&&str| value.get(**field).is_some();
    let kept = fields.iter().filter(has);
    kept.map(|field| (field.to_string(), value[*field].clone()))
        .collect()
}

/// A line with only the fields listed here, so what a later CLI adds never reaches a fixture. `None`
/// is a line of no use to it, such as a hook's, a rate limit or the text of a skill.
fn kept(line: &Value) -> Option<Value> {
    let part = |field: &str, fields: &[&str]| json!({ field: only(&line[field], fields) });
    let (fields, part): (&[&str], _) = match line["type"].as_str()? {
        "system" if line["subtype"] == "init" => (
            &["subtype", "cwd", "session_id", "model", "permissionMode"],
            json!({ "skills": SKILLS }),
        ),
        "user" => {
            let mut blocks = line["message"]["content"].as_array().into_iter().flatten();
            let is_result = blocks.next().is_some_and(|b| b["type"] == "tool_result");
            if line["isReplay"] != true && !is_result {
                return None;
            }
            let part = part("message", &["role", "content"]);
            (&["uuid", "isReplay", "origin"], part)
        }
        "assistant" => (&[], part("message", &["role", "content"])),
        "stream_event" => {
            let kind = line["event"]["type"].as_str()?;
            if !kind.starts_with("content_block") {
                return None;
            }
            let fields = ["type", "index", "delta", "content_block"];
            (&[], part("event", &fields))
        }
        "control_request" => {
            let fields = ["subtype", "tool_name", "input", "tool_use_id"];
            (&["request_id"], part("request", &fields))
        }
        "result" => (
            &["subtype", "is_error", "result", "structured_output"],
            json!({}),
        ),
        _ => return None,
    };
    let mut kept = only(line, &[&["type"], fields].concat());
    kept.as_object_mut()?.extend(part.as_object()?.clone());
    Some(kept)
}

/// The recording of the stream log of one agent.
pub fn stripped(log: &str, names: &Names) -> String {
    let lines = log
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok());
    let mut lines: Vec<Value> = lines.filter_map(|line| kept(&line)).collect();
    for (places, text) in streamed(&lines) {
        let clean = cleaned(&text, names);
        if clean == text {
            continue;
        }
        // The first piece takes all of it, since no other cut is known to hide nothing.
        let mut rest = Some(clean);
        for place in places {
            for key in PIECES {
                if let Some(piece) = lines[place]["event"]["delta"].get_mut(key) {
                    *piece = rest.take().unwrap_or_default().into();
                }
            }
        }
    }
    let line = |mut line: Value| {
        clean(&mut line, names);
        format!("{line}\n")
    };
    lines.into_iter().map(line).collect()
}

/// `text` with every GUID replaced by a number, the same one wherever the same GUID stands.
pub fn with_numbered_ids(text: &str) -> String {
    const DASHES: [usize; 4] = [8, 13, 18, 23];
    let is_id = |id: &[u8]| {
        let fits = |(at, c): (usize, &u8)| match DASHES.contains(&at) {
            true => *c == b'-',
            false => c.is_ascii_hexdigit(),
        };
        id.iter().enumerate().all(fits)
    };
    let found = text.as_bytes().windows(36).enumerate();
    let found: Vec<usize> = found
        .filter(|(_, id)| is_id(id))
        .map(|(at, _)| at)
        .collect();
    let mut seen: Vec<String> = vec![];
    let mut numbered = text.to_string();
    for at in found {
        let id = text[at..at + 36].to_lowercase();
        let place = seen.iter().position(|s| *s == id).unwrap_or_else(|| {
            seen.push(id);
            seen.len() - 1
        });
        let number = format!("00000000-0000-0000-0000-{:012}", place + 1);
        numbered.replace_range(at..at + 36, &number);
    }
    numbered
}

/// Puts the recording in place of the fixture `name` only when nothing private is left in it.
pub fn replace_fixture(
    fixtures: &Path,
    candidates: &Path,
    name: &str,
    recording: &str,
    private_names: &[String],
) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("could not write the recording of {name}: {e}");
    let candidate = candidates.join(name);
    std::fs::create_dir_all(candidates).map_err(failed)?;
    std::fs::write(&candidate, recording).map_err(failed)?;
    let leaks = leaks(recording, private_names);
    if !leaks.is_empty() {
        return Err(format!(
            "{name} stays as it is, since the recording still holds private data. See {name} in \
             target/live:\n{}",
            leaks.join("\n")
        ));
    }
    std::fs::copy(candidate, fixtures.join(name)).map_err(failed)?;
    Ok(())
}

/// What the host makes of a Claude recording, in order. The tests lean on it, so a new recording
/// has to give the same.
pub fn seen(recording: &str) -> Vec<String> {
    let mut seen = Vec::new();
    for line in recording.lines() {
        match parse(line.as_bytes()) {
            Line::Init { skills } => seen.push(format!("loaded {}", skills.join(", "))),
            Line::Events(events) | Line::Read { events, .. } => {
                seen.extend(events.into_iter().filter_map(|e| match e {
                    Event::Message { role, .. } => Some(format!("{role} message")),
                    Event::ToolCall { name, .. } => Some(format!("call {name}")),
                    Event::ToolResult { error, .. } => Some(format!("result, error {error}")),
                    _ => None,
                }))
            }
            Line::Asking(asking) => seen.push(format!("asks {}", asking.questions[0].header)),
            Line::Denied { reason, .. } => seen.push(format!("denied: {reason}")),
            Line::AskingCanceled => seen.push("canceled".into()),
            Line::BackgroundTasks(_) | Line::MovedToBackground(_) => {}
            Line::Result(outcome) => seen.push(match outcome {
                Ok(Some(outcome)) => format!("{:?}", outcome.status),
                other => format!("{other:?}"),
            }),
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_caught(text: &str) -> bool {
        !leaks(text, &["Initech".into()]).is_empty()
    }

    #[test]
    fn every_sort_of_private_data_is_caught_in_every_spelling() {
        let planted = [
            "/Users/ann/dev/barn",
            "/home/ann/dev/barn",
            "file:///Users/ann",
            r"C:\Users\ann\barn",
            "/tmp/claude/-Users-ann-dev-barn/tasks",
            "/private/var/folders/x1/abc123/T/repo",
            "/tmp/claude/-private-var-folders-x1-abc123-T-repo/tasks",
            "mail ann.lee+farm@corp.example.org now",
            "https://ann@corp.io/barn",
            "https://dev.azure.com/globex/_apis",
            "git@ssh.dev.azure.com:v3/globex/barn/barn",
            "ssh://git@ssh.dev.azure.com/v3/globex/barn/barn",
            "https://globex.visualstudio.com/DefaultCollection",
            "globex@vs-ssh.visualstudio.com:v3/globex/barn",
            "https://github.com/globex/barn",
            "git@github.com:globex/barn.git",
            "the wiki of INITECH says",
        ];
        for secret in planted {
            assert!(is_caught(secret), "{secret}");
            let percent =
                percent_encoding::utf8_percent_encode(secret, percent_encoding::NON_ALPHANUMERIC)
                    .to_string();
            let unicode = secret.chars().map(|c| match c.is_alphanumeric() {
                true => c.to_string(),
                false => format!("\\u{:04x}", c as u32),
            });
            let entities = secret.chars().map(|c| match c.is_alphanumeric() {
                true => c.to_string(),
                false => format!("&#{};", c as u32),
            });
            let nested = json!({"result": json!({"a": secret}).to_string()}).to_string();
            for spelling in [
                json!([secret]).to_string(),
                json!([nested]).to_string(),
                secret.replace('/', "\\/"),
                json!([secret.replace('/', "\\/")]).to_string(),
                percent.replace('%', "%25"),
                format!("https://example.com/?next={percent}"),
                percent,
                json!([unicode.collect::<String>()]).to_string(),
                entities.collect(),
                json!({secret: 1}).to_string(),
            ] {
                assert!(is_caught(&spelling), "{spelling}");
            }
        }
    }

    #[test]
    fn the_whole_id_of_a_temporary_folder_is_cleaned() {
        for folder in [
            "/private/var/folders/x1/abc_123/T/repo",
            r"\var\folders\x1\abc_123\T",
            "/var/folders/x1/abc_123",
            "-private-var-folders-x1-abc-123-T-repo",
        ] {
            let clean = cleaned(folder, &[]);
            assert!(!clean.contains("123") && !clean.contains("x1"), "{clean}");
        }
    }

    #[test]
    fn what_a_fixture_may_hold_is_not_caught() {
        for fine in [
            "/work/widgets/README.md",
            "/work/dev",
            "dev@example.com",
            "git@github.com:kurokeita/agents_farm.git",
            "https://github.com/kurokeita/agents_farm/issues/1",
            "https://dev.azure.com/acme/agents-farm. Then",
            "https://acme.visualstudio.com/agents-farm",
            "pnpm@12.14.0 and @types/node",
            "the take-home-pay of all active-users-list",
            "Run `gh issue edit N --add-assignee \"@me\"`",
        ] {
            assert!(!is_caught(fine), "{fine}");
        }
    }

    #[test]
    fn the_committed_fixtures_hold_nothing_private() {
        for fixture in [
            include_str!("../../fakes/fixtures/claude-triage.jsonl"),
            include_str!("../../fakes/fixtures/azure-poll.json"),
            include_str!("../../fakes/fixtures/github-issues-paged.json"),
        ] {
            assert_eq!(leaks(fixture, &[]), [""; 0]);
        }
    }

    fn piece(text: &str) -> Value {
        json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0,
            "delta": {"type": "input_json_delta", "partial_json": text}}})
    }

    fn log(lines: &[Value]) -> String {
        lines.iter().map(|line| format!("{line}\n")).collect()
    }

    #[test]
    fn a_path_cut_into_streamed_pieces_is_caught_and_cleaned() {
        let start = json!({"type": "stream_event", "event": {"type": "content_block_start"}});
        let pieces = ["{\"file\": \"/Us", "ers/an", "n/barn\"}"].map(piece);
        let cut = log(&[&[start], &pieces[..]].concat());
        assert_eq!(leaks(&cut, &[]), ["line 2 holds a home path"]);

        let clean = stripped(&cut, &[]);

        assert_eq!(leaks(&clean, &[]), [""; 0]);
        assert_eq!(clean.lines().count(), 4, "each piece keeps its line");
        assert!(
            clean.contains(r#"{\"file\": \"/work/dev/barn\"}"#),
            "{clean}"
        );
    }

    #[test]
    fn a_claude_recording_loses_its_account_and_machine_data() {
        let nested = json!({"path": "/Users/ann/x", "by": "ann@corp.io"}).to_string();
        let recorded = log(&[
            json!({"type": "system", "subtype": "hook_response", "output": "Initech"}),
            json!({"type": "system", "subtype": "init", "cwd": "/tmp/repo", "model": "haiku",
                "tools": ["mcp__initech"], "skills": ["initech:deploy"], "plugins": ["initech"],
                "slash_commands": ["initech"], "mcp_servers": ["initech"], "memory": "/Users/ann"}),
            json!({"type": "rate_limit_event", "rate_limit_info": {"org": "Initech"}}),
            json!({"type": "user", "isSynthetic": true,
                "message": {"role": "user", "content": [{"type": "text", "text": "skill text"}]}}),
            json!({"type": "assistant", "account": "Initech", "message": {"role": "assistant",
                "id": "msg_1", "content": [
                    {"type": "thinking", "thinking": "At /tmp/repo", "signature": "c2VjcmV0"},
                    {"type": "tool_use", "id": "t", "name": "Read",
                        "input": {"file_path": "/tmp/repo/README.md"}}]}}),
            json!({"type": "stream_event", "event": {"type": "content_block_delta",
                "delta": {"type": "signature_delta", "signature": "c2VjcmV0"}}}),
            json!({"type": "user", "tool_use_result": "Initech", "message": {"role": "user",
                "content": [{"type": "tool_result", "tool_use_id": "t", "content": nested}]}}),
            json!({"type": "a_new_type", "account": "Initech"}),
            json!({"type": "result", "subtype": "success", "is_error": false, "account": "Initech",
                "result": nested, "structured_output": {"status": "done", "summary": nested}}),
        ]);
        let names = [("/tmp/repo".into(), "/work/widgets".into())];

        let clean = stripped(&recorded, &names);

        assert_eq!(leaks(&clean, &["Initech".into(), "/tmp".into()]), [""; 0]);
        for gone in ["c2VjcmV0", "skill text", "msg_1", "mcp"] {
            assert!(!clean.contains(gone), "{gone}: {clean}");
        }
        assert!(clean.contains("/work/widgets/README.md"));
        let expected = [
            &format!("loaded {}", SKILLS.join(", ")),
            "call Read",
            "result, error false",
            "Done",
        ];
        assert_eq!(seen(&clean), expected);
    }

    #[test]
    fn stripping_keeps_all_that_the_host_reads() {
        let committed = include_str!("../../fakes/fixtures/claude-triage.jsonl");
        let read = |recording: &str| -> Vec<Line> {
            let lines = recording.lines().map(|line| parse(line.as_bytes()));
            lines.filter(|line| *line != Line::Events(vec![])).collect()
        };
        assert_eq!(read(&stripped(committed, &[])), read(committed));
    }

    #[test]
    fn the_same_id_gets_the_same_number_everywhere() {
        let [a, b] =
            ["0a1b2c3d", "ffffffff"].map(|start| format!("{start}-1111-2222-3333-444455556666"));
        let text = format!("x/{a}%2f{b}%2f7 {}", a.to_uppercase());
        let [one, two] = [1, 2].map(|n| format!("00000000-0000-0000-0000-{n:012}"));
        assert_eq!(
            with_numbered_ids(&text),
            format!("x/{one}%2f{two}%2f7 {one}")
        );
    }

    #[test]
    fn a_fixture_is_replaced_only_by_a_recording_that_passes_the_check() {
        let folder = tempfile::tempdir().unwrap();
        let (fixtures, candidates) = (folder.path(), folder.path().join("candidates"));
        let fixture = fixtures.join("poll.json");
        std::fs::write(&fixture, "old").unwrap();
        let replace = |recording| {
            let private = ["Initech".to_string()];
            replace_fixture(fixtures, &candidates, "poll.json", recording, &private)
        };

        let refused = replace("{\n\"by\": \"ann@corp.io\"}").unwrap_err();

        assert!(
            refused.contains("line 2 holds an email address"),
            "{refused}"
        );
        assert!(!refused.contains("ann"), "{refused}");
        assert_eq!(std::fs::read_to_string(&fixture).unwrap(), "old");
        assert!(replace("{\"by\": \"initech\"}").is_err());
        assert_eq!(std::fs::read_to_string(&fixture).unwrap(), "old");
        replace("{\"by\": \"dev@example.com\"}").unwrap();
        let replaced = std::fs::read_to_string(&fixture).unwrap();
        assert_eq!(replaced, "{\"by\": \"dev@example.com\"}");
    }
}
