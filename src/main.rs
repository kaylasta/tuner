use iroh::{endpoint::presets, Endpoint, EndpointAddr, SecretKey};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Emitter, State};

const ALPN: &[u8] = b"songtune/room/2";

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn random_player_id() -> String {
    let mut rng = rand::rng();
    format!("{:x}{:016x}", now_ms(), rng.random::<u64>())
}

fn random_code() -> String {
    const CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut rng = rand::rng();
    (0..6)
        .map(|_| CHARS[rng.random_range(0..CHARS.len())] as char)
        .collect()
}

fn room_secret(code: &str) -> SecretKey {
    let digest = Sha256::digest(code.trim().to_uppercase().as_bytes());
    SecretKey::from_bytes(&digest.into())
}

fn room_addr(code: &str) -> EndpointAddr {
    EndpointAddr::from(room_secret(code).public())
}

fn normalize(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Track {
    title: String,
    artist: String,
    audio_url: String,
    cover_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Player {
    id: String,
    name: String,
    score: i32,
    host: bool,
    correct: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum RoundType {
    Classic,
    Everyone,
}

impl Default for RoundType {
    fn default() -> Self {
        Self::Classic
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "lowercase")]
enum Phase {
    Lobby,
    Choosing {
        chooser_id: String,
    },
    Collecting {
        end_at: u128,
        submitted: Vec<String>,
    },
    Active {
        owner_id: String,
        track: Track,
        end_at: u128,
        duration: u128,
        song_index: usize,
        song_count: usize,
    },
    Reveal {
        track: Track,
        song_index: usize,
        song_count: usize,
    },
    GameOver,
}

impl Default for Phase {
    fn default() -> Self {
        Self::Lobby
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Guess {
    player_name: String,
    text: String,
    correct: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RoomState {
    code: String,
    role: String,
    player_id: String,
    players: Vec<Player>,
    round_index: usize,
    round_count: usize,
    round_seconds: u64,
    round_type: RoundType,
    phase: Phase,
    guesses: Vec<Guess>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum GuestMessage {
    Join {
        player: Player,
    },
    Leave {
        player_id: String,
    },
    Sync {
        player_id: String,
        player_name: String,
    },
    ChooseTrack {
        player_id: String,
        track: Track,
    },
    Guess {
        player_id: String,
        guess: String,
    },
}

struct Game {
    is_host: bool,
    player_id: String,
    player_name: String,
    code: String,
    players: Vec<Player>,
    round_index: usize,
    round_count: usize,
    round_seconds: u64,
    round_type: RoundType,
    phase: Phase,
    guesses: Vec<Guess>,
    submitted: HashMap<String, Track>,
}

impl Default for Game {
    fn default() -> Self {
        Self {
            is_host: false,
            player_id: String::new(),
            player_name: String::new(),
            code: String::new(),
            players: Vec::new(),
            round_index: 0,
            round_count: 5,
            round_seconds: 30,
            round_type: RoundType::Classic,
            phase: Phase::Lobby,
            guesses: Vec::new(),
            submitted: HashMap::new(),
        }
    }
}

struct AppState {
    game: Arc<Mutex<Game>>,
    peers: Arc<Mutex<HashMap<String, iroh::endpoint::Connection>>>,
    guest: Arc<Mutex<Option<iroh::endpoint::Connection>>>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            game: Arc::new(Mutex::new(Game::default())),
            peers: Arc::new(Mutex::new(HashMap::new())),
            guest: Arc::new(Mutex::new(None)),
        }
    }
}

fn public_state(game: &Game) -> RoomState {
    RoomState {
        code: game.code.clone(),
        role: if game.is_host { "host" } else { "guest" }.into(),
        player_id: game.player_id.clone(),
        players: game.players.clone(),
        round_index: game.round_index,
        round_count: game.round_count,
        round_seconds: game.round_seconds,
        round_type: game.round_type,
        phase: game.phase.clone(),
        guesses: game.guesses.clone(),
    }
}

async fn send_connection(connection: iroh::endpoint::Connection, payload: String) {
    if let Ok(mut stream) = connection.open_bi().await {
        let _ = stream.0.write_all(payload.as_bytes()).await;
        let _ = stream.0.finish();
    }
}

fn emit_state(app: &AppHandle, state: &RoomState) {
    let _ = app.emit("room-state", state);
}

fn broadcast(_app: &AppHandle, state: &AppState) {
    let payload = {
        let game = state.game.lock().unwrap();
        serde_json::to_string(&public_state(&game)).unwrap_or_default()
    };
    broadcast_payload(&state.peers, payload);
}

fn broadcast_payload(
    peers: &Arc<Mutex<HashMap<String, iroh::endpoint::Connection>>>,
    payload: String,
) {
    let connections = peers.lock().unwrap().values().cloned().collect::<Vec<_>>();
    for connection in connections {
        tauri::async_runtime::spawn(send_connection(connection, payload.clone()));
    }
}

#[tauri::command]
fn create_room(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    rounds: usize,
    seconds: u64,
    round_type: Option<RoundType>,
) -> Result<RoomState, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Enter a player name.".into());
    }
    let code = random_code();
    let player_id = random_player_id();
    let mut game = state.game.lock().unwrap();
    game.is_host = true;
    game.player_id = player_id.clone();
    game.player_name = name.clone();
    game.code = code.clone();
    game.round_count = rounds.clamp(1, 20);
    game.round_seconds = seconds.clamp(10, 180);
    game.round_type = round_type.unwrap_or_default();
    game.players = vec![Player {
        id: player_id,
        name,
        score: 0,
        host: true,
        correct: false,
    }];
    game.phase = Phase::Lobby;
    let room = public_state(&game);
    drop(game);

    let code_for_endpoint = code.clone();
    let app_for_accept = app.clone();
    let game_for_accept = state.game.clone();
    let peers_for_accept = state.peers.clone();
    tauri::async_runtime::spawn(async move {
        let endpoint = match Endpoint::builder(presets::N0)
            .secret_key(room_secret(&code_for_endpoint))
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
        {
            Ok(endpoint) => endpoint,
            Err(error) => {
                let _ = app_for_accept.emit("room-error", error.to_string());
                return;
            }
        };

        loop {
            let Some(incoming) = endpoint.accept().await else {
                break;
            };
            let app = app_for_accept.clone();
            let game_for_accept = game_for_accept.clone();
            let peers_for_accept = peers_for_accept.clone();
            tauri::async_runtime::spawn(async move {
                if let Ok(accepting) = incoming.accept() {
                    if let Ok(connection) = accepting.await {
                        let remote_key = connection.remote_id().to_string();
                        peers_for_accept
                            .lock()
                            .unwrap()
                            .insert(remote_key.clone(), connection.clone());
                        loop {
                            let Ok(mut stream) = connection.accept_bi().await else {
                                break;
                            };
                            let Ok(bytes) = stream.1.read_to_end(64 * 1024).await else {
                                continue;
                            };
                            if let Ok(message) = serde_json::from_slice::<GuestMessage>(&bytes) {
                                match message {
                                    GuestMessage::Join { player } => {
                                        let mut game = game_for_accept.lock().unwrap();
                                        if !game.players.iter().any(|item| item.id == player.id) {
                                            game.players.push(player);
                                        }
                                        let room = public_state(&game);
                                        drop(game);
                                        let payload =
                                            serde_json::to_string(&room).unwrap_or_default();
                                        tauri::async_runtime::spawn(send_connection(
                                            connection.clone(),
                                            payload.clone(),
                                        ));
                                        let peers = peers_for_accept
                                            .lock()
                                            .unwrap()
                                            .values()
                                            .cloned()
                                            .collect::<Vec<_>>();
                                        for peer in peers {
                                            tauri::async_runtime::spawn(send_connection(
                                                peer,
                                                payload.clone(),
                                            ));
                                        }
                                        emit_state(&app, &room);
                                    }
                                    GuestMessage::Leave { player_id } => {
                                        let mut game = game_for_accept.lock().unwrap();
                                        game.players.retain(|player| player.id != player_id);
                                        let room = public_state(&game);
                                        drop(game);
                                        let payload =
                                            serde_json::to_string(&room).unwrap_or_default();
                                        let peers = peers_for_accept
                                            .lock()
                                            .unwrap()
                                            .values()
                                            .cloned()
                                            .collect::<Vec<_>>();
                                        for peer in peers {
                                            tauri::async_runtime::spawn(send_connection(
                                                peer,
                                                payload.clone(),
                                            ));
                                        }
                                        emit_state(&app, &room);
                                    }
                                    GuestMessage::Sync {
                                        player_id,
                                        player_name,
                                    } => {
                                        let mut game = game_for_accept.lock().unwrap();
                                        if !game.players.iter().any(|item| item.id == player_id) {
                                            game.players.push(Player {
                                                id: player_id,
                                                name: player_name,
                                                score: 0,
                                                host: false,
                                                correct: false,
                                            });
                                        }
                                        let room = public_state(&game);
                                        drop(game);
                                        let payload =
                                            serde_json::to_string(&room).unwrap_or_default();
                                        let peers = peers_for_accept
                                            .lock()
                                            .unwrap()
                                            .values()
                                            .cloned()
                                            .collect::<Vec<_>>();
                                        for peer in peers {
                                            tauri::async_runtime::spawn(send_connection(
                                                peer,
                                                payload.clone(),
                                            ));
                                        }
                                        emit_state(&app, &room);
                                    }
                                    GuestMessage::ChooseTrack { player_id, track } => {
                                        let mut game = game_for_accept.lock().unwrap();
                                        match &game.phase {
                                            Phase::Choosing { chooser_id }
                                                if *chooser_id == player_id =>
                                            {
                                                start_track(&mut game, track, player_id, 0, 1);
                                            }
                                            Phase::Collecting { .. } => {
                                                submit_track(&mut game, player_id, track);
                                            }
                                            _ => {}
                                        }
                                        let room = public_state(&game);
                                        drop(game);
                                        let payload =
                                            serde_json::to_string(&room).unwrap_or_default();
                                        let peers = peers_for_accept
                                            .lock()
                                            .unwrap()
                                            .values()
                                            .cloned()
                                            .collect::<Vec<_>>();
                                        for peer in peers {
                                            tauri::async_runtime::spawn(send_connection(
                                                peer,
                                                payload.clone(),
                                            ));
                                        }
                                        emit_state(&app, &room);
                                    }
                                    GuestMessage::Guess { player_id, guess } => {
                                        let mut game = game_for_accept.lock().unwrap();
                                        process_game_guess(&mut game, player_id, guess);
                                        let room = public_state(&game);
                                        drop(game);
                                        let payload =
                                            serde_json::to_string(&room).unwrap_or_default();
                                        let peers = peers_for_accept
                                            .lock()
                                            .unwrap()
                                            .values()
                                            .cloned()
                                            .collect::<Vec<_>>();
                                        for peer in peers {
                                            tauri::async_runtime::spawn(send_connection(
                                                peer,
                                                payload.clone(),
                                            ));
                                        }
                                        emit_state(&app, &room);
                                    }
                                }
                            }
                            peers_for_accept.lock().unwrap().remove(&remote_key);
                        }
                    }
                }
            });
        }
    });

    emit_state(&app, &room);
    Ok(room)
}

#[tauri::command]
async fn join_room(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    code: String,
) -> Result<RoomState, String> {
    let name = name.trim().to_string();
    let code = code.trim().to_uppercase();
    if name.is_empty() || code.len() != 6 {
        return Err("Enter a name and 6-character room code.".into());
    }
    let player_id = random_player_id();
    {
        let mut game = state.game.lock().unwrap();
        game.is_host = false;
        game.player_id = player_id.clone();
        game.player_name = name.clone();
        game.code = code.clone();
    }

    let endpoint = Endpoint::builder(presets::N0)
        .bind()
        .await
        .map_err(|error| error.to_string())?;
    let connection = endpoint
        .connect(room_addr(&code), ALPN)
        .await
        .map_err(|_| "Room not found. Check the code and try again.".to_string())?;

    let player = Player {
        id: player_id.clone(),
        name: name.clone(),
        score: 0,
        host: false,
        correct: false,
    };
    let join =
        serde_json::to_string(&GuestMessage::Join { player }).map_err(|error| error.to_string())?;
    send_connection(connection.clone(), join).await;

    *state.guest.lock().unwrap() = Some(connection.clone());

    let mut first_room = tokio::time::timeout(Duration::from_secs(10), connection.accept_bi())
        .await
        .map_err(|_| {
            "Timed out while joining the room. Check the room code and try again.".to_string()
        })?
        .map_err(|error| format!("Could not join the room: {error}"))?;
    let bytes = first_room
        .1
        .read_to_end(64 * 1024)
        .await
        .map_err(|error| format!("Could not read the room state: {error}"))?;
    let room = serde_json::from_slice::<RoomState>(&bytes)
        .map_err(|_| "Host did not return a valid room state.".to_string())?;
    {
        let mut game = state.game.lock().unwrap();
        game.players = room.players.clone();
        game.round_index = room.round_index;
        game.round_count = room.round_count;
        game.round_seconds = room.round_seconds;
        game.round_type = room.round_type;
        game.phase = room.phase.clone();
        game.guesses = room.guesses.clone();
    }
    let receive_app = app.clone();
    let receive_game = state.game.clone();
    let sync_connection = connection.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let Ok(mut stream) = connection.accept_bi().await else {
                break;
            };
            let Ok(bytes) = stream.1.read_to_end(64 * 1024).await else {
                continue;
            };
            if let Ok(room) = serde_json::from_slice::<RoomState>(&bytes) {
                let mut game = receive_game.lock().unwrap();
                game.players = room.players.clone();
                game.round_index = room.round_index;
                game.round_count = room.round_count;
                game.round_seconds = room.round_seconds;
                game.round_type = room.round_type;
                game.phase = room.phase.clone();
                game.guesses = room.guesses.clone();
                drop(game);
                let mut guest_room = room;
                guest_room.role = "guest".into();
                guest_room.player_id = receive_game.lock().unwrap().player_id.clone();
                emit_state(&receive_app, &guest_room);
            }
        }
    });
    tauri::async_runtime::spawn(send_connection(
        sync_connection,
        serde_json::to_string(&GuestMessage::Sync {
            player_id: player_id.clone(),
            player_name: name.clone(),
        })
        .unwrap_or_default(),
    ));

    let room = {
        let game = state.game.lock().unwrap();
        public_state(&game)
    };
    Ok(room)
}

fn guest_send(state: &AppState, message: GuestMessage) {
    let payload = serde_json::to_string(&message).unwrap_or_default();
    if let Some(connection) = state.guest.lock().unwrap().clone() {
        tauri::async_runtime::spawn(send_connection(connection, payload));
    }
}

#[tauri::command]
fn sync_room(state: State<'_, AppState>) -> Result<(), String> {
    let (is_host, player_id, player_name) = {
        let game = state.game.lock().unwrap();
        (
            game.is_host,
            game.player_id.clone(),
            game.player_name.clone(),
        )
    };
    if is_host {
        return Ok(());
    }
    guest_send(
        &state,
        GuestMessage::Sync {
            player_id,
            player_name,
        },
    );
    Ok(())
}

#[tauri::command]
fn leave_room(app: AppHandle, state: State<'_, AppState>) -> Result<RoomState, String> {
    let player_id = state.game.lock().unwrap().player_id.clone();
    guest_send(&state, GuestMessage::Leave { player_id });
    let mut game = state.game.lock().unwrap();
    *game = Game::default();
    let room = public_state(&game);
    emit_state(&app, &room);
    Ok(room)
}

#[tauri::command]
fn set_round_type(
    app: AppHandle,
    state: State<'_, AppState>,
    round_type: RoundType,
) -> Result<RoomState, String> {
    let mut game = state.game.lock().unwrap();
    if !game.is_host {
        return Err("Only the host can change the game mode.".into());
    }
    if !matches!(game.phase, Phase::Lobby | Phase::GameOver) {
        return Err("Change the game mode while in the lobby.".into());
    }

    game.round_type = round_type;
    let room = public_state(&game);
    drop(game);
    broadcast(&app, &state);
    emit_state(&app, &room);
    Ok(room)
}

#[tauri::command]
fn start_game(app: AppHandle, state: State<'_, AppState>) -> Result<RoomState, String> {
    let mut game = state.game.lock().unwrap();
    if !game.is_host || game.players.is_empty() {
        return Err("Only the host can start the game.".into());
    }
    game.round_index = 0;
    game.guesses.clear();
    if game.round_type == RoundType::Everyone {
        begin_collecting(&mut game);
    } else {
        begin_choice(&mut game);
    }
    let room = public_state(&game);
    drop(game);
    broadcast(&app, &state);
    emit_state(&app, &room);
    Ok(room)
}

fn begin_choice(game: &mut Game) {
    if game.round_index >= game.round_count {
        game.phase = Phase::GameOver;
        return;
    }
    let chooser = game.players[game.round_index % game.players.len()]
        .id
        .clone();
    game.players
        .iter_mut()
        .for_each(|player| player.correct = false);
    game.guesses.clear();
    game.phase = Phase::Choosing {
        chooser_id: chooser,
    };
}

fn begin_collecting(game: &mut Game) {
    if game.round_index >= game.round_count {
        game.phase = Phase::GameOver;
        return;
    }
    game.submitted.clear();
    game.guesses.clear();
    game.players
        .iter_mut()
        .for_each(|player| player.correct = false);
    game.phase = Phase::Collecting {
        end_at: now_ms() + game.round_seconds as u128 * 1000,
        submitted: Vec::new(),
    };
}

#[tauri::command]
fn choose_track(
    app: AppHandle,
    state: State<'_, AppState>,
    track: Track,
) -> Result<RoomState, String> {
    let mut game = state.game.lock().unwrap();
    if game.is_host {
        let player_id = game.player_id.clone();
        match &game.phase {
            Phase::Choosing { chooser_id } if *chooser_id == player_id => {
                start_track(&mut game, track, player_id, 0, 1);
            }
            Phase::Collecting { .. } => {
                submit_track(&mut game, player_id, track);
            }
            _ => return Ok(public_state(&game)),
        }
    } else {
        guest_send(
            &state,
            GuestMessage::ChooseTrack {
                player_id: game.player_id.clone(),
                track,
            },
        );
        drop(game);
        return Ok(public_state(&state.game.lock().unwrap()));
    }
    let room = public_state(&game);
    drop(game);
    broadcast(&app, &state);
    emit_state(&app, &room);
    Ok(room)
}

fn submit_track(game: &mut Game, player_id: String, track: Track) {
    if game.submitted.contains_key(&player_id) {
        return;
    }
    game.submitted.insert(player_id.clone(), track);
    if let Phase::Collecting { submitted, .. } = &mut game.phase {
        if !submitted.contains(&player_id) {
            submitted.push(player_id);
        }
    }
    if game.submitted.len() == game.players.len() {
        if let Some((owner_id, track)) = game.submitted.iter().next() {
            let owner_id = owner_id.clone();
            let track = track.clone();
            let count = game.submitted.len();
            start_track(game, track, owner_id, 0, count);
        }
    }
}

fn start_track(
    game: &mut Game,
    track: Track,
    owner_id: String,
    song_index: usize,
    song_count: usize,
) {
    game.players
        .iter_mut()
        .for_each(|player| player.correct = false);
    game.guesses.clear();
    game.phase = Phase::Active {
        owner_id,
        track,
        end_at: now_ms() + game.round_seconds as u128 * 1000,
        duration: game.round_seconds as u128 * 1000,
        song_index,
        song_count,
    };
}

#[tauri::command]
fn submit_guess(
    app: AppHandle,
    state: State<'_, AppState>,
    guess: String,
) -> Result<RoomState, String> {
    let guess = guess.trim().to_string();
    if guess.is_empty() {
        return Ok(public_state(&state.game.lock().unwrap()));
    }
    if state.game.lock().unwrap().is_host {
        handle_guess(
            &app,
            &state,
            state.game.lock().unwrap().player_id.clone(),
            guess,
        );
    } else if let Some(player_id) = Some(state.game.lock().unwrap().player_id.clone()) {
        guest_send(&state, GuestMessage::Guess { player_id, guess });
    }
    let room = public_state(&state.game.lock().unwrap());
    Ok(room)
}

fn handle_guess(app: &AppHandle, state: &AppState, player_id: String, guess: String) {
    let mut game = state.game.lock().unwrap();
    let (owner_id, secret, end_at, duration) = match &game.phase {
        Phase::Active {
            owner_id,
            track,
            end_at,
            duration,
            ..
        } => (owner_id.clone(), track.title.clone(), *end_at, *duration),
        _ => return,
    };
    if player_id == owner_id || now_ms() >= end_at {
        return;
    }
    let Some(player) = game
        .players
        .iter_mut()
        .find(|player| player.id == player_id)
    else {
        return;
    };
    if player.correct {
        return;
    }
    let correct = normalize(&guess) == normalize(&secret);
    let player_name = player.name.clone();
    if correct {
        player.correct = true;
        let remaining = end_at.saturating_sub(now_ms());
        let ratio = remaining as f64 / duration.max(1) as f64;
        player.score += 100 + (900.0 * ratio) as i32;
    }
    game.guesses.insert(
        0,
        Guess {
            player_name,
            text: guess,
            correct,
        },
    );
    let eligible: Vec<Player> = game
        .players
        .iter()
        .filter(|player| player.id != owner_id)
        .cloned()
        .collect();
    if eligible.iter().all(|player| player.correct) {
        reveal(&mut game);
    }
    let room = public_state(&game);
    drop(game);
    broadcast(app, state);
    emit_state(app, &room);
}

fn reveal(game: &mut Game) {
    if let Phase::Active {
        owner_id,
        track,
        song_index,
        song_count,
        ..
    } = &game.phase
    {
        let owner_id = owner_id.clone();
        let track = track.clone();
        let song_index = *song_index;
        let song_count = *song_count;
        let correct_count = game.players.iter().filter(|player| player.correct).count();
        if let Some(owner) = game.players.iter_mut().find(|player| player.id == owner_id) {
            owner.score += correct_count as i32 * 50;
        }
        game.phase = Phase::Reveal {
            track,
            song_index,
            song_count,
        };
    }
}

fn process_game_guess(game: &mut Game, player_id: String, guess: String) {
    let (owner_id, secret, end_at, duration) = match &game.phase {
        Phase::Active {
            owner_id,
            track,
            end_at,
            duration,
            ..
        } => (owner_id.clone(), track.title.clone(), *end_at, *duration),
        _ => return,
    };
    if player_id == owner_id || now_ms() >= end_at {
        return;
    }
    let Some(player) = game
        .players
        .iter_mut()
        .find(|player| player.id == player_id)
    else {
        return;
    };
    if player.correct {
        return;
    }
    let correct = normalize(&guess) == normalize(&secret);
    let player_name = player.name.clone();
    if correct {
        player.correct = true;
        let remaining = end_at.saturating_sub(now_ms());
        let ratio = remaining as f64 / duration.max(1) as f64;
        player.score += 100 + (900.0 * ratio) as i32;
    }
    game.guesses.insert(
        0,
        Guess {
            player_name,
            text: guess,
            correct,
        },
    );
    let eligible: Vec<Player> = game
        .players
        .iter()
        .filter(|player| player.id != owner_id)
        .cloned()
        .collect();
    if eligible.iter().all(|player| player.correct) {
        reveal(game);
    }
}

#[tauri::command]
fn reveal_round(app: AppHandle, state: State<'_, AppState>) -> Result<RoomState, String> {
    let mut game = state.game.lock().unwrap();
    if game.is_host {
        reveal(&mut game);
    }
    let room = public_state(&game);
    drop(game);
    broadcast(&app, &state);
    emit_state(&app, &room);
    Ok(room)
}

#[tauri::command]
fn next_phase(app: AppHandle, state: State<'_, AppState>) -> Result<RoomState, String> {
    let mut game = state.game.lock().unwrap();
    match game.phase.clone() {
        Phase::Reveal {
            song_index,
            song_count,
            ..
        } if game.round_type == RoundType::Everyone => {
            let next = song_index + 1;
            if next < song_count {
                let entries: Vec<(String, Track)> = game
                    .players
                    .iter()
                    .filter_map(|player| {
                        game.submitted
                            .get(&player.id)
                            .cloned()
                            .map(|track| (player.id.clone(), track))
                    })
                    .collect();
                if let Some((owner_id, track)) = entries.get(next) {
                    start_track(&mut game, track.clone(), owner_id.clone(), next, song_count);
                }
            } else {
                game.round_index += 1;
                begin_collecting(&mut game);
            }
        }
        Phase::Reveal { .. } => {
            game.round_index += 1;
            begin_choice(&mut game);
        }
        _ => {}
    }
    let room = public_state(&game);
    drop(game);
    broadcast(&app, &state);
    emit_state(&app, &room);
    Ok(room)
}

#[tauri::command]
async fn search_tracks(query: String) -> Result<Vec<Track>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let url = format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=song&limit=12",
        urlencoding::encode(query)
    );
    let response = reqwest::get(url).await.map_err(|error| error.to_string())?;
    let json: serde_json::Value = response.json().await.map_err(|error| error.to_string())?;
    let tracks = json["results"]
        .as_array()
        .unwrap_or(&Vec::new())
        .iter()
        .filter_map(|item| {
            Some(Track {
                title: item["trackName"].as_str()?.to_string(),
                artist: item["artistName"].as_str()?.to_string(),
                audio_url: item["previewUrl"].as_str()?.to_string(),
                cover_url: item["artworkUrl100"].as_str().map(str::to_string),
            })
        })
        .collect();
    Ok(tracks)
}

fn main() {
    tauri::Builder::default()
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            create_room,
            join_room,
            leave_room,
            sync_room,
            set_round_type,
            start_game,
            choose_track,
            submit_guess,
            reveal_round,
            next_phase,
            search_tracks
        ])
        .run(tauri::generate_context!())
        .expect("error while running Songtune");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_code_identity_is_case_insensitive() {
        assert_eq!(
            room_secret("abc123").public(),
            room_secret("ABC123").public()
        );
        assert_ne!(
            room_secret("abc123").public(),
            room_secret("XYZ789").public()
        );
    }

    #[test]
    fn title_matching_is_normalized() {
        assert_eq!(normalize("  Hey, Jude! "), "heyjude");
        assert_eq!(normalize("Hey Jude"), normalize("hey-jude"));
    }
}
