//! Only the server holding server.lock can reserve an occurrence.
//! The last run is projected for the wire protocol. Previous runs remain on disk.
use oven_proto::schedule::{Outcome, Run, Schedule};
use oven_store::{Result, Transaction, import, legacy, state, state_path};
use std::path::Path;

fn write_task(tx: &Transaction<'_>, pos: usize, row: &Schedule) -> Result<()> {
    tx.execute("INSERT INTO schedules VALUES(?1,?2,?3,?4)
        ON CONFLICT(id) DO UPDATE SET position=excluded.position,task=excluded.task,next=excluded.next
        WHERE position<>excluded.position OR task<>excluded.task OR next IS NOT excluded.next",
        (&row.id,pos as i64,serde_json::to_string(&row.task)?,row.next))?;
    Ok(())
}

fn reserve(tx: &Transaction<'_>, id: &str, run: &Run) -> Result<()> {
    tx.execute(
        "INSERT INTO schedule_runs(schedule,started,session,outcome) VALUES(?1,?2,?3,?4)",
        (
            id,
            run.started,
            &run.session,
            serde_json::to_string(&run.outcome)?,
        ),
    )?;
    Ok(())
}

pub(super) fn load(path: &Path) -> Result<Vec<Schedule>> {
    let home = path.parent().unwrap();
    if !state_path(home).try_exists()? && !path.try_exists()? {
        return Ok(vec![]);
    }
    state(home, |tx| {
        if !tx.column_exists(None, "schedule_runs", "finished")? {
            tx.execute("ALTER TABLE schedule_runs ADD COLUMN finished INTEGER", [])?;
        }
        if import(tx, "schedules", "")? {
            for (pos, row) in legacy::<Vec<Schedule>>(path)?.iter().enumerate() {
                write_task(tx, pos, row)?;
                if let Some(run) = &row.last {
                    reserve(tx, &row.id, run)?;
                }
            }
        }
        tx.execute(
            "UPDATE schedule_runs SET outcome=?1,finished=unixepoch() WHERE outcome=?2",
            [
                serde_json::to_string(&Outcome::Interrupted)?,
                serde_json::to_string(&Outcome::Running)?,
            ],
        )?;
        let mut query = tx.prepare(
            "SELECT s.id,s.task,s.next,r.started,r.session,r.outcome
            FROM schedules s LEFT JOIN schedule_runs r ON r.id=(
              SELECT id FROM schedule_runs WHERE schedule=s.id ORDER BY id DESC LIMIT 1
            ) ORDER BY s.position",
        )?;
        let mut rows = query.query([])?;
        let mut tasks = vec![];
        while let Some(row) = rows.next()? {
            let last = match row.get::<_, Option<i64>>(3)? {
                None => None,
                Some(started) => Some(Run {
                    started,
                    session: row.get(4)?,
                    outcome: serde_json::from_str(&row.get::<_, String>(5)?)?,
                }),
            };
            tasks.push(Schedule {
                id: row.get(0)?,
                task: serde_json::from_str(&row.get::<_, String>(1)?)?,
                next: row.get(2)?,
                last,
            });
        }
        Ok(tasks)
    })
}

pub(super) fn save(
    path: &Path,
    tasks: &[Schedule],
    launch: Option<&str>,
    removed: Option<&str>,
) -> Result<()> {
    state(path.parent().unwrap(), |tx| {
        import(tx, "schedules", "")?;
        if let Some(id) = removed {
            tx.execute("DELETE FROM schedules WHERE id=?1", [id])?;
        }
        for (pos, row) in tasks.iter().enumerate() {
            write_task(tx, pos, row)?;
            let Some(run) = &row.last else { continue };
            if launch == Some(row.id.as_str()) {
                reserve(tx, &row.id, run)?;
            } else {
                tx.execute("UPDATE schedule_runs SET session=?1,outcome=?2,
                    finished=CASE WHEN outcome<>?2 THEN unixepoch() ELSE finished END
                    WHERE id=(SELECT id FROM schedule_runs WHERE schedule=?3 ORDER BY id DESC LIMIT 1)
                    AND (session IS NOT ?1 OR outcome<>?2)",
                    (&run.session,serde_json::to_string(&run.outcome)?,&row.id))?;
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn results_include_runs_finishing_after_desktop_exit() {
        use oven_store::desktop::scheduled_results;

        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let path = home.join("schedules.json");
        // Simulate a database from before completion timestamps were recorded.
        state(home, |tx| {
            tx.execute("ALTER TABLE schedule_runs DROP COLUMN finished", [])?;
            tx.execute("INSERT INTO schedules VALUES('job',0,?1,NULL)", [
                serde_json::json!({"root":home,"name":"job","prompt":"hello","timing":{"Minutes":1}}).to_string()
            ])?;
            tx.execute("INSERT INTO schedule_runs(schedule,started,session,outcome) VALUES('job',1,'old',?1)",
                [serde_json::to_string(&Outcome::Completed)?])?;
            Ok(())
        }).unwrap();
        let since = 2;
        assert!(scheduled_results(home, since).unwrap().is_empty());
        let mut tasks = load(&path).unwrap();
        assert_eq!(scheduled_results(home, 1).unwrap()[0].0, "old");
        tasks[0].last = Some(Run {
            started: 1,
            session: None,
            outcome: Outcome::Running,
        });
        save(&path, &tasks, Some("job"), None).unwrap();
        tasks[0].last.as_mut().unwrap().session = Some("late".into());
        save(&path, &tasks, None, None).unwrap();
        assert!(scheduled_results(home, since).unwrap().is_empty());
        tasks[0].last.as_mut().unwrap().outcome = Outcome::Completed;
        save(&path, &tasks, None, None).unwrap();
        assert_eq!(
            scheduled_results(home, since).unwrap(),
            vec![(
                "late".to_owned(),
                serde_json::to_string(&Outcome::Completed).unwrap()
            )]
        );
    }

    #[test]
    fn same_second_occurrences_are_distinct_and_interruption_is_durable() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("schedules.json");
        let data = serde_json::json!([{
            "id":"job","task":{"root":tmp.path(),"name":"job","prompt":"hello","timing":{"Minutes":1}},
            "next":61,"last":{"started":1,"session":"old","outcome":"Completed"}
        }]);
        std::fs::write(&path, data.to_string()).unwrap();
        let mut rows = load(&path).unwrap();
        rows[0].last = Some(Run {
            started: 1,
            session: None,
            outcome: Outcome::Running,
        });
        save(&path, &rows, Some("job"), None).unwrap();
        rows[0].last.as_mut().unwrap().session = Some("new".into());
        save(&path, &rows, None, None).unwrap();
        for _ in 0..2 {
            let latest = load(&path).unwrap().pop().unwrap().last.unwrap();
            assert_eq!(latest.outcome, Outcome::Interrupted);
            assert_eq!(latest.session.as_deref(), Some("new"));
        }
        let count = || {
            state(tmp.path(), |tx| {
                Ok(tx.query_row("SELECT count(*) FROM schedule_runs", [], |r| {
                    r.get::<_, i64>(0)
                })?)
            })
            .unwrap()
        };
        assert_eq!(count(), 2);
        let missed = oven_store::desktop::scheduled_results(tmp.path(), 2).unwrap();
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0].0, "new");
        save(&path, &[], None, Some("job")).unwrap();
        assert!(load(&path).unwrap().is_empty());
        assert_eq!(count(), 0);
    }
}
