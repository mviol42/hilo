#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hilo_protocol::{
    ClientMessage, Command, ErrorBody, JoinRoomResponse, LobbyState, PlayerView, RoomStatusResponse, ServerMessage,
};
use hilo_server::{AppCtx, Config};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub const WAIT: Duration = Duration::from_secs(5);

pub struct TestServer {
    pub base: String,
    pub ws_base: String,
    pub ctx: Arc<AppCtx>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

pub fn test_config(dir: &tempfile::TempDir) -> Config {
    Config::for_tests(dir.path().join("hilo.db"))
}

pub async fn start(config: Config) -> TestServer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ctx = AppCtx::new(config).unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn({
        let ctx = ctx.clone();
        async move {
            hilo_server::serve(listener, ctx, async {
                let _ = stopped.await;
            })
            .await
            .unwrap();
        }
    });
    TestServer {
        base: format!("http://{addr}"),
        ws_base: format!("ws://{addr}"),
        ctx,
        stop: Some(stop),
        task: Some(task),
    }
}

impl TestServer {
    /// Graceful shutdown (persists rooms). Open sockets are closed by the caller.
    pub async fn stop(mut self) {
        let _ = self.stop.take().unwrap().send(());
        let _ = tokio::time::timeout(WAIT, self.task.take().unwrap()).await;
    }

    pub async fn create_room(&self) -> String {
        let resp: serde_json::Value =
            reqwest::Client::new().post(format!("{}/api/rooms", self.base)).send().await.unwrap().json().await.unwrap();
        resp["roomId"].as_str().unwrap().to_owned()
    }

    pub async fn join_raw(&self, room: &str, name: &str) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!("{}/api/rooms/{room}/join", self.base))
            .json(&serde_json::json!({ "name": name }))
            .send()
            .await
            .unwrap()
    }

    pub async fn join(&self, room: &str, name: &str) -> JoinRoomResponse {
        let resp = self.join_raw(room, name).await;
        assert_eq!(resp.status(), 200, "join failed");
        resp.json().await.unwrap()
    }

    pub async fn status(&self, room: &str) -> RoomStatusResponse {
        reqwest::get(format!("{}/api/rooms/{room}", self.base)).await.unwrap().json().await.unwrap()
    }

    pub async fn connect(&self, room: &str, token: &str) -> Client {
        let (ws, _) = tokio_tungstenite::connect_async(format!("{}/ws?room={room}&token={token}", self.ws_base))
            .await
            .unwrap();
        let mut client = Client { ws, next_id: 1, player_id: String::new(), latest: None, auto_pong: true, versions: vec![] };
        match client.recv().await {
            Some(ServerMessage::Welcome { player_id, .. }) => client.player_id = player_id,
            other => panic!("expected welcome, got {other:?}"),
        }
        client.next_snapshot().await;
        client
    }

    /// Open a socket without expecting to be welcomed (for rejection tests).
    pub async fn connect_raw(&self, room: &str, token: &str) -> Client {
        let (ws, _) = tokio_tungstenite::connect_async(format!("{}/ws?room={room}&token={token}", self.ws_base))
            .await
            .unwrap();
        Client { ws, next_id: 1, player_id: String::new(), latest: None, auto_pong: true, versions: vec![] }
    }

    /// Join over HTTP and connect over WebSocket.
    pub async fn player(&self, room: &str, name: &str) -> (JoinRoomResponse, Client) {
        let joined = self.join(room, name).await;
        let client = self.connect(room, &joined.token).await;
        (joined, client)
    }
}

#[derive(Debug, Clone)]
pub struct Snap {
    pub version: u64,
    pub lobby: LobbyState,
    pub game: Option<PlayerView>,
}

pub struct Client {
    pub ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next_id: u32,
    pub player_id: String,
    pub latest: Option<Snap>,
    pub auto_pong: bool,
    /// Every snapshot version received, in order.
    pub versions: Vec<u64>,
}

impl Client {
    /// Next message (pings are answered and skipped). `None` once closed.
    pub async fn recv(&mut self) -> Option<ServerMessage> {
        loop {
            let frame = tokio::time::timeout(WAIT, self.ws.next()).await.expect("timed out waiting for server");
            match frame {
                None | Some(Err(_)) => return None,
                Some(Ok(Message::Text(text))) => {
                    let msg: ServerMessage = serde_json::from_str(&text).expect("valid server message");
                    match msg {
                        ServerMessage::Ping => {
                            if self.auto_pong {
                                self.send_raw(&ClientMessage::Pong).await;
                            }
                        }
                        ServerMessage::Snapshot { version, ref lobby, ref game } => {
                            self.versions.push(version);
                            self.latest = Some(Snap { version, lobby: lobby.clone(), game: game.clone() });
                            return Some(msg);
                        }
                        other => return Some(other),
                    }
                }
                Some(Ok(Message::Close(_))) => return None,
                Some(Ok(_)) => {}
            }
        }
    }

    pub async fn next_snapshot(&mut self) -> Snap {
        loop {
            match self.recv().await {
                Some(ServerMessage::Snapshot { .. }) => return self.latest.clone().unwrap(),
                Some(_) => {}
                None => panic!("connection closed while waiting for snapshot"),
            }
        }
    }

    /// Process messages until the latest snapshot satisfies `pred`.
    pub async fn wait_for(&mut self, pred: impl Fn(&Snap) -> bool) -> Snap {
        if let Some(s) = &self.latest
            && pred(s)
        {
            return s.clone();
        }
        loop {
            let s = self.next_snapshot().await;
            if pred(&s) {
                return s;
            }
        }
    }

    pub async fn send_raw(&mut self, msg: &ClientMessage) {
        self.ws.send(Message::text(serde_json::to_string(msg).unwrap())).await.unwrap();
    }

    /// Send a command and wait for its ack (snapshots received meanwhile are
    /// recorded in `latest`).
    pub async fn cmd(&mut self, cmd: Command) -> Result<(), ErrorBody> {
        let id = self.next_id;
        self.next_id += 1;
        self.send_raw(&ClientMessage::Cmd { id, cmd }).await;
        loop {
            match self.recv().await {
                Some(ServerMessage::Ack { id: got, ok, error }) if got == id => {
                    return if ok { Ok(()) } else { Err(error.unwrap()) };
                }
                Some(ServerMessage::Rejected { error }) => return Err(error),
                Some(_) => {}
                None => panic!("connection closed while waiting for ack"),
            }
        }
    }

    pub fn snap(&self) -> &Snap {
        self.latest.as_ref().unwrap()
    }

    pub fn game(&self) -> &PlayerView {
        self.snap().game.as_ref().expect("no game in snapshot")
    }

    pub async fn close(mut self) {
        let _ = self.ws.close(None).await;
    }
}
