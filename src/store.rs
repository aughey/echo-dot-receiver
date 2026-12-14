use anyhow::Result;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub struct Store(Arc<Mutex<Connection>>);
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Turn {
    pub id: String,
    pub created_at: String,
    pub input: String,
    pub heard: String,
    pub answer: String,
    pub recording: Option<String>,
    pub state: String,
}
impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let c = Connection::open(path)?;
        let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        anyhow::ensure!(
            version <= 1,
            "history database was created by a newer receiver"
        );
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS turns (
                id TEXT PRIMARY KEY, created_at TEXT NOT NULL, input TEXT NOT NULL,
                heard TEXT NOT NULL DEFAULT '', answer TEXT NOT NULL DEFAULT '',
                recording TEXT, state TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS tool_calls (
                id INTEGER PRIMARY KEY, created_at TEXT NOT NULL, name TEXT NOT NULL,
                arguments TEXT NOT NULL, result TEXT NOT NULL, success INTEGER NOT NULL);
            PRAGMA user_version=1;
            UPDATE turns SET state='interrupted' WHERE state IN ('processing','answered');",
        )?;
        Ok(Self(Arc::new(Mutex::new(c))))
    }
    pub fn begin(&self, id: &str, input: &str, recording: Option<&str>) -> Result<()> {
        self.0.lock().map_err(|_| anyhow::anyhow!("database lock"))?.execute(
            "INSERT INTO turns(id,created_at,input,recording,state) VALUES(?1,?2,?3,?4,'processing')",
            params![id, chrono::Utc::now().to_rfc3339(), input, recording])?;
        Ok(())
    }
    pub fn finish(&self, id: &str, heard: &str, answer: &str, state: &str) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("database lock"))?
            .execute(
                "UPDATE turns SET heard=?2,answer=?3,state=?4 WHERE id=?1",
                params![id, heard, answer, state],
            )?;
        Ok(())
    }
    pub fn history(&self, limit: usize) -> Result<Vec<Turn>> {
        self.query_turns(limit, false)
    }
    pub fn context(&self) -> Result<Vec<Turn>> {
        self.query_turns(3, true)
    }
    fn query_turns(&self, limit: usize, complete: bool) -> Result<Vec<Turn>> {
        let c = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("database lock"))?;
        let sql = if complete {
            "SELECT id,created_at,input,heard,answer,recording,state FROM turns WHERE state='complete' ORDER BY rowid DESC LIMIT ?1"
        } else {
            "SELECT id,created_at,input,heard,answer,recording,state FROM turns ORDER BY rowid DESC LIMIT ?1"
        };
        let mut q = c.prepare(sql)?;
        Ok(q.query_map([limit.min(100) as i64], |r| {
            Ok(Turn {
                id: r.get(0)?,
                created_at: r.get(1)?,
                input: r.get(2)?,
                heard: r.get(3)?,
                answer: r.get(4)?,
                recording: r.get(5)?,
                state: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }
    pub fn state(&self, id: &str, state: &str) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("database lock"))?
            .execute("UPDATE turns SET state=?2 WHERE id=?1", params![id, state])?;
        Ok(())
    }
    pub fn tool(&self, name: &str, args: &str, result: &str, success: bool) -> Result<()> {
        self.0.lock().map_err(|_| anyhow::anyhow!("database lock"))?.execute(
            "INSERT INTO tool_calls(created_at,name,arguments,result,success) VALUES(?1,?2,?3,?4,?5)",
            params![chrono::Utc::now().to_rfc3339(),name,args,result,success])?;
        Ok(())
    }
}
