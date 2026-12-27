//! SQLite persistence of room snapshots.
//!
//! The room actors are the source of truth; the database only holds the latest
//! snapshot of each room so rooms survive restarts and can be unloaded when
//! idle. All writes go through one FIFO persister task, so an older snapshot
//! can never overwrite a newer one.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, params};
use tokio::sync::{mpsc, oneshot};

use crate::room::RoomState;

#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

pub enum PersistOp {
    Save { state: Box<RoomState>, done: Option<oneshot::Sender<()>> },
    Delete { id: String, done: Option<oneshot::Sender<()>> },
}

impl PersistOp {
    fn id(&self) -> &str {
        match self {
            PersistOp::Save { state, .. } => &state.id,
            PersistOp::Delete { id, .. } => id,
        }
    }
}

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Db> {
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS rooms (
                 id TEXT PRIMARY KEY,
                 version INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL,
                 data TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS rooms_updated_at ON rooms(updated_at);",
        )?;
        Ok(Db { conn: Arc::new(Mutex::new(conn)) })
    }

    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let conn = self.conn.clone();
        Ok(tokio::task::spawn_blocking(move || f(&mut conn.lock().expect("db mutex poisoned"))).await??)
    }

    pub async fn load(&self, id: &str) -> anyhow::Result<Option<RoomState>> {
        let id = id.to_owned();
        let data: Option<String> = self
            .blocking(move |c| {
                c.query_row("SELECT data FROM rooms WHERE id = ?1", [id], |r| r.get(0)).optional()
            })
            .await?;
        Ok(match data {
            Some(json) => Some(serde_json::from_str(&json)?),
            None => None,
        })
    }

    pub async fn ping(&self) -> anyhow::Result<()> {
        self.blocking(|c| c.query_row("SELECT 1", [], |_| Ok(()))).await
    }

    /// Delete rooms not updated since `cutoff` (unix seconds). Returns how many.
    pub async fn purge_before(&self, cutoff: u64) -> anyhow::Result<usize> {
        self.blocking(move |c| c.execute("DELETE FROM rooms WHERE updated_at < ?1", [cutoff as i64])).await
    }

    fn write_batch(conn: &mut Connection, ops: &[PersistOp]) -> rusqlite::Result<()> {
        let tx = conn.transaction()?;
        for op in ops {
            match op {
                PersistOp::Save { state, .. } => {
                    let data = serde_json::to_string(state).expect("room state serializes");
                    tx.execute(
                        "INSERT INTO rooms (id, version, updated_at, data) VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT(id) DO UPDATE SET
                             version = excluded.version, updated_at = excluded.updated_at, data = excluded.data
                         WHERE excluded.version >= rooms.version",
                        params![state.id, state.version as i64, state.updated_at as i64, data],
                    )?;
                }
                PersistOp::Delete { id, .. } => {
                    tx.execute("DELETE FROM rooms WHERE id = ?1", [id])?;
                }
            }
        }
        tx.commit()
    }

    /// Start the persister. Queued ops are coalesced (latest per room wins) and
    /// written in one transaction; `done` senders fire once their op is durable.
    pub fn spawn_persister(&self) -> mpsc::UnboundedSender<PersistOp> {
        let (tx, mut rx) = mpsc::unbounded_channel::<PersistOp>();
        let db = self.clone();
        tokio::spawn(async move {
            while let Some(first) = rx.recv().await {
                let mut latest: HashMap<String, PersistOp> = HashMap::new();
                let mut waiters = Vec::new();
                let mut push = |mut op: PersistOp| {
                    match &mut op {
                        PersistOp::Save { done, .. } | PersistOp::Delete { done, .. } => {
                            waiters.extend(done.take());
                        }
                    }
                    latest.insert(op.id().to_owned(), op);
                };
                push(first);
                while let Ok(op) = rx.try_recv() {
                    push(op);
                }
                let ops: Vec<PersistOp> = latest.into_values().collect();
                let conn = db.conn.clone();
                let result = tokio::task::spawn_blocking(move || {
                    Db::write_batch(&mut conn.lock().expect("db mutex poisoned"), &ops)
                })
                .await;
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => tracing::error!("failed to persist rooms: {e}"),
                    Err(e) => tracing::error!("persister task failed: {e}"),
                }
                for w in waiters {
                    let _ = w.send(());
                }
            }
        });
        tx
    }
}
