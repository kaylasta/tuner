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
  phaseKey: null,
  preview: null,
  clock: 0,
  myPicks: {},
  lastClose: 0,
  wasCorrect: false,
  beeped: null,
  volume: Number(localStorage.getItem("volume") ?? 75) / 100,
};

// Extra styles and controls are added here, so index.html needs no edits.
document.head.insertAdjacentHTML("beforeend", '<link rel="stylesheet" href="./extras.css" />');
$("#soundButton").insertAdjacentHTML("beforebegin",
  `<input id="volume" type="range" min="0" max="100" value="${state.volume * 100}" aria-label="Volume" />`);
$("#volume").addEventListener("input", (event) => {
  state.volume = event.target.value / 100;
  localStorage.setItem("volume", event.target.value);
  state.sound = true;
  applySound();
});

// Saved profile pictures, newest first.
function stored(key, fallback) {
  try { return JSON.parse(localStorage.getItem(key)) ?? fallback; } catch { return fallback; }
}
let avatars = stored("avatars", []);
let avatar = stored("avatar", null);

function saveAvatars() {
  try {
    localStorage.setItem("avatars", JSON.stringify(avatars));
    localStorage.setItem("avatar", JSON.stringify(avatar));
  } catch (error) {
    console.error(error);
  }
}

function drawPickers() {
  document.querySelectorAll(".avatar-picker").forEach((picker) => {
    picker.innerHTML = `
      <button type="button" data-avatar="-1" class="${avatar ? "" : "selected"}" title="No picture">—</button>
      ${avatars.map((src, i) => `<button type="button" data-avatar="${i}" class="${src === avatar ? "selected" : ""}"><img src="${escapeHtml(src)}" alt="Saved picture ${i + 1}" /></button>`).join("")}
      <label title="Add a photo">+<input type="file" accept="image/*" hidden /></label>`;
  });
}

// Crop to a square and shrink, so it is quick to send to other players.
async function addAvatar(file) {
  try {
    const image = await createImageBitmap(file);
    const size = Math.min(image.width, image.height);
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 96;
    canvas.getContext("2d").drawImage(image, (image.width - size) / 2, (image.height - size) / 2, size, size, 0, 0, 96, 96);
    avatar = canvas.toDataURL("image/jpeg", 0.8);
    avatars = [avatar, ...avatars.filter((src) => src !== avatar)].slice(0, 6);
    saveAvatars();
    drawPickers();
  } catch {
    toast("Could not read that image");
  }
}

for (const id of ["#hostName", "#guestName"]) {
  $(id).parentElement.insertAdjacentHTML("afterend", '<div class="avatar-picker"></div>');
}
document.querySelectorAll(".avatar-picker").forEach((picker) => {
  picker.addEventListener("click", (event) => {
    const button = event.target.closest("[data-avatar]");
    if (!button) return;
    avatar = avatars[Number(button.dataset.avatar)] ?? null;
    saveAvatars();
    drawPickers();
  });
  picker.addEventListener("change", (event) => {
    if (event.target.files[0]) addAvatar(event.target.files[0]);
  });
});

function face(player) {
  return player?.avatar
    ? `<img class="face" src="${escapeHtml(player.avatar)}" alt="" />`
    : `<span class="face">${escapeHtml(initials(player?.name ?? "?"))}</span>`;
}

// Short synthesised effects, so there are no sound files to ship.
const effects = {
  correct: [660, 880, 1320],
  close: [440, 466],
  tick: [900],
  reveal: [520, 390],
  win: [523, 659, 784, 1047],
};
let audioContext;
function sfx(name) {
  if (!state.sound || !state.volume || !window.AudioContext) return;
  audioContext ??= new AudioContext();
  audioContext.resume();
  effects[name].forEach((frequency, i) => {
    const start = audioContext.currentTime + i * 0.11;
    const tone = audioContext.createOscillator();
    const gain = audioContext.createGain();
    tone.frequency.value = frequency;
    gain.gain.setValueAtTime(state.volume * 0.25, start);
    gain.gain.exponentialRampToValueAtTime(0.001, start + 0.16);
    tone.connect(gain).connect(audioContext.destination);
    tone.start(start);
    tone.stop(start + 0.17);
  });
}

// Career history, kept on this computer.
const emptyCareer = { games: 0, wins: 0, correct: 0, points: 0, awards: 0, fastest: null, matches: [], lastMatch: null };
const getCareer = () => ({ ...emptyCareer, ...stored("career", {}) });

function awards(players) {
  const list = [];
  const give = (title, value, format, lowest = false) => {
    const values = players.map(value).filter((v) => v != null && (lowest || v > 0));
    if (!values.length) return;
    const best = (lowest ? Math.min : Math.max)(...values);
    list.push({ title, detail: format(best), winners: players.filter((p) => value(p) === best) });
  };
  give("Fastest ears", (p) => p.stats.fastest_ms, (v) => `${(v / 1000).toFixed(1)}s guess`, true);
  give("Music brain", (p) => p.stats.correct, (v) => `${v} correct`);
  give("Crowd pleaser", (p) => p.stats.crowd, (v) => `${v} guesses on their songs`);
  give("Nearly had it", (p) => p.stats.close, (v) => `${v} near misses`);
  return list;
}

function recordMatch(room) {
  const career = getCareer();
  const me = room.players.find((p) => p.id === room.player_id);
  if (!me || !room.match_id || career.lastMatch === room.match_id) return;
  const place = 1 + room.players.filter((p) => p.score > me.score).length;
  const won = place === 1 && me.score > 0 && room.players.length > 1;
  const mine = awards(room.players).filter((a) => a.winners.includes(me)).length;
  career.lastMatch = room.match_id;
  career.games += 1;
  career.wins += won ? 1 : 0;
  career.correct += me.stats.correct;
  career.points += me.score;
  career.awards += mine;
  if (me.stats.fastest_ms != null) career.fastest = Math.min(career.fastest ?? Infinity, me.stats.fastest_ms);
  career.matches = [{ date: room.match_id, mode: room.round_type, place, players: room.players.length, score: me.score, correct: me.stats.correct }, ...career.matches].slice(0, 20);
  try {
    localStorage.setItem("career", JSON.stringify(career));
  } catch (error) {
    console.error(error);
  }
}

// Replaces the saved career. Only numbers and known text are accepted from the file.
function importCareer(text) {
  const data = JSON.parse(text, (key, v) =>
    typeof v !== "string" || /^(classic|everyone)$/.test(v) || /^data:image\/jpeg;base64,[A-Za-z0-9+/=]+$/.test(v) ? v : 0);
  if (!Array.isArray(data.career?.matches) || !Array.isArray(data.avatars)) throw new Error("bad file");
  avatars = data.avatars.filter((a) => typeof a === "string").slice(0, 6);
  avatar = typeof data.avatar === "string" ? data.avatar : null;
  localStorage.setItem("career", JSON.stringify(data.career));
  saveAvatars();
  drawPickers();
}

function showCareer() {
  const c = getCareer();
  const stats = [["Games", c.games], ["Wins", c.wins], ["Correct guesses", c.correct], ["Total points", c.points],
    ["Awards", c.awards], ["Fastest guess", c.fastest == null ? "—" : `${(c.fastest / 1000).toFixed(1)}s`]];
  const dialog = document.createElement("dialog");
  dialog.className = "preview career";
  dialog.innerHTML = `
    <h3>Your career</h3>
    <dl>${stats.map(([label, value]) => `<div><dt>${label}</dt><dd>${value}</dd></div>`).join("")}</dl>
    <ul class="results">${c.matches.map((m) => `<li><span>${new Date(m.date).toLocaleDateString()} · ${roundTypeLabel(m.mode)}</span><small>#${m.place} of ${m.players} · ${m.correct} correct</small><b>${m.score}</b></li>`).join("") || "<li><span>No finished games yet</span></li>"}</ul>
    <div><button type="button" data-export>Export</button><label class="lobby-button">Import<input type="file" accept=".json" hidden /></label><button type="button" data-close>Close</button></div>`;
  dialog.querySelector("[data-export]").onclick = async () => {
    const data = JSON.stringify({ career: getCareer(), avatars, avatar, volume: state.volume });
    try { toast(`Saved to ${await invoke("export_career", { data })}`); } catch (error) { toast(String(error)); }
  };
  dialog.querySelector("input").onchange = async (event) => {
    try {
      importCareer(await event.target.files[0].text());
      dialog.remove();
      showCareer();
      toast("Career imported");
    } catch {
      toast("That isn't a tuner career file");
    }
  };
  dialog.querySelector("[data-close]").onclick = () => dialog.remove();
  dialog.oncancel = () => dialog.remove();
  document.body.appendChild(dialog);
  dialog.showModal();
}
$(".topbar").insertAdjacentHTML("beforeend", '<button type="button" class="lobby-button" id="careerButton">Career</button>');
$("#careerButton").addEventListener("click", showCareer);

$(".bottom-bar").insertAdjacentHTML("beforeend",
  '<button type="button" class="lobby-button hidden" id="skipButton">Hold to skip song</button><button type="button" class="primary-button host-action hidden" id="readyButton"></button>');
$("#readyButton").onclick = () => {
  const me = state.room.players.find((p) => p.id === state.room.player_id);
  invoke("set_ready", { ready: !me.ready }).catch((error) => toast(String(error)));
};
let holdTimer;
function cancelHold() {
  clearTimeout(holdTimer);
  $("#skipButton").classList.remove("holding");
}
$("#skipButton").addEventListener("pointerdown", (event) => {
  if (event.button !== 0) return;
  cancelHold();
  $("#skipButton").classList.add("holding");
  holdTimer = setTimeout(() => {
    cancelHold();
    invoke("reveal_round").catch((error) => toast(String(error)));
  }, 1200);
});
for (const type of ["pointerup", "pointerleave", "pointercancel"]) $("#skipButton").addEventListener(type, cancelHold);

function applySound() {
  const muted = !state.sound || state.volume === 0;
  $("#soundButton").classList.toggle("muted", muted);
  $("#soundButton").setAttribute("aria-label", muted ? "Unmute" : "Mute");
  for (const audio of [state.audio, state.preview?.audio]) {
    if (audio) {
      audio.volume = state.volume;
      audio.muted = muted;
    }
  }
}
$(".stage-copy").insertAdjacentHTML("beforeend", '<div id="roundResults"></div>');
$(".record").insertAdjacentHTML("afterend", '<div id="coverBox" class="hidden"><img id="cover" alt="" /></div><div id="hint"></div>');
$("#lobbySettings").insertAdjacentHTML("beforeend", `
  <label>Rounds<input id="setRounds" type="number" min="1" max="20" /></label>
  <label>Seconds<input id="setSeconds" type="number" min="10" max="180" /></label>
  <label class="toggle"><input id="setHangman" type="checkbox" /> Hangman hints</label>
  <label class="toggle"><input id="setCover" type="checkbox" /> Blurred cover</label>`);
["#setRounds", "#setSeconds", "#setHangman", "#setCover"].forEach((id) => {
  $(id).addEventListener("change", () => invoke("set_settings", {
    rounds: Number($("#setRounds").value),
    seconds: Number($("#setSeconds").value),
    hangman: $("#setHangman").checked,
    showCover: $("#setCover").checked,
  }).catch((error) => toast(String(error))));
});

async function goHome() {
  state.room = null;
  state.phaseKey = null;
  closePreview();
  stopTrack();
  await invoke("leave_room").catch(() => {});
  $("#gameView").classList.add("hidden");
  $("#homeView").classList.remove("hidden");
}

function ownerLabel(room, ownerId, name) {
  if (ownerId === room.player_id) return "Your song";
  return `${name ?? room.players.find((p) => p.id === ownerId)?.name ?? "A player"}'s song`;
}

function resultsTable(room, ownerId) {
  const rows = [...room.players].sort((a, b) => b.gained - a.gained).map((p) => {
    const how = p.id === ownerId ? "picked the song"
      : p.guess_ms == null ? "didn't get it" : `${(p.guess_ms / 1000).toFixed(1)}s`;
    return `<li><span>${face(p)}${escapeHtml(p.name)}</span><small>${how}</small><b>+${p.gained}</b></li>`;
  });
  return `<ul class="results">${rows.join("")}</ul>`;
}

function podium(players) {
  const ranked = [...players].sort((a, b) => b.score - a.score);
  const place = (p) => 1 + ranked.filter((o) => o.score > p.score).length;
  // Shown as 2nd, 1st, 3rd from left to right.
  const steps = [1, 0, 2].filter((i) => ranked[i]).map((i) => `
    <div class="step place-${place(ranked[i])}">
      ${face(ranked[i])}<span>${escapeHtml(ranked[i].name)}</span><small>${ranked[i].score}</small>
      <div>${place(ranked[i])}</div>
    </div>`).join("");
  const rest = ranked.slice(3).map((p) =>
    `<li><span>${place(p)}. ${face(p)}${escapeHtml(p.name)}</span><b>${p.score}</b></li>`).join("");
  return `<div class="podium">${steps}</div><ul class="results">${rest}</ul>`;
}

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
  return String(value ?? "").replace(/[&<>"']/g, (ch) => `&#${ch.charCodeAt(0)};`);
}

function initials(name) {
  return name.split(/\s+/).map((part) => part[0]).join("").slice(0, 2).toUpperCase();
}

function roundTypeLabel(roundType) {
  return roundType === "everyone" ? "Pass the mic" : "Classic";
}

// Updates only the countdown, so typing and search results are left alone.
function tick() {
  const room = state.room;
  if (!room) return;
  const phase = room.phase;
  const remaining = Math.max(0, Math.ceil((phase.end_at - Date.now() - state.clock) / 1000));
  const beep = `${state.phaseKey}:${remaining}`;
  if (["active", "choosing", "collecting"].includes(phase.phase) && remaining >= 1 && remaining <= 5 && state.beeped !== beep) {
    state.beeped = beep;
    sfx("tick");
  }
  if (phase.phase === "choosing") {
    $("#stageText").textContent = `${remaining}s to pick`;
    $("#selectionCount").textContent = `${remaining}s left`;
    return;
  }
  if (phase.phase === "active") {
    // Never fully sharp during the round: covers often show the title.
    const left = Math.min(1, Math.max(0, (phase.end_at - Date.now() - state.clock) / phase.duration));
    $("#cover").style.filter = `blur(${4 + 24 * left}px)`;
  }
  if (phase.phase === "collecting") {
    $("#stageText").textContent = `${phase.submitted.length} of ${room.players.length} submitted · ${remaining}s`;
    $("#selectionCount").textContent = `${remaining}s left`;
  } else if (phase.phase === "active") {
    $("#stageTitle").textContent = remaining > 0 ? `${remaining}s · Guess the song` : "Time's up";
  }
}
setInterval(tick, 250);

function hostButton(label, command) {
  const button = $("#hostAction");
  button.textContent = label;
  button.classList.remove("hidden");
  button.disabled = command === "start_game" && state.room.players.some((p) => !p.host && !p.ready);
  button.title = button.disabled ? "Waiting for everyone to ready up" : "";
  button.onclick = () => invoke(command).catch((error) => toast(String(error)));
}

function render(room) {
  const phase = room.phase;
  const previous = state.room?.phase.phase;
  if (previous && previous !== phase.phase) {
    if (phase.phase === "reveal") sfx("reveal");
    if (phase.phase === "gameover") sfx("win");
  }
  const key = `${room.code}:${room.round_index}:${phase.phase}:${phase.song_index ?? ""}`;
  if (key !== state.phaseKey) {
    // A new step: clear the previous search and guess.
    $("#trackResults").innerHTML = "";
    $("#trackSearch").value = "";
    $("#guessInput").value = "";
    $("#selectionCount").textContent = "";
    closePreview();
    cancelHold();
  }
  state.phaseKey = key;
  state.room = room;
  state.clock = room.now - Date.now();
  state.role = room.role;
  state.playerId = room.player_id;
  const isHost = room.role === "host";
  const me = room.players.find((p) => p.id === room.player_id);
  if ((me?.stats.close ?? 0) > state.lastClose) {
    toast("So close!");
    sfx("close");
  }
  state.lastClose = me?.stats.close ?? 0;
  if (me?.correct && !state.wasCorrect && phase.phase === "active") sfx("correct");
  state.wasCorrect = Boolean(me?.correct);

  $("#roomCodeLabel").textContent = room.code;
  $("#playerCount").textContent = room.players.length;
  $("#playerList").innerHTML = room.players.map((player) => `
    <li class="${player.correct ? "correct" : ""}">
      <span class="player-avatar">${face(player)}</span>
      <span>${escapeHtml(player.name)}</span>
      ${player.host ? '<span class="host-tag">HOST</span>' : player.ready && ["lobby", "gameover"].includes(phase.phase) ? '<span class="host-tag ready">READY</span>' : ""}
      <span class="player-score">${player.score}</span>
      ${isHost && !player.host ? `<button type="button" class="make-host" data-host="${escapeHtml(player.id)}">Make host</button>` : ""}
    </li>
  `).join("");

  $("#pickPanel").classList.add("hidden");
  $("#guessForm").classList.add("hidden");
  $("#hostAction").classList.add("hidden");
  $("#lobbySettings").classList.add("hidden");
  $("#skipButton").classList.toggle("hidden", !(isHost && phase.phase === "active"));
  const canReady = !isHost && ["lobby", "gameover"].includes(phase.phase);
  $("#readyButton").classList.toggle("hidden", !canReady);
  $("#readyButton").textContent = me?.ready ? "Ready ✓ (click to undo)" : "Ready up";
  $("#recordWrap").classList.remove("hidden", "playing");
  $(".record").classList.remove("hidden");
  $(".stage-copy").classList.remove("reveal");
  $(".stage-copy").style.backgroundImage = "";
  $("#roundKicker").textContent = "NOW PLAYING";
  $("#roundResults").innerHTML = "";
  $("#coverBox").classList.add("hidden");
  $("#hint").textContent = "";
  $("#setRounds").value = room.round_count;
  $("#setSeconds").value = room.round_seconds;
  $("#setHangman").checked = room.hangman;
  $("#setCover").checked = room.show_cover;
  $(".stage-copy").classList.remove("final");
  $("#lobbyRoundType").value = room.round_type;
  if (phase.phase !== "active") stopTrack();

  if (phase.phase === "lobby") {
    $("#roundTitle").textContent = "Lobby";
    $("#stageTitle").textContent = "Waiting for the host";
    $("#stageText").textContent = `${roundTypeLabel(room.round_type)} · ${room.round_count} rounds · ${room.round_seconds} seconds`;
    if (isHost) {
      $("#lobbySettings").classList.remove("hidden");
      hostButton("Start game", "start_game");
    }
  } else if (phase.phase === "choosing") {
    const chooser = room.players.find((player) => player.id === phase.chooser_id);
    $("#roundTitle").textContent = `Round ${room.round_index + 1} of ${room.round_count}`;
    $("#stageTitle").textContent = `${chooser?.name || "Player"} is choosing`;
    $("#stageText").textContent = "";
    if (phase.chooser_id === room.player_id) openPicker();
  } else if (phase.phase === "collecting") {
    $("#roundTitle").textContent = `Round ${room.round_index + 1} · Pick a song`;
    if (phase.submitted.includes(room.player_id)) {
      closePreview();
      $("#stageTitle").textContent = "Waiting for the other players";
    } else {
      $("#stageTitle").textContent = "Everyone choose a track";
      openPicker();
    }
  } else if (phase.phase === "active") {
    $("#roundTitle").textContent = room.round_type === "everyone"
      ? `Round ${room.round_index + 1} · Song ${phase.song_index + 1} of ${phase.song_count}`
      : `Round ${room.round_index + 1} of ${room.round_count}`;
    const isOwner = phase.owner_id === room.player_id;
    $("#stageText").textContent = `${ownerLabel(room, phase.owner_id)} · ${isOwner ? "others are guessing" : "faster guesses score more"}`;
    $("#recordWrap").classList.add("playing");
    playTrack(phase.track.audio_url, phase.track.start);
    $("#hint").textContent = room.hint ?? "";
    if (isOwner && state.myPicks[phase.track.audio_url]) {
      $("#stageText").textContent += ` · ${state.myPicks[phase.track.audio_url]}`;
    }
    if (room.show_cover && phase.track.cover_url) {
      const url = phase.track.cover_url.replace("100x100", "600x600");
      if ($("#cover").getAttribute("src") !== url) $("#cover").src = url;
      $("#coverBox").classList.remove("hidden");
      $(".record").classList.add("hidden");
    }
    if (!isOwner) $("#guessForm").classList.remove("hidden");
  } else if (phase.phase === "reveal") {
    $("#roundTitle").textContent = "Round complete";
    $(".record").classList.add("hidden");
    $("#stageTitle").textContent = phase.track.title;
    $("#stageText").textContent = `by ${phase.track.artist} · ${ownerLabel(room, phase.owner_id, phase.owner_name)}`;
    $("#roundResults").innerHTML = resultsTable(room, phase.owner_id);
    const copy = $(".stage-copy");
    copy.classList.add("reveal");
    if (phase.track.cover_url) {
      const cover = phase.track.cover_url.replace("100x100", "600x600");
      copy.style.backgroundImage = `linear-gradient(rgba(0,0,0,0.55) 0%, rgba(0,0,0,0.92) 65%), url("${cover}")`;
    }
    if (isHost) {
      const everyone = room.round_type === "everyone";
      const lastSong = phase.song_index + 1 >= phase.song_count;
      const lastRound = room.round_index + 1 >= room.round_count;
      const label = everyone && !lastSong ? "Next song" : lastRound ? "Show final scores" : "Next round";
      hostButton(label, "next_phase");
    }
  } else if (phase.phase === "gameover") {
    const ranked = [...room.players].sort((a, b) => b.score - a.score);
    const winners = ranked.filter((player) => player.score === ranked[0].score);
    $("#roundTitle").textContent = "Final scores";
    $("#stageTitle").textContent = winners.length > 1 ? "It's a tie!" : `${ranked[0].name} wins!`;
    $("#stageText").textContent = "";
    $(".record").classList.add("hidden");
    $(".stage-copy").classList.add("final");
    $("#roundResults").innerHTML = podium(room.players) + `<ul class="results">${awards(room.players).map((a) =>
      `<li><span>${a.title}</span><small>${escapeHtml(a.winners.map((p) => p.name).join(", "))}</small><b>${a.detail}</b></li>`).join("")}</ul>`;
    recordMatch(room);
    if (isHost) {
      $("#lobbySettings").classList.remove("hidden");
      hostButton("Play again", "start_game");
      const back = document.createElement("button");
      back.className = "lobby-button";
      back.textContent = "Back to lobby";
      back.onclick = () => invoke("back_to_lobby").catch((error) => toast(String(error)));
      $("#roundResults").appendChild(back);
    }
  }

  $("#guessHistory").innerHTML = room.guesses.slice(0, 8).map((guess) => `
    <span class="guess-pill ${guess.correct ? "correct" : ""}">
      ${face(room.players.find((p) => p.name === guess.player_name) ?? { name: guess.player_name })}<strong>${escapeHtml(guess.player_name)}</strong>${escapeHtml(guess.text)}
    </span>
  `).join("");

  tick();
}

function openPicker() {
  $("#recordWrap").classList.add("hidden");
  $("#pickPanel").classList.remove("hidden");
}

async function searchTracks() {
  const query = $("#trackSearch").value.trim();
  if (!query) return;
  const key = state.phaseKey;
  $("#trackResults").innerHTML = '<p style="color:#a7abb5">Searching...</p>';
  try {
    const tracks = await invoke("search_tracks", { query });
    if (key !== state.phaseKey) return;
    state.searchResults = tracks;
    $("#trackResults").innerHTML = tracks.map((track, index) => `
      <button class="track-result" data-track-index="${index}">
        ${track.cover_url ? `<img src="${escapeHtml(track.cover_url)}" alt="" loading="lazy" />` : '<span></span>'}
        <span><strong>${escapeHtml(track.title)}</strong><small>${escapeHtml(track.artist)}</small></span>
        <span class="pick-chip">Preview</span>
      </button>
    `).join("") || '<p style="color:#a7abb5">No tracks found</p>';
  } catch (error) {
    $("#trackResults").innerHTML = "";
    toast(String(error));
  }
}

function closePreview() {
  if (!state.preview) return;
  state.preview.audio.pause();
  state.preview.dialog.remove();
  state.preview = null;
}

// Click a song, hear what will be played, then confirm or go back.
function previewTrack(track) {
  closePreview();
  const dialog = document.createElement("dialog");
  dialog.className = "preview";
  dialog.innerHTML = `
    ${track.cover_url ? `<img src="${escapeHtml(track.cover_url)}" alt="" />` : ""}
    <h3>${escapeHtml(track.title)}</h3>
    <p>${escapeHtml(track.artist)}</p>
    <audio controls></audio>
    <label>Start song at <output>0s</output><input type="range" min="0" max="25" value="0" /></label>
    <div>
      <button type="button" data-back>Back</button>
      <button type="button" data-confirm>Confirm song</button>
    </div>`;
  const audio = dialog.querySelector("audio");
  audio.src = track.audio_url;
  const slider = dialog.querySelector("input[type=range]");
  slider.oninput = () => {
    dialog.querySelector("output").textContent = `${slider.value}s`;
    audio.currentTime = Number(slider.value);
    audio.play().catch(() => {});
  };
  state.preview = { dialog, audio };
  applySound();

  const confirm = dialog.querySelector("[data-confirm]");
  dialog.querySelector("[data-back]").onclick = closePreview;
  dialog.oncancel = closePreview;
  confirm.onclick = async () => {
    confirm.disabled = true;
    audio.pause();
    try {
      state.myPicks[track.audio_url] = track.title;
      await invoke("choose_track", { track: { ...track, start: Number(slider.value) } });
      closePreview();
    } catch (error) {
      confirm.disabled = false;
      toast(String(error));
    }
  };

  document.body.appendChild(dialog);
  dialog.showModal();
  audio.play().catch(() => {});
}

function playTrack(url, start = 0) {
  if (!state.sound || !url) return;
  if (!state.audio) state.audio = new Audio();
  if (state.audio.src !== url) {
    state.audio.src = url;
    state.audio.currentTime = start;
  }
  const audio = state.audio;
  audio.onended = () => { audio.currentTime = start; audio.play().catch(() => {}); };
  if (audio.paused && audio.currentTime < start) audio.currentTime = start;
  applySound();
  if (state.audio.paused) {
    state.audio.play().catch(() => toast("Press the sound button to enable audio"));
  }
}

function stopTrack() {
  if (!state.audio) return;
  state.audio.pause();
  state.audio.currentTime = 0;
}

async function enterRoom(command, args, button, busyText) {
  const buttons = [$("#createRoomButton"), $("#joinRoomButton")];
  const label = button.innerHTML;
  buttons.forEach((b) => { b.disabled = true; });
  button.innerHTML = `${busyText} <i class="spinner"></i>`;
  try {
    const room = await invoke(command, args);
    showGame();
    // A newer update may already have arrived through the listener.
    if (state.room?.code !== room.code || state.room.revision <= room.revision) render(room);
  } catch (error) {
    toast(String(error));
  } finally {
    button.innerHTML = label;
    buttons.forEach((b) => { b.disabled = false; });
  }
}

$("#createRoomButton").addEventListener("click", () => enterRoom("create_room", {
  name: $("#hostName").value,
  avatar,
  rounds: Number($("#roundCount").value),
  seconds: Number($("#roundSeconds").value),
}, $("#createRoomButton"), "Creating room…"));

$("#joinRoomButton").addEventListener("click", () => enterRoom("join_room", {
  name: $("#guestName").value,
  avatar,
  code: $("#roomCode").value,
}, $("#joinRoomButton"), "Joining…"));

function popup(html) {
  const dialog = document.createElement("dialog");
  dialog.className = "preview";
  dialog.innerHTML = html;
  dialog.oncancel = () => dialog.remove();
  document.body.appendChild(dialog);
  dialog.showModal();
  return dialog;
}

$("#leaveButton").addEventListener("click", () => {
  const dialog = popup("<h3>Leave this room?</h3><div><button data-stay>Stay</button><button data-confirm>Leave room</button></div>");
  dialog.querySelector("[data-stay]").onclick = () => dialog.remove();
  dialog.querySelector("[data-confirm]").onclick = () => { dialog.remove(); goHome(); };
});

// Clicking outside a pop-up closes it.
document.addEventListener("click", (event) => {
  const box = event.target;
  if (!box.matches?.("dialog.preview")) return;
  const r = box.getBoundingClientRect();
  if (event.clientX < r.left || event.clientX > r.right || event.clientY < r.top || event.clientY > r.bottom) {
    box.dispatchEvent(new Event("cancel"));
  }
});

$("#copyCode").addEventListener("click", async () => {
  await navigator.clipboard.writeText(state.room?.code || "");
  toast("Room code copied");
});

$("#soundButton").addEventListener("click", () => {
  const muted = !state.sound || state.volume === 0;
  state.sound = muted;
  if (muted && state.volume === 0) {
    state.volume = 0.75;
    $("#volume").value = 75;
  }
  applySound();
  if (state.sound && state.room?.phase.phase === "active") playTrack(state.room.phase.track.audio_url, state.room.phase.track.start);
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
  const track = button && state.searchResults[Number(button.dataset.trackIndex)];
  if (track) previewTrack(track);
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

let migrating = false;
async function changeHost(command, args) {
  if (migrating) return;
  migrating = true;
  toast("Changing host…");
  try {
    const room = await invoke(command, args);
    if (state.room && state.room.revision <= room.revision) render(room);
  } catch (error) {
    if (state.room) {
      toast(String(error));
      // A rejected transfer leaves us hosting, so stay in the room.
      if (command === "migrate_host" || String(error).includes("reconnect")) goHome();
    }
  } finally {
    migrating = false;
  }
}

$("#playerList").addEventListener("click", (event) => {
  const button = event.target.closest("[data-host]");
  if (!button) return;
  const playerId = button.dataset.host;
  const name = state.room.players.find((p) => p.id === playerId)?.name;
  const dialog = popup(`<h3>Make ${escapeHtml(name)} the host?</h3><p>A round in progress will restart.</p><div><button data-stay>Cancel</button><button data-confirm>Make host</button></div>`);
  dialog.querySelector("[data-stay]").onclick = () => dialog.remove();
  dialog.querySelector("[data-confirm]").onclick = () => { dialog.remove(); changeHost("transfer_host", { playerId }); };
});

listen("room-state", ({ payload }) => {
  if (!payload.code) return;
  if (payload.phase.phase === "closed") {
    stopTrack();
    changeHost("migrate_host");
    return;
  }
  showGame();
  render(payload);
}).catch((error) => toast(`Listener failed: ${error}`));

drawPickers();
applySound();

// Hover hints
const HINTS = [
  ["#createRoomButton", "Start a new room and get a code to share"],
  ["#joinRoomButton", "Join a friend's room using their code"],
  ["label:has(#roomCode)", "The 6-character code from the host"],
  ["label:has(#roundCount), label:has(#setRounds)", "How many rounds to play (1 to 20)"],
  ["label:has(#roundSeconds), label:has(#setSeconds)", "Time to guess each song (10 to 180 seconds)"],
  ["label:has(#lobbyRoundType)", "Classic: one player picks each round. Pass the mic: everyone picks"],
  ["label:has(#setHangman)", "Reveal some letters of the title as time passes"],
  ["label:has(#setCover)", "Show a blurred album cover that slowly sharpens"],
  [".avatar-picker [data-avatar]", "Use this picture"],
  ["#careerButton", "See your stats, and export or import them"],
  ["[data-export]", "Save your career and pictures to your Downloads folder"],
  [".career label.lobby-button", "Load a saved file. This replaces your current career and pictures"],
  ["[data-close]", "Close"],
  ["#leaveButton", "Leave this room"],
  ["#soundButton", "Mute or unmute"],
  ["#volume", "Volume"],
  ["#readyButton", "Tell the host whether you're ready to start"],
  ["#skipButton", "Press and hold to reveal the answer now"],
  [".make-host", "Hand host controls to this player"],
  ["#hostAction", "Continue the game for everyone"],
  ["#trackSearchButton", "Find songs by title or artist"],
  [".track-result", "Listen before you choose"],
  ["label:has(input[type=range])", "Choose where in the preview the song starts"],
  ["[data-back]", "Go back to the search results"],
  ["[data-back] ~ [data-confirm]", "Lock in this song"],
  ["#guessForm button", "Send your guess (or press Enter)"],
];
document.addEventListener("pointerover", (event) => {
  for (const [selector, hint] of HINTS) {
    const element = event.target.closest(selector);
    if (element && !element.title) element.title = hint;
  }
});
