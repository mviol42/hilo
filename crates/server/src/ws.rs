//! One task per WebSocket connection: authenticate with the room, then pump
//! frames in both directions until either side goes away.

use std::sync::Arc;

use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use hilo_protocol::{ClientMessage, ErrorBody, ServerMessage};
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot};

use crate::ctx::AppCtx;
use crate::room::{RoomMsg, encode};

/// Per-connection queue of outbound frames. If a client falls this far behind,
/// the room drops the connection and the client resyncs on reconnect.
const OUTBOUND_QUEUE: usize = 64;
const MAX_FRAME: usize = 16 * 1024;

/// Close codes the client treats as final (do not reconnect).
pub const CLOSE_REJECTED: u16 = 4001;

#[derive(Deserialize)]
pub struct WsParams {
    room: String,
    token: String,
}

pub async fn handler(ws: WebSocketUpgrade, Query(params): Query<WsParams>, State(ctx): State<Arc<AppCtx>>) -> Response {
    ws.max_message_size(MAX_FRAME).max_frame_size(MAX_FRAME).on_upgrade(move |socket| run(socket, ctx, params))
}

async fn reject(mut socket: WebSocket, error: ErrorBody) {
    let _ = socket.send(Message::Text(encode(&ServerMessage::Rejected { error }))).await;
    let _ = socket
        .send(Message::Close(Some(CloseFrame { code: CLOSE_REJECTED, reason: Utf8Bytes::from_static("rejected") })))
        .await;
}

async fn run(socket: WebSocket, ctx: Arc<AppCtx>, params: WsParams) {
    let conn = ctx.next_conn_id();
    let (out_tx, mut out_rx) = mpsc::channel::<Utf8Bytes>(OUTBOUND_QUEUE);

    let Some(handle) = ctx.room(&params.room).await else {
        return reject(socket, ErrorBody::new("room_not_found", "This room no longer exists")).await;
    };
    let (reply_tx, reply_rx) = oneshot::channel();
    let connect = RoomMsg::Connect { conn, token: params.token, tx: out_tx, reply: reply_tx };
    if handle.tx.send(connect).await.is_err() {
        return; // Room unloading; the client will retry.
    }
    match reply_rx.await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return reject(socket, error).await,
        Err(_) => return,
    }

    let (mut sink, mut stream) = socket.split();
    let ping = encode(&ServerMessage::Ping);
    let ping_every = ctx.config.ping_interval;
    let timeout = ctx.config.client_timeout;

    let writer = async {
        let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + ping_every, ping_every);
        loop {
            tokio::select! {
                frame = out_rx.recv() => match frame {
                    Some(text) => {
                        if sink.send(Message::Text(text)).await.is_err() {
                            break;
                        }
                    }
                    // The room dropped this connection (removed, or too slow).
                    None => {
                        let close = CloseFrame { code: 1000, reason: Utf8Bytes::from_static("closed by server") };
                        let _ = sink.send(Message::Close(Some(close))).await;
                        break;
                    }
                },
                _ = ticker.tick() => {
                    if sink.send(Message::Text(ping.clone())).await.is_err() {
                        break;
                    }
                }
            }
        }
    };

    let reader = async {
        loop {
            let frame = match tokio::time::timeout(timeout, stream.next()).await {
                Err(_) => {
                    tracing::debug!(conn, "client timed out");
                    break;
                }
                Ok(None | Some(Err(_))) => break,
                Ok(Some(Ok(frame))) => frame,
            };
            match frame {
                Message::Text(text) => match serde_json::from_str::<ClientMessage>(&text) {
                    Ok(ClientMessage::Cmd { id, cmd }) => {
                        if handle.tx.send(RoomMsg::Command { conn, id, cmd }).await.is_err() {
                            break;
                        }
                    }
                    Ok(ClientMessage::Pong) => {}
                    Err(e) => tracing::debug!(conn, "ignoring malformed frame: {e}"),
                },
                Message::Close(_) => break,
                _ => {}
            }
        }
    };

    tokio::select! {
        _ = writer => {}
        _ = reader => {}
    }
    let _ = handle.tx.send(RoomMsg::Disconnect { conn }).await;
}
