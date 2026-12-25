(() => {
  const tauri = window.__TAURI__;
  const invoke = tauri?.core?.invoke;
  const listen = tauri?.event?.listen;

  const els = {
    projectName: document.getElementById("project-name"),
    actorBadge: document.getElementById("sync-actor-badge"),
    revBadge: document.getElementById("sync-rev-badge"),
    playBadge: document.getElementById("sync-play-badge"),
    timeBadge: document.getElementById("sync-time-badge"),
    urlBadge: document.getElementById("sync-url-badge"),
    previewFrame: document.getElementById("preview-frame"),
    renderError: document.getElementById("render-error-banner"),
    scrubber: document.getElementById("scrubber"),
    markerTrack: document.getElementById("marker-track"),
    btnPrev: document.getElementById("btn-prev-frame"),
    btnPlay: document.getElementById("btn-play-pause"),
    btnNext: document.getElementById("btn-next-frame"),
    playheadReadout: document.getElementById("playhead-readout"),
    frameReadout: document.getElementById("frame-readout"),
    markerCount: document.getElementById("marker-count"),
    markerForm: document.getElementById("marker-form"),
    markerTime: document.getElementById("marker-time"),
    markerColor: document.getElementById("marker-color"),
    markerLabel: document.getElementById("marker-label"),
    markerNote: document.getElementById("marker-note"),
    markerList: document.getElementById("marker-list"),
    canvasDims: document.getElementById("canvas-dims"),
    trackSummary: document.getElementById("track-summary"),
  };

  let currentSnapshot = null;
  let playbackTimer = null;
  let scrubberDragging = false;
  let frameFetchInFlight = false;

  function fmtTime(sec) {
    const s = Math.max(0, Number(sec) || 0);
    const mins = Math.floor(s / 60);
    const rem = (s - mins * 60).toFixed(3).padStart(6, "0");
    return `${String(mins).padStart(2, "0")}:${rem}`;
  }

  async function refreshFrame() {
    if (!invoke || frameFetchInFlight) return;
    frameFetchInFlight = true;
    try {
      const b64 = await invoke("get_preview_frame_png_base64");
      if (b64 && b64.length > 0) {
        els.previewFrame.src = `data:image/png;base64,${b64}`;
      }
    } catch (err) {
      console.error("Failed to fetch preview frame:", err);
    } finally {
      frameFetchInFlight = false;
    }
  }

  function syncPlaybackLoop(snapshot) {
    const playing = Boolean(snapshot?.preview_state?.is_playing);
    if (playing && !playbackTimer) {
      const fps = Math.max(1, Number(snapshot?.preview_state?.fps) || 30);
      const intervalMs = Math.max(33, Math.round(1000 / Math.min(fps, 30)));
      playbackTimer = setInterval(async () => {
        if (!currentSnapshot || !currentSnapshot.preview_state.is_playing) return;
        const maxFrame = Math.max(0, (currentSnapshot.total_frames || 1) - 1);
        const cur = currentSnapshot.preview_state.playhead_frame || 0;
        const next = cur >= maxFrame ? 0 : cur + 1;
        try {
          const updated = await invoke("seek_frame", { frame: next });
          renderSnapshot(updated, false);
          await refreshFrame();
        } catch (err) {
          console.error("Playback tick error:", err);
        }
      }, intervalMs);
    } else if (!playing && playbackTimer) {
      clearInterval(playbackTimer);
      playbackTimer = null;
    }
  }

  function renderMarkers(snapshot) {
    const markers = snapshot.project?.markers || [];
    const totalDur = Math.max(0.001, Number(snapshot.inspection?.total_duration_sec) || 1);
    els.markerCount.textContent = String(markers.length);
    els.markerList.innerHTML = "";
    els.markerTrack.innerHTML = "";

    for (const m of markers) {
      const pct = Math.max(0, Math.min(100, (m.time_sec / totalDur) * 100));
      const tick = document.createElement("div");
      tick.className = "marker-tick";
      tick.style.left = `${pct}%`;
      tick.style.background = m.color || "#f59e0b";
      els.markerTrack.appendChild(tick);

      const li = document.createElement("li");
      li.className = "marker-item";
      li.style.borderLeftColor = m.color || "#f59e0b";
      li.addEventListener("click", async (ev) => {
        if (ev.target.closest("button")) return;
        const updated = await invoke("seek_time", { timeSec: m.time_sec });
        renderSnapshot(updated, true);
      });

      const top = document.createElement("div");
      top.className = "marker-top";

      const meta = document.createElement("div");
      meta.className = "marker-meta";

      const authorSpan = document.createElement("span");
      const isHuman = m.author === "human";
      authorSpan.className = `marker-author ${isHuman ? "author-human" : "author-ai"}`;
      authorSpan.textContent = m.author || "ai";

      const timeSpan = document.createElement("span");
      timeSpan.className = "mono muted";
      timeSpan.textContent = `${m.time_sec.toFixed(2)}s`;

      meta.appendChild(authorSpan);
      meta.appendChild(timeSpan);

      const removeBtn = document.createElement("button");
      removeBtn.className = "btn-danger-sm";
      removeBtn.textContent = "✕";
      removeBtn.title = "Remove marker";
      removeBtn.addEventListener("click", async () => {
        const updated = await invoke("remove_marker", { id: m.id });
        renderSnapshot(updated, true);
      });

      top.appendChild(meta);
      top.appendChild(removeBtn);

      const labelDiv = document.createElement("div");
      labelDiv.className = "marker-label";
      labelDiv.textContent = m.label;

      li.appendChild(top);
      li.appendChild(labelDiv);

      if (m.note) {
        const noteDiv = document.createElement("div");
        noteDiv.className = "marker-note";
        noteDiv.textContent = m.note;
        li.appendChild(noteDiv);
      }

      els.markerList.appendChild(li);
    }
  }

  function renderTrackSummary(snapshot) {
    const ins = snapshot.inspection;
    if (!ins) return;
    els.canvasDims.textContent = `${ins.width}×${ins.height} @ ${ins.fps}fps`;
    const stats = [
      ["Video Clips", ins.video_clip_count],
      ["Overlays", ins.overlay_count || 0],
      ["Transitions", ins.transition_count || 0],
      ["Vector UI", ins.vector_overlay_count || 0],
      ["Effects", ins.effect_count || 0],
      ["Subtitles", ins.subtitle_count || 0],
      ["SFX", ins.sfx_count || 0],
      ["BGM / Duck", `${ins.bgm_count || 0}/${ins.ducking_count || 0}`],
    ];
    els.trackSummary.innerHTML = "";
    for (const [label, val] of stats) {
      const card = document.createElement("div");
      card.className = "track-stat";
      card.innerHTML = `<span class="track-stat-label">${label}</span><span class="track-stat-val">${val}</span>`;
      els.trackSummary.appendChild(card);
    }
  }

  function renderSnapshot(snapshot, alsoRefreshFrame) {
    if (!snapshot) return;
    currentSnapshot = snapshot;
    const ps = snapshot.preview_state;
    const ins = snapshot.inspection;

    els.projectName.textContent = ins?.name || "kumocut project";
    const actor = ps.last_updated_by || "cli";
    els.actorBadge.textContent = `actor: ${actor}`;
    els.actorBadge.className = `badge ${actor === "ui" ? "badge-human" : "badge-ai"}`;
    els.revBadge.textContent = `rev ${ps.revision}`;
    els.playBadge.textContent = ps.is_playing ? "PLAYING" : "PAUSED";
    els.playBadge.className = `badge ${ps.is_playing ? "badge-playing" : "badge-paused"}`;
    els.btnPlay.textContent = ps.is_playing ? "Pause" : "Play";
    els.timeBadge.textContent = `${ps.playhead_sec.toFixed(3)}s (f${ps.playhead_frame})`;
    els.urlBadge.textContent = ps.ui_control_url ? `bridge: ${ps.ui_control_url.replace("http://", "")}` : "bridge: -";

    const totalFrames = Math.max(1, snapshot.total_frames || 1);
    els.scrubber.max = String(Math.max(0, totalFrames - 1));
    if (!scrubberDragging) {
      els.scrubber.value = String(Math.min(ps.playhead_frame, totalFrames - 1));
    }

    els.playheadReadout.textContent = `${fmtTime(ps.playhead_sec)} / ${fmtTime(ins?.total_duration_sec || 0)}`;
    els.frameReadout.textContent = `Frame ${ps.playhead_frame} / ${Math.max(0, totalFrames - 1)} @ ${ps.fps}fps`;

    if (!document.activeElement || document.activeElement !== els.markerTime) {
      els.markerTime.value = ps.playhead_sec.toFixed(2);
    }

    if (snapshot.last_render_error) {
      els.renderError.textContent = snapshot.last_render_error;
      els.renderError.classList.remove("hidden");
    } else {
      els.renderError.classList.add("hidden");
    }

    renderMarkers(snapshot);
    renderTrackSummary(snapshot);
    syncPlaybackLoop(snapshot);

    if (alsoRefreshFrame) {
      refreshFrame();
    }
  }

  async function init() {
    if (!invoke) {
      els.projectName.textContent = "Tauri API unavailable";
      return;
    }

    els.scrubber.addEventListener("mousedown", () => { scrubberDragging = true; });
    els.scrubber.addEventListener("mouseup", () => { scrubberDragging = false; });
    els.scrubber.addEventListener("change", async () => {
      scrubberDragging = false;
      const frame = Number(els.scrubber.value) || 0;
      const updated = await invoke("seek_frame", { frame });
      renderSnapshot(updated, true);
    });

    els.btnPrev.addEventListener("click", async () => {
      const cur = currentSnapshot?.preview_state?.playhead_frame || 0;
      const next = Math.max(0, cur - 1);
      const updated = await invoke("seek_frame", { frame: next });
      renderSnapshot(updated, true);
    });

    els.btnNext.addEventListener("click", async () => {
      const cur = currentSnapshot?.preview_state?.playhead_frame || 0;
      const maxFrame = Math.max(0, (currentSnapshot?.total_frames || 1) - 1);
      const next = Math.min(maxFrame, cur + 1);
      const updated = await invoke("seek_frame", { frame: next });
      renderSnapshot(updated, true);
    });

    els.btnPlay.addEventListener("click", async () => {
      const updated = await invoke("toggle_play");
      renderSnapshot(updated, false);
    });

    els.markerForm.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      const timeSec = Number(els.markerTime.value) || 0;
      const label = els.markerLabel.value.trim();
      const color = els.markerColor.value || null;
      const note = els.markerNote.value.trim() || null;
      if (!label) return;
      const updated = await invoke("add_marker", { timeSec, label, color, note });
      els.markerLabel.value = "";
      els.markerNote.value = "";
      renderSnapshot(updated, false);
    });

    if (listen) {
      await listen("preview-updated", (event) => {
        renderSnapshot(event.payload, true);
      });
    }

    const initial = await invoke("get_session_snapshot");
    renderSnapshot(initial, true);
  }

  window.addEventListener("DOMContentLoaded", init);
})();
