//! Shared application context and the registry of loaded rooms.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::{Mutex, mpsc, oneshot};

use crate::config::Config;
use crate::db::{Db, PersistOp};
use crate::room::{RoomMsg, RoomState, spawn_room};

pub type ConnId = u64;

#[derive(Clone)]
pub struct RoomHandle {
    pub tx: mpsc::Sender<RoomMsg>,
}

pub struct AppCtx {
    pub config: Config,
    pub db: Db,
    pub persist: mpsc::UnboundedSender<PersistOp>,
    /// Loaded rooms. Holding this lock is the only way to obtain a handle, which
    /// is what lets a room unload itself safely (see `RoomActor::try_unload`).
    pub(crate) rooms: Mutex<HashMap<String, RoomHandle>>,
    next_conn: AtomicU64,
}

/// The room does not exist (or could not be loaded).
#[derive(Debug)]
pub struct RoomNotFound;

impl AppCtx {
    pub fn new(config: Config) -> anyhow::Result<Arc<AppCtx>> {
        let db = Db::open(&config.database_path)?;
        let persist = db.spawn_persister();
        Ok(Arc::new(AppCtx {
            config,
            db,
            persist,
            rooms: Mutex::new(HashMap::new()),
            next_conn: AtomicU64::new(1),
        }))
    }

    pub fn next_conn_id(&self) -> ConnId {
        self.next_conn.fetch_add(1, Ordering::Relaxed)
    }

    pub async fn create_room(self: &Arc<Self>) -> String {
        let state = RoomState::new(uuid::Uuid::new_v4().to_string());
        let id = state.id.clone();
        let _ = self.persist.send(PersistOp::Save { state: Box::new(state.clone()), done: None });
        let handle = spawn_room(self.clone(), state);
        self.rooms.lock().await.insert(id.clone(), handle);
        tracing::info!(room = %short(&id), "room created");
        id
    }

    /// Handle for a loaded room, loading it from the database if needed.
    pub async fn room(self: &Arc<Self>, id: &str) -> Option<RoomHandle> {
        if !valid_room_id(id) {
            return None;
        }
        let mut rooms = self.rooms.lock().await;
        if let Some(h) = rooms.get(id) {
            if !h.tx.is_closed() {
                return Some(h.clone());
            }
            rooms.remove(id);
        }
        let state = match self.db.load(id).await {
            Ok(Some(state)) => state,
            Ok(None) => return None,
            Err(e) => {
                tracing::warn!(room = %short(id), "failed to load room: {e:#}");
                return None;
            }
        };
        if state.abandoned(self.config.lobby_grace) {
            tracing::info!(room = %short(id), "room was abandoned while unloaded; deleting");
            let _ = self.persist.send(PersistOp::Delete { id: id.to_owned(), done: None });
            return None;
        }
        tracing::info!(room = %short(id), version = state.version, "room loaded from database");
        let handle = spawn_room(self.clone(), state);
        rooms.insert(id.to_owned(), handle.clone());
        Some(handle)
    }

    /// Send a message to a room. If the room was just unloaded, the message is
    /// delivered to a freshly loaded instance.
    pub async fn send(self: &Arc<Self>, id: &str, msg: RoomMsg) -> Result<(), RoomNotFound> {
        let mut msg = msg;
        for _ in 0..3 {
            let handle = self.room(id).await.ok_or(RoomNotFound)?;
            match handle.tx.send(msg).await {
                Ok(()) => return Ok(()),
                Err(mpsc::error::SendError(m)) => msg = m,
            }
        }
        Err(RoomNotFound)
    }

    /// Request/response to a room actor.
    pub async fn request<T>(
        self: &Arc<Self>,
        id: &str,
        make: impl FnOnce(oneshot::Sender<T>) -> RoomMsg,
    ) -> Result<T, RoomNotFound> {
        let (tx, rx) = oneshot::channel();
        self.send(id, make(tx)).await?;
        rx.await.map_err(|_| RoomNotFound)
    }

    /// Number of rooms currently in memory.
    pub async fn loaded_rooms(&self) -> usize {
        self.rooms.lock().await.len()
    }

    /// Persist and unload every room (graceful shutdown).
    pub async fn shutdown(self: &Arc<Self>) {
        let handles: Vec<RoomHandle> = self.rooms.lock().await.drain().map(|(_, h)| h).collect();
        for h in handles {
            let (tx, rx) = oneshot::channel();
            if h.tx.send(RoomMsg::Shutdown { done: tx }).await.is_ok() {
                let _ = rx.await;
            }
        }
    }

    /// Periodically delete rooms that have not changed within the retention window.
    pub fn spawn_purger(self: &Arc<Self>) {
        let ctx = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
            loop {
                tick.tick().await;
                let cutoff = crate::room::now_secs().saturating_sub(ctx.config.retention.as_secs());
                match ctx.db.purge_before(cutoff).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!("purged {n} stale rooms"),
                    Err(e) => tracing::warn!("purge failed: {e:#}"),
                }
            }
        });
    }
}

fn valid_room_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

/// First eight characters of an id, for logs.
pub fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}
