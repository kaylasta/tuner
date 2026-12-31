const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (selector) => document.querySelector(selector);
const state = {
  room: null,
  role: null,
  playerId: null,
  sound: true,
  audio: null,
  searchResults: [],
};

setInterval(async () => {
  if (!state.room) return;
  try {
    const room = await invoke("sync_room");
    if (state.room && room.code) render(room);
  } catch (error) {
    console.error(error);
  }
}, 2000);

function toast(message) {
  const element = $("#toast");
  element.textContent = message;
  element.classList.add("show");
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => element.classList.remove("show"), 2400);
}

function showGame() {
  $("#homeView").classList.add("hidden");
  $("#gameView").classList.remove("hidden");
}

function escapeHtml(value) {
  const element = document.createElement("span");
  element.textContent = value ?? "";
  return element.innerHTML;
}

function initials(name) {
  return name.split(/\s+/).map((part) => part[0]).join("").slice(0, 2).toUpperCase();
}

function roundTypeLabel(roundType) {
  return roundType === "everyone" ? "Pass the mic" : "Classic";
}

function render(room) {
  clearTimeout(render.timer);
  const key = `${room.round_index}:${room.phase.phase}`;
  if (key !== state.phaseKey) $("#trackResults").innerHTML = "";
  state.phaseKey = key;
  state.room = room;
  state.role = room.role;
  state.playerId = room.player_id;
  $("#roomCodeLabel").textContent = room.code;
  $("#playerCount").textContent = room.players.length;
  $("#playerList").innerHTML = room.players.map((player) => `
    <li class="${player.correct ? "correct" : ""}">
      <span class="player-avatar">${escapeHtml(initials(player.name))}</span>
      <span>${escapeHtml(player.name)}</span>
      ${player.host ? '<span class="host-tag">HOST</span>' : ""}
      <span class="player-score">${player.score}</span>
    </li>
  `).join("");

  $("#pickPanel").classList.add("hidden");
  $("#guessForm").classList.add("hidden");
  $("#hostAction").classList.add("hidden");
  $("#recordWrap").classList.remove("hidden");
  $("#lobbySettings").classList.add("hidden");
  $(".stage-copy").classList.remove("reveal");
  $("#recordWrap").classList.remove("playing");
  $("#roundKicker").textContent = "NOW PLAYING";
  $("#lobbyRoundType").value = room.round_type;

  const phase = room.phase;
  if (phase.phase === "lobby") {
    $("#roundTitle").textContent = "Lobby";
    $("#stageTitle").textContent = "Waiting for the host";
    $("#stageText").textContent = `${roundTypeLabel(room.round_type)} · ${room.round_count} rounds · ${room.round_seconds} seconds`;
    if (room.role === "host") $("#lobbySettings").classList.remove("hidden");
    if (room.role === "host") {
      $("#hostAction").textContent = "Start game";
      $("#hostAction").classList.remove("hidden");
      $("#hostAction").onclick = () => invoke("start_game").catch((error) => toast(String(error)));
    }
  } else if (phase.phase === "choosing") {
    const chooser = room.players.find((player) => player.id === phase.chooser_id);
    $("#roundTitle").textContent = `Round ${room.round_index + 1} of ${room.round_count}`;
    $("#stageTitle").textContent = `${chooser?.name || "Player"} is choosing`;
    $("#stageText").textContent = "";
    if (phase.chooser_id === room.player_id) openPicker();
  } else if (phase.phase === "collecting") {
    $("#roundTitle").textContent = `Round ${room.round_index + 1} · Pick a song`;
    $("#stageTitle").textContent = "Everyone choose a track";
    const remaining = Math.max(0, Math.ceil((phase.end_at - Date.now()) / 1000));
    $("#stageText").textContent = `${phase.submitted.length} of ${room.players.length} submitted · ${remaining}s`;
    if (!phase.submitted.includes(room.player_id)) openPicker();
  } else if (phase.phase === "active") {
    const remaining = Math.max(0, Math.ceil((phase.end_at - Date.now()) / 1000));
    $("#roundTitle").textContent = room.round_type === "everyone"
      ? `Round ${room.round_index + 1} · Song ${phase.song_index + 1} of ${phase.song_count}`
      : `Round ${room.round_index + 1} of ${room.round_count}`;
    $("#stageTitle").textContent = remaining > 0 ? `${remaining}s · Guess the song` : "Guess the song";
    $("#stageText").textContent = "The faster the guess, the more points";
    $("#recordWrap").classList.add("playing");
    playTrack(phase.track.audio_url);
    if (phase.owner_id !== room.player_id) $("#guessForm").classList.remove("hidden");
    if (room.role === "host") {
      $("#hostAction").textContent = "Reveal song";
      $("#hostAction").classList.remove("hidden");
      $("#hostAction").onclick = revealCurrent;
    }
  } else if (phase.phase === "reveal") {
    $("#roundTitle").textContent = "Round complete";
    $("#recordWrap").classList.add("hidden");
    $(".stage-copy").classList.remove("reveal");
    $("#stageTitle").textContent = phase.track.title;
    $("#stageText").textContent = `by ${phase.track.artist}`;
    const revealCopy = $(".stage-copy");
    revealCopy.classList.add("reveal");
    revealCopy.style.backgroundImage = phase.track.cover_url ? `url("${phase.track.cover_url}")` : "";
    stopTrack();
    if (room.role === "host") {
      const isEveryone = room.round_type === "everyone";
      const isFinalSong = isEveryone && phase.song_index + 1 >= phase.song_count;
      const isLastClassic = !isEveryone && room.round_index + 1 >= room.round_count;
      $("#hostAction").textContent = isEveryone
        ? (isFinalSong ? "Finish round" : "Next song")
        : (isLastClassic ? "Show final scores" : "Next round");
      $("#hostAction").classList.remove("hidden");
      $("#hostAction").onclick = () => invoke("next_phase").catch((error) => toast(String(error)));
    }
  } else if (phase.phase === "gameover") {
    const winner = [...room.players].sort((a, b) => b.score - a.score)[0];
    $("#roundTitle").textContent = "Final scores";
    $("#recordWrap").classList.remove("hidden");
    $("#stageTitle").textContent = winner ? `${winner.name} wins!` : "Game complete";
    $("#stageText").textContent = `${roundTypeLabel(room.round_type)} · ${room.players.map((player) => `${player.name} · ${player.score}`).join("   ")}`;
    if (room.role === "host") $("#lobbySettings").classList.remove("hidden");
    if (room.role === "host") {
      $("#hostAction").textContent = "Play again";
      $("#hostAction").classList.remove("hidden");
      $("#hostAction").onclick = () => invoke("start_game").catch((error) => toast(String(error)));
    }
  }

  $("#guessHistory").innerHTML = room.guesses.slice(0, 8).map((guess) => `
    <span class="guess-pill ${guess.correct ? "correct" : ""}">
      <strong>${escapeHtml(guess.player_name)}</strong>${escapeHtml(guess.text)}
    </span>
  `).join("");

  if (room.phase.phase === "active" || room.phase.phase === "collecting") {
    render.setTimeout;
  }
}

async function revealCurrent() {
  try {
    await invoke("reveal_round");
  } catch (error) {
    toast(String(error));
  }
}

function openPicker() {
  $("#recordWrap").classList.add("hidden");
  $("#pickPanel").classList.remove("hidden");
  $("#trackResults").innerHTML = "";
}

async function searchTracks() {
  const query = $("#trackSearch").value.trim();
  if (!query) return;
  $("#trackResults").innerHTML = '<p style="color:#a7abb5">Searching...</p>';
  try {
    const tracks = await invoke("search_tracks", { query });
    state.searchResults = tracks;
    $("#trackResults").innerHTML = tracks.map((track, index) => `
      <button class="track-result" data-track-index="${index}">
        ${track.cover_url ? `<img src="${escapeHtml(track.cover_url)}" alt="" />` : '<span></span>'}
        <span><strong>${escapeHtml(track.title)}</strong><small>${escapeHtml(track.artist)}</small></span>
        <span class="pick-chip">Pick</span>
      </button>
    `).join("") || '<p style="color:#a7abb5">No tracks found</p>';
  } catch (error) {
    toast(String(error));
  }
}

async function chooseTrack(index) {
  const track = state.searchResults[index];
  if (!track) return;
  try {
    await invoke("choose_track", { track });
  } catch (error) {
    toast(String(error));
  }
}

function playTrack(url) {
  if (!state.sound || !url) return;
  if (!state.audio) state.audio = new Audio();
  if (state.audio.src !== url) {
    state.audio.src = url;
    state.audio.loop = true;
    state.audio.volume = 0.75;
  }
  state.audio.play().catch(() => toast("Press the sound button to enable audio"));
}

function stopTrack() {
  if (!state.audio) return;
  state.audio.pause();
  state.audio.currentTime = 0;
}

$("#createRoomButton").addEventListener("click", async () => {
  try {
    const room = await invoke("create_room", {
      name: $("#hostName").value,
      rounds: Number($("#roundCount").value),
      seconds: Number($("#roundSeconds").value),
    });
    showGame();
    render(room);
  } catch (error) {
    toast(String(error));
  }
});

$("#joinRoomButton").addEventListener("click", async () => {
  try {
    const room = await invoke("join_room", {
      name: $("#guestName").value,
      code: $("#roomCode").value,
    });
    showGame();
    render(room);
  } catch (error) {
    toast(String(error));
  }
});

$("#leaveButton").addEventListener("click", async () => {
  state.room = null;
  state.phaseKey = null;
  clearTimeout(render.timer);

  stopTrack();
  await invoke("leave_room").catch(() => {});
  $("#gameView").classList.add("hidden");
  $("#homeView").classList.remove("hidden");
});

$("#copyCode").addEventListener("click", async () => {
  await navigator.clipboard.writeText(state.room?.code || "");
  toast("Room code copied");
});

$("#soundButton").addEventListener("click", () => {
  state.sound = !state.sound;
  $("#soundButton").classList.toggle("muted", !state.sound);
  if (!state.sound) stopTrack();
  toast(state.sound ? "Sound on" : "Sound off");
});

$("#lobbyRoundType").addEventListener("change", async () => {
  try {
    await invoke("set_round_type", { roundType: $("#lobbyRoundType").value });
  } catch (error) {
    toast(String(error));
  }
});

$("#trackSearchButton").addEventListener("click", searchTracks);
$("#trackSearch").addEventListener("keydown", (event) => {
  if (event.key === "Enter") {
    event.preventDefault();
    searchTracks();
  }
});
$("#trackResults").addEventListener("click", (event) => {
  const button = event.target.closest("[data-track-index]");
  if (button) chooseTrack(Number(button.dataset.trackIndex));
});

$("#guessForm").addEventListener("submit", async (event) => {
  event.preventDefault();
  const guess = $("#guessInput").value.trim();
  if (!guess) return;
  $("#guessInput").value = "";
  try {
    await invoke("submit_guess", { guess });
  } catch (error) {
    toast(String(error));
  }
});

listen("room-state", ({ payload }) => {
  if (!payload.code) return;
  showGame();
  render(payload);
}).catch((error) => toast(`Listener failed: ${error}`));