use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    /// SQLite file for room snapshots.
    pub database_path: PathBuf,
    /// Built frontend to serve (index.html fallback for client-side routes).
    pub static_dir: Option<PathBuf>,
    /// How long a player may be disconnected from a waiting lobby before they
    /// are removed from it. Long on purpose: mobile browsers drop the socket as
    /// soon as the tab is backgrounded (e.g. to text the invite link). In-game
    /// players are never removed.
    pub lobby_grace: Duration,
    /// How long the leader may be disconnected from a waiting lobby before
    /// leadership passes to the first connected player.
    pub leader_handoff: Duration,
    /// A room with no connections and no activity for this long is written to
    /// the database and unloaded from memory.
    pub idle_unload: Duration,
    /// Rooms untouched for this long are deleted from the database.
    pub retention: Duration,
    /// Server sends an application-level ping this often.
    pub ping_interval: Duration,
    /// A connection that sends nothing (not even a pong) for this long is closed.
    pub client_timeout: Duration,
}

/// Default for `LOBBY_GRACE_SECS` (15 minutes).
pub const DEFAULT_LOBBY_GRACE_SECS: u64 = 15 * 60;
/// Default for `LEADER_HANDOFF_SECS` (3 minutes).
pub const DEFAULT_LEADER_HANDOFF_SECS: u64 = 3 * 60;

impl Config {
    pub fn from_env() -> anyhow::Result<Config> {
        fn secs(name: &str, default: u64) -> anyhow::Result<Duration> {
            Ok(Duration::from_secs(match std::env::var(name) {
                Ok(v) => v.parse().map_err(|_| anyhow::anyhow!("{name} must be a number of seconds"))?,
                Err(_) => default,
            }))
        }
        let static_dir = match std::env::var("STATIC_DIR") {
            Ok(v) if v.is_empty() => None,
            Ok(v) => Some(PathBuf::from(v)),
            Err(_) => Some(PathBuf::from("frontend/dist")).filter(|p| p.exists()),
        };
        Ok(Config {
            port: std::env::var("PORT").ok().map(|p| p.parse()).transpose()?.unwrap_or(3000),
            database_path: std::env::var("DATABASE_PATH").unwrap_or_else(|_| "data/hilo.db".into()).into(),
            static_dir,
            lobby_grace: secs("LOBBY_GRACE_SECS", DEFAULT_LOBBY_GRACE_SECS)?,
            leader_handoff: secs("LEADER_HANDOFF_SECS", DEFAULT_LEADER_HANDOFF_SECS)?,
            idle_unload: secs("ROOM_IDLE_UNLOAD_SECS", 600)?,
            retention: secs("ROOM_RETENTION_SECS", 24 * 3600)?,
            ping_interval: secs("PING_INTERVAL_SECS", 15)?,
            client_timeout: secs("CLIENT_TIMEOUT_SECS", 45)?,
        })
    }

    /// Defaults with short timers, for tests.
    pub fn for_tests(database_path: PathBuf) -> Config {
        Config {
            port: 0,
            database_path,
            static_dir: None,
            lobby_grace: Duration::from_millis(300),
            // Effectively off; tests that exercise the handoff shorten it.
            leader_handoff: Duration::from_secs(600),
            idle_unload: Duration::from_secs(600),
            retention: Duration::from_secs(24 * 3600),
            ping_interval: Duration::from_secs(15),
            client_timeout: Duration::from_secs(45),
        }
    }
}
