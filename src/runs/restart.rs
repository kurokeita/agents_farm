//! What the factory before this one left behind: its agents end, its runs at work come up paused and
//! its waiting line goes on.

use std::sync::Arc;

use serde_json::json;

use super::{
    Run, Start, finish, first_turns, go_on_from_line, reported, stage_in, stage_outcome,
    start_from_line, teardown,
};
use crate::farmhands::Request;
use crate::inbox::INTERRUPTED;
use crate::poll;
use crate::processes::kill_tree;
use crate::projects::AppState;
use crate::run_settings::RunSettings;
use crate::stages::Stage;
use crate::stream::{Outcome, Status};
use crate::tracker_writes;
use crate::transcript::AgentFiles;

/// An agent or a script that began and has no outcome: the factory ended before it did.
struct CutOff {
    id: i64,
    run: i64,
    stage: Stage,
    process: Option<(u32, String)>,
    files: AgentFiles,
}

/// Before the first request and the first poll, which would find runs at work that are not.
pub async fn recover(state: &Arc<AppState>) {
    let cut_off = cut_off_agents(state);
    for agent in &cut_off {
        if let Some((pid, started)) = &agent.process {
            kill_tree(*pid, started).await;
        }
    }
    let ended = settle(state, cut_off);
    state.start_polls();
    for (run, outcome) in ended {
        let state = state.clone();
        // It can write to the tracker, which must not hold up the first request.
        tokio::spawn(async move {
            if let Err(e) = finish(&state, &run, &outcome).await {
                eprintln!("{e}");
            }
            poll::refresh(&state, run.project.id);
        });
    }
    start_line(state);
}

fn cut_off_agents(state: &AppState) -> Vec<CutOff> {
    let agents = "SELECT id, run_id, stage, pid, COALESCE(pid_started, '') FROM agents ORDER BY id";
    let mut agents = state.rows(agents, [], |r| {
        let (id, run) = (r.get(0)?, r.get(1)?);
        let pid: Option<u32> = r.get(3)?;
        Ok(CutOff {
            id,
            run,
            stage: stage_in(r, 2)?,
            process: pid.zip(r.get(4)?),
            files: AgentFiles::of(state, run, id),
        })
    });
    agents.retain(|a| !a.files.outcome.exists() && (a.process.is_some() || a.files.log.exists()));
    agents
}

/// Returns the runs that have only their end left. An agent without a report gets its outcome last,
/// so that a restart in the middle of this finds it cut off again.
fn settle(state: &Arc<AppState>, mut cut_off: Vec<CutOff>) -> Vec<(Run, Outcome)> {
    teardown::drop_waiting(state);
    for agent in &cut_off {
        if agent.stage == Stage::Teardown {
            teardown::report_cut_off(state, agent.run);
        }
        if let Err(e) = state.close_questions(agent.id, true) {
            eprintln!("could not close the questions of agent {}: {e}", agent.id);
        }
    }
    let writes = tracker_writes::are_on();
    cut_off.retain(|agent| {
        let report = reported(agent.stage, &agent.files.report, writes);
        let accepted = report.ok().filter(|_| !agent.stage.is_read_only());
        accepted.is_none_or(|outcome| !write_outcome(agent, &outcome))
    });
    let at_work = "SELECT id FROM runs WHERE state = 'running' ORDER BY id";
    let at_work: Vec<i64> = state.rows(at_work, [], |r| r.get(0));
    let runs = at_work.into_iter().filter_map(|id| state.run(id));
    let ended = runs.filter_map(|run| settle_run(state, run)).collect();
    let interrupted = "A restart of the factory interrupted the agent.";
    for agent in &cut_off {
        write_outcome(agent, &Outcome::new(Status::Failed, interrupted));
    }
    ended
}

fn write_outcome(agent: &CutOff, outcome: &Outcome) -> bool {
    let written = std::fs::write(&agent.files.outcome, json!(outcome).to_string());
    if let Err(e) = &written {
        eprintln!("could not write the outcome of agent {}: {e}", agent.id);
    }
    written.is_ok()
}

/// Pauses the run, or returns it when its last stage got done.
fn settle_run(state: &Arc<AppState>, run: Run) -> Option<(Run, Outcome)> {
    if is_before_its_stage(state, &run) {
        pause_before_its_stage(state, &run);
        return None;
    }
    let outcomes = run.agents.iter().map(|agent| {
        let outcome = state.outcome_of(run.id, agent.id);
        outcome.filter(|outcome| outcome.status != Status::Interrupted)
    });
    let Some(outcomes) = outcomes.collect::<Option<Vec<_>>>() else {
        let stage = run.stage.name();
        let body = format!(
            "The factory restarted while the {stage} stage was under way. Retry stage runs it again."
        );
        pause(state, &run, INTERRUPTED, &body);
        return None;
    };
    let outcome = stage_outcome(outcomes, false);
    if outcome.status != Status::Done {
        pause(state, &run, outcome.status.name(), &outcome.summary);
        return None;
    }
    let Some(next) = run.stage.next(&state.review_of(&run)) else {
        return Some((run, outcome));
    };
    match state.enter_stage(&run, next) {
        Ok(run) => pause_before_its_stage(state, &run),
        Err(e) => pause(state, &run, Status::Failed.name(), &e),
    }
    None
}

/// The stage before it got done, and no agent of this one ever began.
fn is_before_its_stage(state: &AppState, run: &Run) -> bool {
    let of_the_run = "SELECT id, stage = ?2 FROM agents WHERE run_id = ?1";
    let agents: Vec<(i64, bool)> = state.rows(of_the_run, (run.id, run.stage.name()), |r| {
        Ok((r.get(0)?, r.get(1)?))
    });
    let (own, earlier): (Vec<_>, Vec<_>) = agents.into_iter().partition(|(_, own)| *own);
    let began = |(id, _): &(i64, bool)| AgentFiles::of(state, run.id, *id).log.exists();
    !earlier.is_empty() && !own.iter().any(began)
}

/// The prompt that waits in an agent that nobody interrupted is what makes the Notice offer Continue.
fn pause_before_its_stage(state: &Arc<AppState>, run: &Run) {
    for turn in first_turns(state, run) {
        let wait = "UPDATE agents SET unread_prompt = ?1, interrupted = NULL WHERE id = ?2";
        let agent = run.agents[turn.place].id;
        let stored = state.db.lock().unwrap().execute(wait, (turn.prompt, agent));
        if let Err(e) = stored {
            eprintln!("could not store the prompt of agent {agent}: {e}");
        }
    }
    let stage = run.stage.name();
    let body = format!(
        "The factory restarted between two stages. The one before got done, and Continue starts the {stage} stage."
    );
    pause(state, run, INTERRUPTED, &body);
}

fn pause(state: &Arc<AppState>, run: &Run, reason: &str, body: &str) {
    if let Err(e) = state.pause_run(run, Some((reason, body))) {
        eprintln!("could not pause run {}: {e}", run.id);
    }
}

/// Runs that have started go first, then the oldest request. Each waits in a task of its own, so one
/// that fails holds up no other.
fn start_line(state: &Arc<AppState>) {
    let waiting = "SELECT id, project_id, work_item, stage, tracker_url, run_settings,
            EXISTS (SELECT 1 FROM agents a WHERE a.run_id = runs.id) AS started
         FROM runs WHERE state = 'waiting' ORDER BY started DESC, requested_at, id";
    type Waiting = (i64, (i64, i64), Stage, String, Option<String>, bool);
    let waiting: Vec<Waiting> = state.rows(waiting, [], |r| {
        let of = (r.get(1)?, r.get(2)?);
        let stage = stage_in(r, 3)?;
        Ok((r.get(0)?, of, stage, r.get(4)?, r.get(5)?, r.get(6)?))
    });
    for (id, of, stage, tracker_url, settings, started) in waiting {
        let request = Request {
            of,
            run: Some(id),
            started,
            planted: !started && state.is_from_the_seed_bag(of),
        };
        let farmhand = state.ask_for_farmhand(request);
        if started {
            tokio::spawn(go_on_from_line(state.clone(), id, farmhand));
        } else if let Some(mut before) = state.project(of.0) {
            before.tracker_url = tracker_url;
            let start = Start {
                stage,
                settings: RunSettings::stored(settings),
                waited: Some(id),
            };
            tokio::spawn(start_from_line(
                state.clone(),
                before,
                of.1,
                start,
                farmhand,
            ));
        }
    }
}
