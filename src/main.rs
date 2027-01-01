#![windows_subsystem = "windows"]

use iroh::{
    endpoint::{presets, Connection},
    Endpoint, EndpointAddr, SecretKey,
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State};

const ALPN: &[u8] = b"tuner/room/3";
const MAX_MESSAGE: usize = 1024 * 1024;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn random_player_id() -> String {
    format!("{:x}{:016x}", now_ms(), rand::rng().random::<u64>())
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

fn normalize(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

fn short_title(title: &str) -> &str {
    let short = title.split(['(', '[']).next().unwrap_or(title);
    let short = short.split(" - ").next().unwrap_or(short).trim();
    if short.is_empty() { title } else { short }
}

/// Within one typo (two for long titles).
fn is_close(guess: &str, title: &str) -> bool {
    let guess: Vec<char> = normalize(guess).chars().collect();
    [title, short_title(title)].iter().any(|answer| {
        let answer: Vec<char> = normalize(answer).chars().collect();
        let allowed = match answer.len() {
            0..=3 => return false,
            4..=8 => 1,
            _ => 2,
        };
        let mut row: Vec<usize> = (0..=answer.len()).collect();
        for (i, g) in guess.iter().enumerate() {
            let mut diagonal = row[0];
            row[0] = i + 1;
            for (j, a) in answer.iter().enumerate() {
                let cost = (diagonal + usize::from(g != a)).min(row[j] + 1).min(row[j + 1] + 1);
                diagonal = row[j + 1];
                row[j + 1] = cost;
            }
        }
        row[answer.len()] <= allowed
    })
}

/// Pictures come from other players, so only accept small base64 JPEGs.
fn clean_avatar(avatar: Option<String>) -> Option<String> {
    avatar.filter(|a| {
        a.len() <= 16 * 1024
            && a.strip_prefix("data:image/jpeg;base64,").is_some_and(|data| {
                data.chars().all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c))
            })
    })
}

/// Accepts the full title, or the title without "(feat. ...)" / " - Remastered" suffixes.
fn title_matches(guess: &str, title: &str) -> bool {
    let short = short_title(title);
    let guess = normalize(guess);
    !guess.is_empty() && (guess == normalize(title) || guess == normalize(short))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Track {
    title: String,
    artist: String,
    audio_url: String,
    cover_url: Option<String>,
    /// Seconds into the preview where playback starts.
    #[serde(default)]
    start: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Player {
    id: String,
    name: String,
    score: i32,
    host: bool,
    correct: bool,
    #[serde(default)]
    ready: bool,
    /// Points earned and time taken in the current round.
    #[serde(default)]
    gained: i32,
    #[serde(default)]
    guess_ms: Option<u64>,
    /// Small JPEG data URL.
    #[serde(default)]
    avatar: Option<String>,
    /// Totals for the current match, used for awards and career history.
    #[serde(default)]
    stats: Stats,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Stats {
    correct: u32,
    fastest_ms: Option<u64>,
    /// Correct guesses other people made on songs this player picked.
    crowd: u32,
    close: u32,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum RoundType {
    #[default]
    Classic,
    Everyone,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "lowercase")]
enum Phase {
    #[default]
    Lobby,
    Choosing {
        chooser_id: String,
        end_at: u64,
    },
    Collecting {
        end_at: u64,
        submitted: Vec<String>,
    },
    Active {
        owner_id: String,
        track: Track,
        end_at: u64,
        duration: u64,
        song_index: usize,
        song_count: usize,
    },
    Reveal {
        owner_id: String,
        owner_name: String,
        track: Track,
        song_index: usize,
        song_count: usize,
    },
    GameOver,
    /// Guest side only: the host has gone.
    Closed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Guess {
    player_name: String,
    text: String,
    correct: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RoomState {
    revision: u64,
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
    hangman: bool,
    show_cover: bool,
    hint: Option<String>,
    now: u64,
    match_id: u64,
    next_host: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum GuestMessage {
    Join { player: Player },
    Leave { player_id: String },
    Sync { player_id: String, player_name: String },
    ChooseTrack { player_id: String, track: Track },
    Searched { tracks: Vec<Track> },
    Ready { ready: bool },
    Guess { player_id: String, guess: String },
}

#[derive(Default)]
struct Game {
    revision: u64,
    is_host: bool,
    player_id: String,
    player_name: String,
    player_avatar: Option<String>,
    code: String,
    players: Vec<Player>,
    round_index: usize,
    round_count: usize,
    round_seconds: u64,
    round_type: RoundType,
    phase: Phase,
    guesses: Vec<Guess>,
    submitted: HashMap<String, Track>,
    queue: Vec<(String, Track)>,
    timer: u64,
    hangman: bool,
    show_cover: bool,
    /// Scores of players who left, by lower-case name.
    departed: HashMap<String, (i32, Stats)>,
    match_id: u64,
    /// Each player's latest search results, and random songs for those who never searched.
    candidates: HashMap<String, Vec<Track>>,
    pool: Vec<Track>,
    next_host: Option<String>,
    joined: std::collections::HashSet<String>,
}

impl Game {
    fn snapshot(&self) -> RoomState {
        RoomState {
            revision: self.revision,
            code: self.code.clone(),
            role: if self.is_host { "host" } else { "guest" }.into(),
            player_id: self.player_id.clone(),
            players: self.players.clone(),
            round_index: self.round_index,
            round_count: self.round_count,
            round_seconds: self.round_seconds,
            round_type: self.round_type,
            phase: self.visible_phase(),
            guesses: self.guesses.clone(),
            hangman: self.hangman,
            show_cover: self.show_cover,
            hint: self.hint(),
            now: now_ms(),
            match_id: self.match_id,
            next_host: self.next_host.clone(),
        }
    }

    /// The answer never leaves the host while a song is being guessed.
    fn visible_phase(&self) -> Phase {
        let mut phase = self.phase.clone();
        if let (true, Phase::Active { track, .. }) = (self.is_host, &mut phase) {
            track.title.clear();
            track.artist.clear();
            if !self.show_cover {
                track.cover_url = None;
            }
        }
        phase
    }

    /// Hangman hint: letters appear over the round, never more than 60% of them.
    fn hint(&self) -> Option<String> {
        let Phase::Active { track, end_at, duration, .. } = &self.phase else {
            return None;
        };
        if !self.is_host || !self.hangman {
            return None;
        }
        let mut order: Vec<usize> = short_title(&track.title)
            .chars()
            .enumerate()
            .filter(|(_, c)| c.is_alphanumeric())
            .map(|(i, _)| i)
            .collect();
        order.sort_by_key(|i| Sha256::digest(format!("{end_at}:{i}")).to_vec());
        let elapsed = duration.saturating_sub(end_at.saturating_sub(now_ms()));
        let progress = (elapsed as f64 / (*duration).max(1) as f64 / 0.85).min(1.0);
        let shown = ((order.len() * 3 / 5) as f64 * progress) as usize;
        let hidden = &order[shown..];
        Some(
            short_title(&track.title)
                .chars()
                .enumerate()
                .map(|(i, c)| if hidden.contains(&i) { '_' } else { c })
                .collect(),
        )
    }

    /// Guest side: show the host's update as sent. Rebuilding it here would lose
    /// what only the host can work out (the hint and the host's clock).
    fn as_guest(&self, mut update: RoomState) -> RoomState {
        update.role = "guest".into();
        update.player_id = self.player_id.clone();
        update
    }

    /// Guest side: take the host's state, ignoring anything that arrives out of order.
    fn apply(&mut self, room: &RoomState) -> bool {
        if room.revision < self.revision {
            return false;
        }
        self.revision = room.revision;
        self.players = room.players.clone();
        self.round_index = room.round_index;
        self.round_count = room.round_count;
        self.round_seconds = room.round_seconds;
        self.round_type = room.round_type;
        self.phase = room.phase.clone();
        self.guesses = room.guesses.clone();
        self.hangman = room.hangman;
        self.show_cover = room.show_cover;
        self.match_id = room.match_id;
        self.next_host = room.next_host.clone();
        true
    }

    fn add_player(&mut self, id: String, name: String) {
        if self.players.iter().any(|p| p.id == id) {
            return;
        }
        let base: String = name.trim().chars().take(18).collect();
        let mut name = base.clone();
        let mut number = 2;
        while self.players.iter().any(|p| p.name.to_lowercase() == name.to_lowercase()) {
            name = format!("{base} {number}");
            number += 1;
        }
        let (score, stats) = self.departed.remove(&name.to_lowercase()).unwrap_or_default();
        self.players.push(Player { id, name, score, host: false, ready: false, correct: false, gained: 0, guess_ms: None, avatar: None, stats });
    }

    /// Removes a player and unsticks the round if the game was waiting on them.
    fn remove_player(&mut self, id: &str) {
        if let Some(p) = self.players.iter().find(|p| p.id == id) {
            self.departed.insert(p.name.to_lowercase(), (p.score, p.stats.clone()));
        }
        self.players.retain(|p| p.id != id);
        self.submitted.remove(id);
        match &mut self.phase {
            Phase::Choosing { chooser_id, .. } if chooser_id == id => self.begin_choice(),
            Phase::Collecting { submitted, .. } => {
                submitted.retain(|s| s != id);
                if !self.submitted.is_empty() && self.submitted.len() >= self.players.len() {
                    self.start_queue();
                }
            }
            Phase::Active { .. } => self.reveal_if_all_correct(),
            _ => {}
        }
    }

    /// Becomes host. An interrupted round restarts, because only the old host knew its songs.
    fn take_over(&mut self) {
        self.is_host = true;
        if self.next_host.take().is_none() {
            if let Some(old) = self.players.iter().find(|p| p.host) {
                self.departed.insert(old.name.to_lowercase(), (old.score, old.stats.clone()));
            }
            self.players.retain(|p| !p.host);
        }
        for p in &mut self.players {
            p.host = p.id == self.player_id;
        }
        self.revision += 1000;
        self.timer = 0;
        self.joined.clear();
        match self.phase {
            Phase::Active { .. } => {
                self.players.iter_mut().for_each(|p| p.score -= p.gained);
                self.begin_round();
            }
            Phase::Choosing { .. } | Phase::Collecting { .. } => self.begin_round(),
            Phase::Reveal { .. } => {
                self.round_index += 1;
                self.begin_round();
            }
            _ => {}
        }
    }

    fn reset_round(&mut self) {
        self.guesses.clear();
        self.players.iter_mut().for_each(|p| {
            p.correct = false;
            p.gained = 0;
            p.guess_ms = None;
        });
    }

    fn begin_round(&mut self) {
        if self.round_type == RoundType::Everyone {
            self.begin_collecting();
        } else {
            self.begin_choice();
        }
    }

    fn begin_choice(&mut self) {
        if self.round_index >= self.round_count || self.players.is_empty() {
            self.phase = Phase::GameOver;
            return;
        }
        self.reset_round();
        self.candidates.clear();
        let chooser_id = self.players[self.round_index % self.players.len()].id.clone();
        let end_at = now_ms() + self.round_seconds.max(60) * 1000;
        self.phase = Phase::Choosing { chooser_id, end_at };
    }

    fn begin_collecting(&mut self) {
        if self.round_index >= self.round_count {
            self.phase = Phase::GameOver;
            return;
        }
        self.submitted.clear();
        self.candidates.clear();
        self.reset_round();
        self.phase = Phase::Collecting {
            end_at: now_ms() + self.round_seconds * 1000,
            submitted: Vec::new(),
        };
    }

    /// From the player's own search if they made one, otherwise completely random.
    fn random_pick(&mut self, id: &str) -> Option<Track> {
        let mut rng = rand::rng();
        if let Some(list) = self.candidates.get(id).filter(|list| !list.is_empty()) {
            return Some(list[rng.random_range(0..list.len())].clone());
        }
        if self.pool.is_empty() {
            return None;
        }
        let index = rng.random_range(0..self.pool.len());
        Some(self.pool.swap_remove(index))
    }

    fn choose(&mut self, player_id: String, mut track: Track) {
        track.start = track.start.clamp(0.0, 25.0);
        if !self.players.iter().any(|p| p.id == player_id) {
            return;
        }
        match &mut self.phase {
            Phase::Choosing { chooser_id, .. } if *chooser_id == player_id => {
                self.start_track(player_id, track, 0, 1);
            }
            Phase::Collecting { submitted, .. } => {
                if !self.submitted.contains_key(&player_id) {
                    submitted.push(player_id.clone());
                    self.submitted.insert(player_id, track);
                    if self.submitted.len() >= self.players.len() {
                        self.start_queue();
                    }
                }
            }
            _ => {}
        }
    }

    /// Fixes the song order once, so no song is repeated or skipped.
    fn start_queue(&mut self) {
        self.queue = self
            .players
            .iter()
            .filter_map(|p| self.submitted.get(&p.id).map(|t| (p.id.clone(), t.clone())))
            .collect();
        self.play_queued(0);
    }

    fn play_queued(&mut self, index: usize) {
        match self.queue.get(index).cloned() {
            Some((owner, track)) => self.start_track(owner, track, index, self.queue.len()),
            None => {
                self.round_index += 1;
                self.begin_collecting();
            }
        }
    }

    fn start_track(&mut self, owner_id: String, track: Track, song_index: usize, song_count: usize) {
        self.reset_round();
        let duration = self.round_seconds * 1000;
        self.phase = Phase::Active {
            owner_id,
            track,
            end_at: now_ms() + duration,
            duration,
            song_index,
            song_count,
        };
    }

    fn guess(&mut self, player_id: String, guess: String) {
        let Phase::Active { owner_id, track, end_at, duration, .. } = &self.phase else {
            return;
        };
        let now = now_ms();
        if player_id == *owner_id || now >= *end_at {
            return;
        }
        let correct = title_matches(&guess, &track.title);
        let ratio = (*end_at - now) as f64 / (*duration).max(1) as f64;
        let elapsed = duration.saturating_sub(*end_at - now);
        let Some(player) = self.players.iter_mut().find(|p| p.id == player_id) else {
            return;
        };
        if player.correct {
            return;
        }
        // A near miss is only reported to the guesser: showing it would give the answer away.
        if !correct && is_close(&guess, &track.title) {
            player.stats.close += 1;
            return;
        }
        if correct {
            player.stats.correct += 1;
            player.stats.fastest_ms = Some(player.stats.fastest_ms.map_or(elapsed, |best| best.min(elapsed)));
            player.correct = true;
            player.gained = 100 + (900.0 * ratio) as i32;
            player.guess_ms = Some(elapsed);
            player.score += player.gained;
        }
        let entry = Guess {
            player_name: player.name.clone(),
            // Don't leak the answer to players who are still guessing.
            text: if correct { "Got it!".into() } else { guess.chars().take(100).collect() },
            correct,
        };
        self.guesses.insert(0, entry);
        self.guesses.truncate(50);
        self.reveal_if_all_correct();
    }

    fn reveal_if_all_correct(&mut self) {
        let Phase::Active { owner_id, .. } = &self.phase else {
            return;
        };
        let mut others = self.players.iter().filter(|p| p.id != *owner_id).peekable();
        if others.peek().is_some() && others.all(|p| p.correct) {
            self.reveal();
        }
    }

    fn reveal(&mut self) {
        let Phase::Active { owner_id, track, song_index, song_count, .. } = self.phase.clone() else {
            return;
        };
        let correct = self.players.iter().filter(|p| p.correct).count() as i32;
        if let Some(owner) = self.players.iter_mut().find(|p| p.id == owner_id) {
            owner.stats.crowd += correct as u32;
            owner.gained = correct * 50;
            owner.score += owner.gained;
        }
        let owner_name = self
            .players
            .iter()
            .find(|p| p.id == owner_id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "A player who left".into());
        self.phase = Phase::Reveal { owner_id, owner_name, track, song_index, song_count };
    }

    fn next(&mut self) {
        let Phase::Reveal { song_index, .. } = self.phase else {
            return;
        };
        if self.round_type == RoundType::Everyone {
            self.play_queued(song_index + 1);
        } else {
            self.round_index += 1;
            self.begin_choice();
        }
    }

    fn deadline(&self) -> Option<u64> {
        match self.phase {
            Phase::Active { end_at, .. }
            | Phase::Collecting { end_at, .. }
            | Phase::Choosing { end_at, .. } => Some(end_at),
            _ => None,
        }
    }

    fn expire(&mut self) {
        match self.phase.clone() {
            Phase::Active { .. } => self.reveal(),
            Phase::Collecting { submitted, .. } => {
                let missing: Vec<String> = self
                    .players
                    .iter()
                    .map(|p| p.id.clone())
                    .filter(|id| !submitted.contains(id))
                    .collect();
                for id in missing {
                    if let Some(track) = self.random_pick(&id) {
                        self.choose(id, track);
                    }
                }
                if matches!(self.phase, Phase::Collecting { .. }) {
                    self.start_queue();
                }
            }
            Phase::Choosing { chooser_id, .. } => match self.random_pick(&chooser_id) {
                Some(track) => self.choose(chooser_id, track),
                None => {
                    // Nothing to pick from (offline): skip the turn.
                    self.round_index += 1;
                    self.begin_choice();
                }
            },
            _ => {}
        }
    }
}

type Peers = Arc<Mutex<HashMap<String, Connection>>>;
type Emit = Arc<dyn Fn(RoomState) + Send + Sync>;

#[derive(Clone)]
struct Room {
    game: Arc<Mutex<Game>>,
    peers: Peers,
    emit: Emit,
}

#[derive(Default)]
struct AppState {
    game: Arc<Mutex<Game>>,
    peers: Peers,
    guest: Mutex<Option<Connection>>,
    // Must be kept alive (and closed on leave) for the whole time we are in a room.
    endpoint: Mutex<Option<Endpoint>>,
}

impl AppState {
    fn room(&self, app: &AppHandle) -> Room {
        let app = app.clone();
        Room {
            game: self.game.clone(),
            peers: self.peers.clone(),
            emit: Arc::new(move |state| {
                let _ = app.emit("room-state", state);
            }),
        }
    }
}

async fn send(connection: Connection, payload: String) {
    if let Ok((mut stream, _)) = connection.open_bi().await {
        let _ = stream.write_all(payload.as_bytes()).await;
        let _ = stream.finish();
    }
}

async fn receive(connection: &Connection) -> Option<Vec<u8>> {
    loop {
        let (_, mut stream) = connection.accept_bi().await.ok()?;
        if let Ok(bytes) = stream.read_to_end(MAX_MESSAGE).await {
            return Some(bytes);
        }
    }
}

/// Host side: send the new state to every guest and to our own window.
fn publish(room: &Room) -> RoomState {
    let (state, new_deadline) = {
        let mut game = room.game.lock().unwrap();
        game.revision += 1;
        let deadline = game.deadline().filter(|end| *end != game.timer);
        if let Some(end) = deadline {
            game.timer = end;
        }
        (game.snapshot(), deadline)
    };
    let payload = serde_json::to_string(&state).unwrap_or_default();
    for connection in room.peers.lock().unwrap().values() {
        tauri::async_runtime::spawn(send(connection.clone(), payload.clone()));
    }
    (room.emit)(state.clone());
    if let Some(end) = new_deadline {
        let room = room.clone();
        tauri::async_runtime::spawn(async move {
            let mut sent = room.game.lock().unwrap().hint();
            loop {
                let wait = end.saturating_sub(now_ms()).min(500);
                tokio::time::sleep(Duration::from_millis(wait)).await;
                let (done, changed) = {
                    let mut game = room.game.lock().unwrap();
                    if !game.is_host || game.deadline() != Some(end) {
                        return;
                    }
                    if now_ms() >= end {
                        game.expire();
                        (true, true)
                    } else {
                        let hint = game.hint();
                        let changed = hint != sent;
                        sent = hint;
                        (false, changed)
                    }
                };
                if changed {
                    publish(&room);
                }
                if done {
                    return;
                }
            }
        });
    }
    state
}

async fn serve(room: Room, endpoint: Endpoint) {
    while let Some(incoming) = endpoint.accept().await {
        let room = room.clone();
        tauri::async_runtime::spawn(async move {
            let Ok(accepting) = incoming.accept() else { return };
            let Ok(connection) = accepting.await else { return };
            let key = connection.remote_id().to_string();
            room.peers.lock().unwrap().insert(key.clone(), connection.clone());
            // The player this connection belongs to; later messages can't speak for others.
            let mut id: Option<String> = None;
            while let Some(bytes) = receive(&connection).await {
                let Ok(message) = serde_json::from_slice::<GuestMessage>(&bytes) else {
                    continue;
                };
                {
                    let mut game = room.game.lock().unwrap();
                    match message {
                        GuestMessage::Join { player } => {
                            let known = game.players.iter().any(|p| p.id == player.id);
                            // Someone else's identity, or a full room: refuse.
                            if id.is_none()
                                && (player.id == game.player_id
                                    || game.joined.contains(&player.id)
                                    || (!known && game.players.len() >= 16))
                            {
                                break;
                            }
                            let own = id.get_or_insert(player.id).clone();
                            game.joined.insert(own.clone());
                            game.add_player(own.clone(), player.name);
                            if let Some(joined) = game.players.iter_mut().find(|p| p.id == own) {
                                joined.avatar = clean_avatar(player.avatar);
                            }
                        }
                        GuestMessage::Sync { .. } => {}
                        GuestMessage::Leave { .. } => break,
                        GuestMessage::ChooseTrack { track, .. } => {
                            if let Some(own) = &id {
                                game.choose(own.clone(), track);
                            }
                        }
                        GuestMessage::Searched { tracks } => {
                            if let Some(own) = &id {
                                game.candidates.insert(own.clone(), tracks.into_iter().take(12).collect());
                            }
                        }
                        GuestMessage::Ready { ready } => {
                            if let Some(p) = game.players.iter_mut().find(|p| Some(&p.id) == id.as_ref()) {
                                p.ready = ready;
                            }
                        }
                        GuestMessage::Guess { guess, .. } => {
                            if let Some(own) = &id {
                                game.guess(own.clone(), guess);
                            }
                        }
                    }
                }
                publish(&room);
            }
            // Only now is the guest gone.
            room.peers.lock().unwrap().remove(&key);
            // After handing over, this game belongs to the new host.
            if !room.game.lock().unwrap().is_host {
                return;
            }
            if let Some(id) = id {
                room.game.lock().unwrap().remove_player(&id);
                publish(&room);
            }
        });
    }
}

/// Guest side: connect, join, and keep applying the host's updates.
async fn connect_guest(
    room: Room,
    endpoint: &Endpoint,
    address: EndpointAddr,
) -> Result<(Connection, RoomState), String> {
    let timeout = Duration::from_secs(15);
    let connection = tokio::time::timeout(timeout, endpoint.connect(address, ALPN))
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or("Room not found. Check the code and try again.")?;
    let player = {
        let game = room.game.lock().unwrap();
        Player {
            id: game.player_id.clone(),
            name: game.player_name.clone(),
            score: 0,
            host: false,
            ready: false,
            correct: false,
            gained: 0,
            guess_ms: None,
            avatar: game.player_avatar.clone(),
            stats: Stats::default(),
        }
    };
    let join = serde_json::to_string(&GuestMessage::Join { player }).map_err(|e| e.to_string())?;
    send(connection.clone(), join).await;
    let bytes = tokio::time::timeout(timeout, receive(&connection))
        .await
        .ok()
        .flatten()
        .ok_or("Timed out while joining the room.")?;
    let first: RoomState =
        serde_json::from_slice(&bytes).map_err(|_| "Host did not return a valid room state.")?;
    let joined = {
        let mut game = room.game.lock().unwrap();
        game.apply(&first);
        game.as_guest(first)
    };
    let listener = connection.clone();
    let code = joined.code.clone();
    tauri::async_runtime::spawn(async move {
        while let Some(bytes) = receive(&listener).await {
            let Ok(update) = serde_json::from_slice::<RoomState>(&bytes) else {
                continue;
            };
            let state = {
                let mut game = room.game.lock().unwrap();
                // Stop if we have left or moved to another room.
                if game.code != update.code {
                    return;
                }
                if !game.apply(&update) {
                    continue;
                }
                game.as_guest(update)
            };
            (room.emit)(state);
        }
        // The connection ended. If we didn't leave on purpose, the host has gone.
        let closed = {
            let mut game = room.game.lock().unwrap();
            if game.code != code {
                return;
            }
            let mut state = game.snapshot();
            state.phase = Phase::Closed;
            state
        };
        (room.emit)(closed);
    });
    Ok((connection, joined))
}

/// Leaves whatever room we are in and shuts its networking down.
async fn disconnect(state: &AppState) {
    let guest = state.guest.lock().unwrap().take();
    let endpoint = state.endpoint.lock().unwrap().take();
    let player_id = state.game.lock().unwrap().player_id.clone();
    *state.game.lock().unwrap() = Game::default();
    state.peers.lock().unwrap().clear();
    if let Some(connection) = guest {
        let leave = serde_json::to_string(&GuestMessage::Leave { player_id }).unwrap_or_default();
        send(connection, leave).await;
    }
    if let Some(endpoint) = endpoint {
        endpoint.close().await;
    }
}

async fn try_join(app: &AppHandle, state: &AppState, code: &str, seconds: u64) -> Option<RoomState> {
    let endpoint = Endpoint::builder(presets::N0).bind().await.ok()?;
    let address = EndpointAddr::from(room_secret(code).public());
    let attempt = connect_guest(state.room(app), &endpoint, address);
    let (connection, joined) = tokio::time::timeout(Duration::from_secs(seconds), attempt).await.ok()?.ok()?;
    if state.game.lock().unwrap().code != code {
        return None;
    }
    *state.guest.lock().unwrap() = Some(connection);
    *state.endpoint.lock().unwrap() = Some(endpoint);
    Some(joined)
}

/// The chosen player (or the next in the list) hosts under the same code; the rest rejoin.
#[tauri::command]
async fn migrate_host(app: AppHandle, state: State<'_, AppState>) -> Result<RoomState, String> {
    let (me, code, chosen, mut order) = {
        let game = state.game.lock().unwrap();
        let order: Vec<String> = game.players.iter().filter(|p| !p.host).map(|p| p.id.clone()).collect();
        (game.player_id.clone(), game.code.clone(), game.next_host.clone(), order)
    };
    if let Some(id) = &chosen {
        order.retain(|other| other != id);
        order.insert(0, id.clone());
    }
    state.guest.lock().unwrap().take();
    state.peers.lock().unwrap().clear();
    let old = state.endpoint.lock().unwrap().take();
    if let Some(endpoint) = old {
        endpoint.close().await;
    }
    for id in order {
        if state.game.lock().unwrap().code != code {
            break;
        }
        if id != me {
            for _ in 0..3 {
                if let Some(joined) = try_join(&app, &state, &code, 20).await {
                    return Ok(joined);
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            continue;
        }
        // Unplanned: the old host may still be there and only our link dropped.
        if chosen.is_none() {
            if let Some(joined) = try_join(&app, &state, &code, 5).await {
                return Ok(joined);
            }
        }
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(room_secret(&code))
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .map_err(|e| e.to_string())?;
        let _ = tokio::time::timeout(Duration::from_secs(10), endpoint.online()).await;
        {
            let mut game = state.game.lock().unwrap();
            if game.code != code {
                break;
            }
            game.take_over();
        }
        *state.endpoint.lock().unwrap() = Some(endpoint.clone());
        let room = state.room(&app);
        tauri::async_runtime::spawn(serve(room.clone(), endpoint));
        tauri::async_runtime::spawn(fill_pool(state.game.clone()));
        let later = room.clone();
        tauri::async_runtime::spawn(async move {
            // Drop anyone who never reconnected.
            tokio::time::sleep(Duration::from_secs(75)).await;
            {
                let mut game = later.game.lock().unwrap();
                if !game.is_host || game.code != code {
                    return;
                }
                let gone: Vec<String> = game.players.iter()
                    .filter(|p| !p.host && !game.joined.contains(&p.id))
                    .map(|p| p.id.clone())
                    .collect();
                gone.iter().for_each(|id| game.remove_player(id));
            }
            publish(&later);
        });
        return Ok(publish(&room));
    }
    Err("Could not reconnect to the room.".into())
}

#[tauri::command]
async fn transfer_host(app: AppHandle, state: State<'_, AppState>, player_id: String) -> Result<RoomState, String> {
    host_action(&app, &state, |game| {
        if !game.players.iter().any(|p| p.id == player_id && !p.host) {
            return Err("That player has left.".into());
        }
        game.next_host = Some(player_id);
        Ok(())
    })?;
    // Give the news time to arrive before closing.
    tokio::time::sleep(Duration::from_millis(750)).await;
    state.game.lock().unwrap().is_host = false;
    migrate_host(app, state).await
}

#[tauri::command]
async fn create_room(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    avatar: Option<String>,
    rounds: usize,
    seconds: u64,
    round_type: Option<RoundType>,
) -> Result<RoomState, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("Enter a player name.".into());
    }
    disconnect(&state).await;
    let code = random_code();
    let endpoint = Endpoint::builder(presets::N0)
        .secret_key(room_secret(&code))
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .map_err(|e| e.to_string())?;
    // Wait until we are reachable before showing the code.
    let _ = tokio::time::timeout(Duration::from_secs(10), endpoint.online()).await;
    let player_id = random_player_id();
    {
        let mut game = state.game.lock().unwrap();
        *game = Game {
            is_host: true,
            player_id: player_id.clone(),
            player_name: name.clone(),
            player_avatar: clean_avatar(avatar.clone()),
            code,
            round_count: rounds.clamp(1, 20),
            round_seconds: seconds.clamp(10, 180),
            round_type: round_type.unwrap_or(RoundType::Everyone),
            hangman: true,
            show_cover: true,
            players: vec![Player { id: player_id, name, score: 0, host: true, ready: false, correct: false, gained: 0, guess_ms: None, avatar: clean_avatar(avatar), stats: Stats::default() }],
            ..Game::default()
        };
    }
    *state.endpoint.lock().unwrap() = Some(endpoint.clone());
    let room = state.room(&app);
    tauri::async_runtime::spawn(serve(room.clone(), endpoint));
    tauri::async_runtime::spawn(fill_pool(state.game.clone()));
    Ok(publish(&room))
}

#[tauri::command]
async fn join_room(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    avatar: Option<String>,
    code: String,
) -> Result<RoomState, String> {
    let name = name.trim().to_string();
    let code = code.trim().to_uppercase();
    if name.is_empty() || code.len() != 6 {
        return Err("Enter a name and 6-character room code.".into());
    }
    disconnect(&state).await;
    {
        let mut game = state.game.lock().unwrap();
        game.player_id = random_player_id();
        game.player_name = name;
        game.player_avatar = clean_avatar(avatar);
        game.code = code.clone();
    }
    let endpoint = Endpoint::builder(presets::N0)
        .bind()
        .await
        .map_err(|e| e.to_string())?;
    let address = EndpointAddr::from(room_secret(&code).public());
    let (connection, joined) = connect_guest(state.room(&app), &endpoint, address).await?;
    *state.guest.lock().unwrap() = Some(connection);
    *state.endpoint.lock().unwrap() = Some(endpoint);
    Ok(joined)
}

fn guest_send(state: &AppState, message: GuestMessage) {
    let payload = serde_json::to_string(&message).unwrap_or_default();
    if let Some(connection) = state.guest.lock().unwrap().clone() {
        tauri::async_runtime::spawn(send(connection, payload));
    }
}

#[tauri::command]
fn sync_room(state: State<'_, AppState>) -> Result<(), String> {
    let (is_host, player_id, player_name) = {
        let game = state.game.lock().unwrap();
        (game.is_host, game.player_id.clone(), game.player_name.clone())
    };
    if !is_host {
        guest_send(&state, GuestMessage::Sync { player_id, player_name });
    }
    Ok(())
}

#[tauri::command]
async fn leave_room(app: AppHandle, state: State<'_, AppState>) -> Result<RoomState, String> {
    disconnect(&state).await;
    let room = state.game.lock().unwrap().snapshot();
    let _ = app.emit("room-state", &room);
    Ok(room)
}

/// Runs a host-only change and tells everyone about it.
fn host_action(
    app: &AppHandle,
    state: &AppState,
    action: impl FnOnce(&mut Game) -> Result<(), String>,
) -> Result<RoomState, String> {
    {
        let mut game = state.game.lock().unwrap();
        if !game.is_host {
            return Err("Only the host can do that.".into());
        }
        action(&mut game)?;
    }
    Ok(publish(&state.room(app)))
}

#[tauri::command]
fn set_round_type(
    app: AppHandle,
    state: State<'_, AppState>,
    round_type: RoundType,
) -> Result<RoomState, String> {
    host_action(&app, &state, |game| {
        if !matches!(game.phase, Phase::Lobby | Phase::GameOver) {
            return Err("Change the game mode while in the lobby.".into());
        }
        game.round_type = round_type;
        Ok(())
    })
}

#[tauri::command]
fn set_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    rounds: usize,
    seconds: u64,
    hangman: bool,
    show_cover: bool,
) -> Result<RoomState, String> {
    host_action(&app, &state, |game| {
        if !matches!(game.phase, Phase::Lobby | Phase::GameOver) {
            return Err("Change settings in the lobby.".into());
        }
        game.round_count = rounds.clamp(1, 20);
        game.round_seconds = seconds.clamp(10, 180);
        game.hangman = hangman;
        game.show_cover = show_cover;
        Ok(())
    })
}

#[tauri::command]
fn back_to_lobby(app: AppHandle, state: State<'_, AppState>) -> Result<RoomState, String> {
    host_action(&app, &state, |game| {
        if !matches!(game.phase, Phase::GameOver) {
            return Err("The game is still running.".into());
        }
        game.phase = Phase::Lobby;
        game.reset_round();
        game.players.iter_mut().for_each(|p| p.score = 0);
        game.departed.clear();
        Ok(())
    })
}

#[tauri::command]
fn start_game(app: AppHandle, state: State<'_, AppState>) -> Result<RoomState, String> {
    host_action(&app, &state, |game| {
        if game.players.iter().any(|p| !p.host && !p.ready) {
            return Err("Waiting for everyone to ready up.".into());
        }
        game.round_index = 0;
        game.players.iter_mut().for_each(|p| {
            p.ready = false;
            p.score = 0;
            p.stats = Stats::default();
        });
        game.departed.clear();
        game.match_id = now_ms();
        game.begin_round();
        Ok(())
    })
    .inspect(|_| {
        tauri::async_runtime::spawn(fill_pool(state.game.clone()));
    })
}

#[tauri::command]
fn choose_track(app: AppHandle, state: State<'_, AppState>, track: Track) -> Result<RoomState, String> {
    let (is_host, player_id) = {
        let game = state.game.lock().unwrap();
        (game.is_host, game.player_id.clone())
    };
    if is_host {
        return host_action(&app, &state, |game| {
            game.choose(player_id, track);
            Ok(())
        });
    }
    guest_send(&state, GuestMessage::ChooseTrack { player_id, track });
    let room = state.game.lock().unwrap().snapshot();
    Ok(room)
}

#[tauri::command]
fn submit_guess(app: AppHandle, state: State<'_, AppState>, guess: String) -> Result<RoomState, String> {
    let guess = guess.trim().to_string();
    let (is_host, player_id) = {
        let game = state.game.lock().unwrap();
        (game.is_host, game.player_id.clone())
    };
    if !guess.is_empty() {
        if is_host {
            return host_action(&app, &state, |game| {
                game.guess(player_id, guess);
                Ok(())
            });
        }
        guest_send(&state, GuestMessage::Guess { player_id, guess });
    }
    let room = state.game.lock().unwrap().snapshot();
    Ok(room)
}

#[tauri::command]
fn set_ready(state: State<'_, AppState>, ready: bool) {
    guest_send(&state, GuestMessage::Ready { ready });
}

#[tauri::command]
fn reveal_round(app: AppHandle, state: State<'_, AppState>) -> Result<RoomState, String> {
    host_action(&app, &state, |game| {
        game.reveal();
        Ok(())
    })
}

#[tauri::command]
fn export_career(app: AppHandle, data: String) -> Result<String, String> {
    let dir = app.path().download_dir().map_err(|e| e.to_string())?;
    let path = dir.join(format!("tuner-career-{}.json", now_ms()));
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

#[tauri::command]
fn next_phase(app: AppHandle, state: State<'_, AppState>) -> Result<RoomState, String> {
    host_action(&app, &state, |game| {
        game.next();
        Ok(())
    })
}

async fn fetch_tracks(query: String, options: &str) -> Result<Vec<Track>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let url = format!(
        "https://itunes.apple.com/search?term={}&media=music&entity=song&{options}",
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
                start: 0.0,
            })
        })
        .collect();
    Ok(tracks)
}

/// Keeps random songs ready for players who run out of time.
async fn fill_pool(game: Arc<Mutex<Game>>) {
    const TERMS: &[&str] = &["love", "night", "summer", "dance", "heart", "fire", "dream", "rock", "pop", "home", "baby", "time",
        "hip hop", "country", "jazz", "soul", "indie", "metal", "punk", "disco", "reggae", "blues", "folk", "funk",
        "electronic", "r&b", "latin", "k-pop", "60s", "70s", "80s", "90s", "2000s", "2010s", "party", "road",
        "rain", "sun", "moon", "girl", "boy", "city", "ocean", "gold", "wild", "forever", "tonight", "river"];
    let mut pool = Vec::new();
    for _ in 0..4 {
        let term = TERMS[rand::rng().random_range(0..TERMS.len())];
        if let Ok(tracks) = fetch_tracks(term.into(), "limit=50").await {
            pool.extend(tracks);
        }
    }
    if !pool.is_empty() {
        game.lock().unwrap().pool = pool;
    }
}

#[tauri::command]
async fn search_tracks(state: State<'_, AppState>, query: String) -> Result<Vec<Track>, String> {
    let (general, artist) = tokio::join!(
        fetch_tracks(query.clone(), "limit=50"),
        fetch_tracks(query, "limit=50&attribute=artistTerm")
    );
    let mut tracks = general?;
    // If the artist pass fails, keep the general results.
    tracks.extend(artist.unwrap_or_default());
    let mut seen = std::collections::HashSet::new();
    tracks.retain(|t| seen.insert((normalize(&t.title), normalize(&t.artist))));
    let (is_host, player_id) = {
        let game = state.game.lock().unwrap();
        (game.is_host, game.player_id.clone())
    };
    if is_host {
        state.game.lock().unwrap().candidates.insert(player_id, tracks.clone());
    } else {
        guest_send(&state, GuestMessage::Searched { tracks: tracks.clone() });
    }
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
            set_settings,
            back_to_lobby,
            start_game,
            choose_track,
            submit_guess,
            next_phase,
            set_ready,
            reveal_round,
            export_career,
            migrate_host,
            transfer_host,
            search_tracks
        ])
        .run(tauri::generate_context!())
        .expect("error while running tuner");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_code_identity_is_case_insensitive() {
        assert_eq!(room_secret("abc123").public(), room_secret("ABC123").public());
        assert_ne!(room_secret("abc123").public(), room_secret("XYZ789").public());
    }

    #[test]
    fn title_matching_is_normalized() {
        assert!(title_matches("  hey jude! ", "Hey Jude - Remastered 2015"));
        assert!(title_matches("stay", "Stay (feat. Someone)"));
        assert!(!title_matches("wrong", "夜に駆ける"));
    }

    fn room(id: &str, host: bool) -> Room {
        let mut game = Game {
            is_host: host,
            player_id: id.into(),
            player_name: id.into(),
            code: "TEST22".into(),
            round_count: 2,
            round_seconds: 30,
            ..Game::default()
        };
        if host {
            game.add_player(id.into(), id.into());
        }
        Room { game: Arc::new(Mutex::new(game)), peers: Peers::default(), emit: Arc::new(|_| {}) }
    }

    async fn until(room: &Room, check: impl Fn(&Game) -> bool) {
        for _ in 0..200 {
            if check(&room.game.lock().unwrap()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("state never arrived");
    }

    fn track(title: &str) -> Track {
        Track { title: title.into(), artist: "a".into(), audio_url: "u".into(), cover_url: None, start: 0.0 }
    }

    /// Plays whole games over real Iroh connections (local, no relay).
    #[tokio::test(flavor = "multi_thread")]
    async fn host_and_two_guests_play_both_modes() {
        let host = room("host", true);
        let server = Endpoint::builder(presets::Minimal)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        tokio::spawn(serve(host.clone(), server.clone()));
        let mut guests = Vec::new();
        let picture = "data:image/jpeg;base64,AAAA";
        assert_eq!(clean_avatar(Some("https://evil/x.png".into())), None);
        let seen: Arc<Mutex<Vec<RoomState>>> = Arc::default();
        for id in ["ann", "bob"] {
            let mut guest = room(id, false);
            guest.game.lock().unwrap().player_avatar = Some(picture.into());
            let sink = seen.clone();
            guest.emit = Arc::new(move |state| sink.lock().unwrap().push(state));
            let endpoint = Endpoint::builder(presets::Minimal).bind().await.unwrap();
            let (connection, _) =
                connect_guest(guest.clone(), &endpoint, server.addr()).await.unwrap();
            guests.push((guest, connection, endpoint));
        }
        let ids = ["host", "ann", "bob"];
        for player in &host.game.lock().unwrap().players[1..] {
            assert_eq!(player.avatar.as_deref(), Some(picture));
        }
        for mode in [RoundType::Classic, RoundType::Everyone] {
            {
                let mut game = host.game.lock().unwrap();
                game.round_type = mode;
                game.round_index = 0;
                game.begin_round();
            }
            publish(&host);
            let mut songs = 0;
            loop {
                let phase = host.game.lock().unwrap().phase.clone();
                for (guest, ..) in &guests {
                    let revision = host.game.lock().unwrap().revision;
                    until(guest, |g| g.revision >= revision).await;
                }
                match phase {
                    Phase::GameOver => break,
                    Phase::Choosing { chooser_id, .. } => {
                        host.game.lock().unwrap().choose(chooser_id, track("Song"));
                    }
                    Phase::Collecting { .. } => {
                        // Guests submit over the network, the host locally.
                        for ((_, connection, _), id) in guests.iter().zip(&ids[1..]) {
                            let message = GuestMessage::ChooseTrack {
                                player_id: id.to_string(),
                                track: track("Song"),
                            };
                            send(connection.clone(), serde_json::to_string(&message).unwrap()).await;
                        }
                        host.game.lock().unwrap().choose("host".into(), track("Song"));
                        until(&host, |g| matches!(g.phase, Phase::Active { .. })).await;
                    }
                    Phase::Active { owner_id, .. } => {
                        songs += 1;
                        host.game.lock().unwrap().guess("host".into(), "song".into());
                        for ((_, connection, _), id) in guests.iter().zip(&ids[1..]) {
                            let message = GuestMessage::Guess {
                                player_id: id.to_string(),
                                guess: "song".into(),
                            };
                            if owner_id != *id {
                                send(connection.clone(), serde_json::to_string(&message).unwrap())
                                    .await;
                            }
                        }
                        until(&host, |g| matches!(g.phase, Phase::Reveal { .. })).await;
                        for p in &host.game.lock().unwrap().players {
                            assert!(p.gained > 0);
                            assert_eq!(p.guess_ms.is_some(), p.id != owner_id);
                        }
                    }
                    Phase::Reveal { .. } => host.game.lock().unwrap().next(),
                    Phase::Lobby | Phase::Closed => panic!("left the game"),
                }
                publish(&host);
            }
            assert_eq!(songs, if mode == RoundType::Classic { 2 } else { 6 });
        }
        // Guests' windows get the hint, without the title.
        {
            let mut game = host.game.lock().unwrap();
            game.hangman = true;
            game.start_track("host".into(), track("Hey Jude"), 0, 1);
        }
        let revision = publish(&host).revision;
        for (guest, ..) in &guests {
            until(guest, |g| g.revision >= revision).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        for id in ["ann", "bob"] {
            let seen = seen.lock().unwrap();
            let state = seen.iter().rev().find(|s| s.player_id == id).unwrap();
            assert_eq!(state.hint.as_deref(), Some("___ ____"));
            assert_eq!(state.role, "guest");
            assert!(matches!(&state.phase, Phase::Active { track, .. } if track.title.is_empty()));
        }

        // Hints hide the answer, and an idle chooser is skipped.
        {
            let mut game = host.game.lock().unwrap();
            game.hangman = true;
            game.start_track("ann".into(), track("Hey Jude - Remastered"), 0, 1);
            let state = game.snapshot();
            assert_eq!(state.hint.as_deref(), Some("___ ____"));
            assert!(matches!(state.phase, Phase::Active { track, .. } if track.title.is_empty()));
            if let Phase::Active { end_at, .. } = &mut game.phase {
                *end_at = now_ms();
            }
            assert_eq!(game.hint().unwrap().matches('_').count(), 3);
            game.round_type = RoundType::Classic;
            game.round_index = 0;
            game.begin_choice();
            game.expire();
            assert_eq!(game.round_index, 1);
            // Duplicate names are numbered, and a returning player keeps their score.
            game.add_player("x".into(), "ANN".into());
            assert_eq!(game.players.last().unwrap().name, "ANN 2");
            game.players.last_mut().unwrap().score = 70;
            game.remove_player("x");
            game.add_player("y".into(), "ann 2".into());
            assert_eq!(game.players.last().unwrap().score, 70);
            game.remove_player("y");
        }
        {
            let mut game = host.game.lock().unwrap();
            // So close: not shown to anyone else, and no points.
            game.start_track("host".into(), track("Poker Face"), 0, 1);
            game.guess("ann".into(), "pokr face".into());
            assert_eq!(game.players[1].stats.close, 1);
            assert!(game.guesses.is_empty() && !game.players[1].correct);
            // Out of time: pick from the search if there was one, else from the pool.
            game.pool = vec![track("Random")];
            game.round_type = RoundType::Everyone;
            game.round_index = 0;
            game.begin_collecting();
            game.candidates.insert("ann".into(), vec![track("Searched")]);
            game.expire();
            assert_eq!(game.submitted["ann"].title, "Searched");
            assert!(game.submitted.values().any(|t| t.title == "Random"));
        }
        // A guest dropping out is removed from the room.
        guests[0].2.close().await;
        until(&host, |g| g.players.len() == 2).await;
        server.close().await;
    }
}