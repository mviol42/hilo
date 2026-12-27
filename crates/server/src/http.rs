//! HTTP routes: room creation, status and joining. Everything else is on the
//! WebSocket.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hilo_protocol::{CreateRoomResponse, ErrorBody, JoinRoomRequest, JoinRoomResponse, RoomStatusResponse};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::ctx::AppCtx;
use crate::room::{JoinError, RoomMsg};

pub struct ApiError(StatusCode, ErrorBody);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(self.1)).into_response()
    }
}

fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, ErrorBody::new("room_not_found", "This room no longer exists"))
}

pub fn router(ctx: Arc<AppCtx>) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/api/rooms", post(create_room))
        .route("/api/rooms/{id}", get(room_status))
        .route("/api/rooms/{id}/join", post(join_room))
        .route("/ws", get(crate::ws::handler));

    let app = match &ctx.config.static_dir {
        Some(dir) => {
            let index = dir.join("index.html");
            api.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index)))
        }
        None => api,
    };
    app.layer(TraceLayer::new_for_http()).with_state(ctx)
}

async fn health(State(ctx): State<Arc<AppCtx>>) -> Response {
    match ctx.db.ping().await {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({ "status": "unhealthy", "error": e.to_string() })))
            .into_response(),
    }
}

async fn create_room(State(ctx): State<Arc<AppCtx>>) -> (StatusCode, Json<CreateRoomResponse>) {
    let room_id = ctx.create_room().await;
    (StatusCode::CREATED, Json(CreateRoomResponse { room_id }))
}

async fn room_status(State(ctx): State<Arc<AppCtx>>, Path(id): Path<String>) -> Json<RoomStatusResponse> {
    let status = ctx.request(&id, |reply| RoomMsg::Status { reply }).await;
    Json(status.unwrap_or(RoomStatusResponse { exists: false, status: None, player_count: 0, joinable: false }))
}

async fn join_room(
    State(ctx): State<Arc<AppCtx>>,
    Path(id): Path<String>,
    body: Option<Json<JoinRoomRequest>>,
) -> Result<Json<JoinRoomResponse>, ApiError> {
    let name = body.and_then(|Json(b)| b.name);
    match ctx.request(&id, |reply| RoomMsg::Join { name, reply }).await {
        Err(_) => Err(not_found()),
        Ok(Ok(resp)) => Ok(Json(resp)),
        Ok(Err(JoinError::GameInProgress)) => Err(ApiError(
            StatusCode::CONFLICT,
            ErrorBody::new("game_in_progress", "This game has already started"),
        )),
        Ok(Err(JoinError::RoomFull)) => {
            Err(ApiError(StatusCode::CONFLICT, ErrorBody::new("room_full", "This room is full")))
        }
    }
}
