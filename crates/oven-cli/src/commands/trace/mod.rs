//! `oven trace`: saved runs, and what one of them did.

pub(crate) mod render;

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args as ClapArgs, Subcommand};
use oven_app::AppError;
use oven_app::trace;

use crate::commands::report;

const SECONDS_PER_DAY: u64 = 24 * 60 * 60;

#[derive(Debug, ClapArgs)]
pub(crate) struct Args {
    #[command(subcommand)]
    command: TraceCommand,
}

#[derive(Debug, Subcommand)]
enum TraceCommand {
    /// List saved runs, newest first
    Ls(LsArgs),
    /// Show what one run did, as a tree of agents, turns and steps
    Show(ShowArgs),
    /// Summarize each retained run, newest first
    Stats,
    /// Remove the trace of one run
    Rm(RmArgs),
    /// Prune temporary runs without sessions
    Prune(PruneArgs),
}

#[derive(Debug, ClapArgs)]
struct LsArgs {
    /// Only the runs of this session
    #[arg(long, value_name = "ID")]
    session: Option<String>,
}

#[derive(Debug, ClapArgs)]
struct ShowArgs {
    /// The run ID. Defaults to the most recently started run.
    #[arg(value_name = "ID", conflicts_with = "session")]
    id: Option<String>,
    /// Every run of this session, oldest first
    #[arg(long, value_name = "ID")]
    session: Option<String>,
    /// Include what was said: the text of the turn and its reasoning
    #[arg(long)]
    text: bool,
    /// Only show failures, refusals and cancellations with their ancestors
    #[arg(long)]
    failed: bool,
    /// Show the last N events only
    #[arg(long, value_name = "N")]
    tail: Option<usize>,
}

#[derive(Debug, ClapArgs)]
struct RmArgs {
    /// The id of the run
    #[arg(value_name = "ID")]
    id: String,
}

#[derive(Debug, ClapArgs)]
struct PruneArgs {
    /// Keep the newest N runs and remove the rest
    #[arg(long, value_name = "N")]
    keep: Option<usize>,
    /// Remove the runs that were last written longer ago than this
    #[arg(long, value_name = "DAYS")]
    older_than: Option<u64>,
}

pub(crate) async fn run(args: &Args, root: &Path) -> ExitCode {
    report(execute(args, root).await)
}

async fn execute(args: &Args, root: &Path) -> Result<String, AppError> {
    let dir = oven_app::dirs::traces_dir()
        .ok_or_else(|| AppError::Runtime("cannot locate Oven home".into()))?;
    let temporary = dir.join("runs");
    let session = match &args.command {
        TraceCommand::Ls(ls) => ls.session.as_deref(),
        TraceCommand::Show(show) => show.session.as_deref(),
        _ => None,
    };
    if let Some(id) = session
        && let Some(sessions) = oven_app::dirs::sessions_dir()
        && oven_app::session::Session::file_path(&sessions, id)?.is_file()
    {
        trace::migrate_session(&dir, root, id).await?;
    }
    match &args.command {
        TraceCommand::Stats => stats(&dir, &temporary).await,
        TraceCommand::Ls(_) => {
            let traces = trace::catalog(&dir, session).await?;
            Ok(render::list(&traces))
        }
        TraceCommand::Show(show) => {
            if let Some(id) = session
                && trace::trace_path(&dir, id).is_file()
            {
                let traces = trace::read_session(&dir, id, show.tail).await?;
                return Ok(render::session(&traces, show.text, show.failed));
            }
            let rows = trace::catalog(&dir, session).await?;
            if session.is_some() {
                let traces = match rows.first().and_then(|r| r.session_id.as_deref()) {
                    Some(id) => trace::read_session(&dir, id, show.tail).await?,
                    None => vec![],
                };
                return Ok(render::session(&traces, show.text, show.failed));
            }
            let selected = match show.id.as_deref() {
                Some(id) => select(&rows, id)?,
                None => match rows.first() {
                    Some(row) => vec![row],
                    None => return Ok("no traces".into()),
                },
            };
            let mut output = Vec::new();
            for row in selected {
                let trace = load(&dir, row, show.tail).await?;
                output.push(render::tree_filtered(&trace, show.text, show.failed));
            }
            Ok(output.join("\n"))
        }
        TraceCommand::Rm(rm) => {
            let rows = trace::catalog(&dir, None).await?;
            for row in select(&rows, &rm.id)? {
                match &row.session_id {
                    Some(id) => trace::remove_history_run(&dir, id, &row.id).await?,
                    None => trace::remove_trace(&temporary, &row.id).await?,
                }
            }
            Ok(format!("removed the trace of {}", rm.id))
        }
        TraceCommand::Prune(prune) => {
            if prune.keep.is_none() && prune.older_than.is_none() {
                return Err(AppError::Runtime(
                    "say what to prune: --keep or --older-than".into(),
                ));
            }
            if prune.keep == Some(0) {
                return Err(AppError::Runtime(
                    "say how many to keep: 0 would remove every trace, and 0 elsewhere means \
                     keep them all — use --older-than to age them out"
                        .into(),
                ));
            }
            let older_than = prune
                .older_than
                .map(|days| Duration::from_secs(days.saturating_mul(SECONDS_PER_DAY)));
            let removed = trace::prune_traces(&temporary, prune.keep, older_than).await?;
            let plural = if removed == 1 { "trace" } else { "traces" };
            Ok(format!("removed {removed} {plural}"))
        }
    }
}

async fn stats(dir: &Path, temporary: &Path) -> Result<String, AppError> {
    // Read each session once, even if it contains many resumed runs.
    let mut rows = Vec::new();
    for folder in [dir, temporary] {
        for file in trace::list_traces(folder).await? {
            let result = if folder == dir {
                trace::read_session(folder, &file.id, None).await
            } else {
                trace::read_trace(folder, &file.id, None)
                    .await
                    .map(|t| vec![t])
            };
            match result {
                Ok(traces) => {
                    for trace in traces {
                        let id = trace
                            .run
                            .as_ref()
                            .map_or(file.id.as_str(), trace::TraceRun::id);
                        let at = trace.run.as_ref().map(trace::TraceRun::started_at);
                        let mut row = format!("{id} · {}", render::summary(&trace));
                        if trace.damaged > 0 {
                            row.push_str(&format!(" · {} damaged", trace.damaged));
                        }
                        rows.push((at, row));
                    }
                }
                Err(error) => rows.push((file.started_at, format!("{} · {error}", file.id))),
            }
        }
    }
    rows.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    Ok(if rows.is_empty() {
        "no traces".into()
    } else {
        rows.into_iter()
            .map(|(_, row)| row)
            .collect::<Vec<_>>()
            .join("\n")
    })
}

async fn load(
    dir: &Path,
    row: &trace::TraceSummary,
    tail: Option<usize>,
) -> Result<trace::Trace, trace::TraceError> {
    match &row.session_id {
        Some(id) => trace::history_run(dir, id, &row.id, tail).await,
        None => trace::read_trace(&dir.join("runs"), &row.id, tail).await,
    }
}

fn select<'a>(
    rows: &'a [trace::TraceSummary],
    id: &str,
) -> Result<Vec<&'a trace::TraceSummary>, trace::TraceError> {
    let exact = rows.iter().any(|r| r.id == id);
    let found: Vec<_> = rows
        .iter()
        .filter(|r| {
            if exact {
                r.id == id
            } else {
                !id.is_empty() && r.id.starts_with(id)
            }
        })
        .collect();
    let Some(first) = found.first() else {
        return Err(trace::TraceError::NoSuchTrace { id: id.into() });
    };
    if found.iter().any(|r| r.id != first.id) {
        return Err(trace::TraceError::AmbiguousTrace {
            id: id.into(),
            candidates: found
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: TraceCommand,
    }

    #[test]
    fn latest_trace_and_failure_filter_need_no_id() {
        let cli = Cli::try_parse_from(["trace", "show", "--failed"]).unwrap();
        assert!(matches!(
            cli.command,
            TraceCommand::Show(ShowArgs {
                id: None,
                session: None,
                failed: true,
                ..
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["trace", "stats"]).unwrap().command,
            TraceCommand::Stats
        ));
    }

    #[test]
    fn a_session_names_the_runs_of_that_session() {
        let cli = Cli::try_parse_from(["trace", "ls", "--session", "3e4f5678"]).unwrap();

        let TraceCommand::Ls(ls) = cli.command else {
            panic!("expected a listing");
        };
        assert_eq!(ls.session.as_deref(), Some("3e4f5678"));
    }

    #[test]
    fn a_run_is_still_shown_by_its_id() {
        let cli = Cli::try_parse_from(["trace", "show", "a3f9c2b1d4e7"]).unwrap();

        let TraceCommand::Show(show) = cli.command else {
            panic!("expected a run");
        };
        assert_eq!(show.id.as_deref(), Some("a3f9c2b1d4e7"));
        assert!(show.session.is_none());
    }

    #[test]
    fn a_session_shows_every_run_of_it() {
        let cli = Cli::try_parse_from(["trace", "show", "--session", "3e4f5678"]).unwrap();

        let TraceCommand::Show(show) = cli.command else {
            panic!("expected a session");
        };
        assert!(show.id.is_none());
        assert_eq!(show.session.as_deref(), Some("3e4f5678"));
    }

    #[test]
    fn a_run_and_a_session_cannot_both_be_asked_for() {
        assert!(
            Cli::try_parse_from(["trace", "show", "a3f9c2b1d4e7", "--session", "3e4f5678"])
                .is_err(),
            "a run and a session are two different things"
        );
    }
}
