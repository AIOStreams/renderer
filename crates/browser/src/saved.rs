use rusqlite::{Connection, Result, ToSql, params};
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};

/// One request to the page's databases, its keys and values in JSON.
pub struct Job {
    pub kind: String,
    /// The database and the store in it.
    pub store: String,
    pub key: String,
    pub value: String,
    /// Gets JSON, or nothing when there is no reading or writing it.
    pub done: Box<dyn FnOnce(Option<String>) + Send>,
}

/// Keeps the page's databases in one file, on a thread of its own.
pub fn start(path: PathBuf) -> Sender<Job> {
    let (to, from) = channel::<Job>();
    let work = move || {
        let db = open(path)
            .inspect_err(|e| log::error!("the page can't save anything: {e}"))
            .ok();
        while let Ok(first) = from.recv() {
            let jobs: Vec<Job> = std::iter::once(first).chain(from.try_iter()).collect();
            // Each write to flash costs, so what has queued up goes at once.
            let transaction = db.as_ref().filter(|_| jobs.len() > 1);
            if let Some(db) = transaction {
                let _ = db.execute_batch("begin");
            }
            for job in jobs {
                let answer = db.as_ref().and_then(|db| run(db, &job).ok());
                (job.done)(answer);
            }
            if let Some(db) = transaction {
                let _ = db.execute_batch("commit");
            }
        }
    };
    std::thread::Builder::new()
        .name("saved".into())
        .spawn(work)
        .unwrap();
    to
}

fn open(path: PathBuf) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.execute_batch(
        "pragma journal_mode = wal;
         pragma synchronous = normal;
         create table if not exists items (
           store text, key text, value text, primary key (store, key)
         ) without rowid;",
    )?;
    Ok(db)
}

fn run(db: &Connection, job: &Job) -> Result<String> {
    let Job {
        kind,
        store,
        key,
        value,
        ..
    } = job;
    let list = |sql: &str, args: &[&dyn ToSql]| -> Result<Vec<String>> {
        db.prepare_cached(sql)?
            .query_map(args, |row| row.get(0))?
            .collect()
    };
    let change = |sql: &str, args: &[&dyn ToSql]| -> Result<String> {
        db.prepare_cached(sql)?.execute(args)?;
        Ok("null".into())
    };
    let array = |items: Vec<String>| format!("[{}]", items.join(","));
    match kind.as_str() {
        "get" => {
            let found = list(
                "select value from items where store = ?1 and key = ?2",
                params![store, key],
            )?;
            Ok(found.into_iter().next().unwrap_or("null".into()))
        }
        "put" => change(
            "insert or replace into items values (?1, ?2, ?3)",
            params![store, key, value],
        ),
        "delete" => change(
            "delete from items where store = ?1 and key = ?2",
            params![store, key],
        ),
        "clear" => change("delete from items where store = ?1", params![store]),
        "all" => list(
            "select value from items where store = ?1 order by key",
            params![store],
        )
        .map(array),
        "keys" => list(
            "select key from items where store = ?1 order by key",
            params![store],
        )
        .map(array),
        // `key` is what the field named by `value` has to be.
        "keys-by" => {
            let sql = "select key from items where store = ?1
                       and json_extract(value, '$.' || ?2) = json_extract(?3, '$') order by key";
            list(sql, params![store, value, key]).map(array)
        }
        _ => Ok("null".into()),
    }
}
