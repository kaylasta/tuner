// Click a song -> hear the clip -> confirm or go back.
(() => {
  const { invoke } = window.__TAURI__.core;
  let close = null;

  window.previewThenChoose = (track) => {
    close?.();
    const dialog = document.createElement("dialog");
    dialog.style.cssText = "padding:24px;border-radius:12px;border:0;text-align:center;max-width:360px";

    const add = (tag, text) => {
      const el = dialog.appendChild(document.createElement(tag));
      if (text) el.textContent = text;
      return el;
    };
    if (track.cover_url) add("img").src = track.cover_url;
    add("h3", track.title);
    add("p", track.artist);
    const audio = add("audio");
    audio.controls = true;
    audio.src = track.audio_url;
    audio.style.width = "100%";
    const back = add("button", "Back");
    const confirm = add("button", "Confirm song");
    back.style.cssText = confirm.style.cssText = "margin:12px 6px 0;padding:8px 16px";

    close = () => {
      audio.pause();
      dialog.remove();
      close = null;
    };
    back.onclick = () => close();
    dialog.oncancel = () => close();
    confirm.onclick = async () => {
      confirm.disabled = true;
      try {
        await invoke("choose_track", { track });
        close?.();
      } catch (error) {
        confirm.disabled = false;
        confirm.textContent = `Failed, retry (${error})`;
      }
    };

    document.body.appendChild(dialog);
    dialog.showModal();
    audio.play().catch(() => {}); // the play button still works if autoplay is blocked
  };

  // Don't leave a preview open (or playing) once song picking is over.
  window.__TAURI__.event.listen("room-state", ({ payload }) => {
    if (!["choosing", "collecting"].includes(payload.phase.phase)) close?.();
  });
})();