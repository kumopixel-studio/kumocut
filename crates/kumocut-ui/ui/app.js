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
    btnUndo: document.getElementById("btn-undo"),
    btnRedo: document.getElementById("btn-redo"),
    btnExport: document.getElementById("btn-export"),
    toast: document.getElementById("toast-banner"),
    dropOverlay: document.getElementById("drop-overlay"),
    dropSubtitle: document.getElementById("drop-subtitle"),
    previewFrame: document.getElementById("preview-frame"),
    emptyHint: document.getElementById("empty-hint"),
    btnEmptyDemo: document.getElementById("btn-empty-demo"),
    renderError: document.getElementById("render-error-banner"),
    scrubber: document.getElementById("scrubber"),
    markerTrack: document.getElementById("marker-track"),
    btnPrev: document.getElementById("btn-prev-frame"),
    btnPlay: document.getElementById("btn-play-pause"),
    btnNext: document.getElementById("btn-next-frame"),
    playheadReadout: document.getElementById("playhead-readout"),
    frameReadout: document.getElementById("frame-readout"),
    importForm: document.getElementById("import-form"),
    importPath: document.getElementById("import-path"),
    importTarget: document.getElementById("import-target"),
    btnDemoClip: document.getElementById("btn-demo-clip"),
    itemCount: document.getElementById("item-count"),
    itemList: document.getElementById("item-list"),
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
  let scrubberDragging = false;
  let frameFetchInFlight = false;
  let seekInFlight = false;
  let playbackToken = 0;
  let toastTimer = null;

  function showToast(message, kind = "info") {
    els.toast.textContent = message;
    els.toast.className = "toast";
    if (kind === "error") els.toast.classList.add("toast-error");
    if (kind === "ok") els.toast.classList.add("toast-ok");
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      els.toast.classList.add("hidden");
    }, 5000);
  }

  function baseName(p) {
    if (!p) return "";
    const parts = String(p).split(/[\\/]/);
    return parts[parts.length - 1] || p;
  }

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

  function stopPlaybackLoop() {
    playbackToken += 1;
  }

  function syncPlaybackLoop(snapshot) {
    const playing = Boolean(snapshot?.preview_state?.is_playing);
    const hasVideo = (snapshot?.inspection?.video_clip_count || 0) > 0;
    if (!playing || !hasVideo) {
      stopPlaybackLoop();
      return;
    }

    const myToken = ++playbackToken;
    const runLoop = async () => {
      while (myToken === playbackToken && currentSnapshot?.preview_state?.is_playing) {
        const t0 = performance.now();
        const fps = Math.max(1, Math.min(30, Number(currentSnapshot?.preview_state?.fps) || 30));
        const maxFrame = Math.max(0, (currentSnapshot?.total_frames || 1) - 1);
        const cur = currentSnapshot?.preview_state?.playhead_frame || 0;
        const next = cur >= maxFrame ? 0 : cur + 1;
        try {
          const updated = await invoke("seek_frame", { frame: next });
          if (myToken !== playbackToken) break;
          renderSnapshot(updated, false);
          await refreshFrame();
        } catch (err) {
          console.error("Playback tick error:", err);
          showToast(`播放已停止：${err}`, "error");
          stopPlaybackLoop();
          break;
        }
        const elapsed = performance.now() - t0;
        const targetMs = Math.round(1000 / fps);
        const waitMs = Math.max(16, targetMs - elapsed);
        await new Promise((resolve) => setTimeout(resolve, waitMs));
      }
    };
    runLoop();
  }

  function renderItems(snapshot) {
    const ins = snapshot.inspection;
    const proj = snapshot.project;
    if (!ins || !proj) return;

    const rows = [];
    for (const c of ins.video_clips || []) {
      rows.push({
        id: c.id,
        kind: "video",
        title: `${c.id} · ${baseName(c.source)}`,
        meta: `${c.timeline_start_sec.toFixed(2)}s - ${c.timeline_end_sec.toFixed(2)}s`,
        seekSec: c.timeline_start_sec,
      });
    }
    for (const o of proj.overlay_track || []) {
      rows.push({
        id: o.id,
        kind: "overlay",
        title: `${o.id} · ${baseName(o.source)}`,
        meta: `${o.timeline_start_sec.toFixed(2)}s (+${(o.out_sec - o.in_sec).toFixed(2)}s)`,
        seekSec: o.timeline_start_sec,
      });
    }
    for (const s of ins.sfx_placements || []) {
      rows.push({
        id: s.id,
        kind: "sfx",
        title: `${s.id} · ${baseName(s.source)}`,
        meta: `at ${s.at_sec.toFixed(2)}s (hit ${s.hit_point_sec.toFixed(2)}s)`,
        seekSec: s.at_sec,
      });
    }
    for (const b of ins.bgm_track || []) {
      rows.push({
        id: b.id,
        kind: "bgm",
        title: `${b.id} · ${baseName(b.source)}`,
        meta: `from ${b.start_sec.toFixed(2)}s ${b.loop_audio ? "(loop)" : ""}`,
        seekSec: b.start_sec,
      });
    }
    for (const sub of ins.subtitle_track || []) {
      rows.push({
        id: sub.id,
        kind: "sub",
        title: `${sub.id} · ${sub.text}`,
        meta: `${sub.start_sec.toFixed(2)}s - ${sub.end_sec.toFixed(2)}s`,
        seekSec: sub.start_sec,
      });
    }

    els.itemCount.textContent = String(rows.length);
    els.itemList.innerHTML = "";
    for (const row of rows) {
      const li = document.createElement("li");
      li.className = `track-item kind-${row.kind}`;
      li.addEventListener("click", async (ev) => {
        if (ev.target.closest("button")) return;
        try {
          const updated = await invoke("seek_time", { timeSec: row.seekSec });
          renderSnapshot(updated, true);
        } catch (err) {
          showToast(String(err), "error");
        }
      });

      const info = document.createElement("div");
      info.className = "track-item-info";
      const title = document.createElement("div");
      title.className = "track-item-title";
      title.textContent = row.title;
      const meta = document.createElement("div");
      meta.className = "track-item-meta";
      meta.textContent = row.meta;
      info.appendChild(title);
      info.appendChild(meta);

      const rm = document.createElement("button");
      rm.className = "btn-danger-sm";
      rm.textContent = "✕";
      rm.title = `删除 ${row.id}`;
      rm.addEventListener("click", async () => {
        try {
          const updated = await invoke("remove_item", { id: row.id });
          renderSnapshot(updated, true);
          showToast(`已移除 ${row.id}`, "ok");
        } catch (err) {
          showToast(`移除失败：${err}`, "error");
        }
      });

      li.appendChild(info);
      li.appendChild(rm);
      els.itemList.appendChild(li);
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
        try {
          const updated = await invoke("seek_time", { timeSec: m.time_sec });
          renderSnapshot(updated, true);
        } catch (err) {
          showToast(String(err), "error");
        }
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
        try {
          const updated = await invoke("remove_marker", { id: m.id });
          renderSnapshot(updated, false);
        } catch (err) {
          showToast(String(err), "error");
        }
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
    const wasPlaying = Boolean(currentSnapshot?.preview_state?.is_playing);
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

    const empty = (ins?.video_clip_count || 0) === 0;
    els.emptyHint.classList.toggle("hidden", !empty);

    if (snapshot.last_render_error) {
      els.renderError.textContent = snapshot.last_render_error;
      els.renderError.classList.remove("hidden");
    } else {
      els.renderError.classList.add("hidden");
    }

    renderItems(snapshot);
    renderMarkers(snapshot);
    renderTrackSummary(snapshot);

    if (wasPlaying !== Boolean(ps.is_playing)) {
      syncPlaybackLoop(snapshot);
    }

    if (alsoRefreshFrame) {
      refreshFrame();
    }
  }

  function handleImportReport(report) {
    if (!report) return;
    if (report.snapshot) {
      renderSnapshot(report.snapshot, true);
    }
    const okCount = (report.imported || []).length;
    const errs = report.errors || [];
    if (errs.length > 0 && okCount === 0) {
      showToast(`导入失败：${errs.join("；")}`, "error");
    } else if (errs.length > 0) {
      showToast(`已导入 ${okCount} 项，部分失败：${errs.join("；")}`, "error");
    } else if (okCount > 0) {
      const desc = report.imported.map((i) => `${i.id}(${i.kind})`).join(", ");
      showToast(`成功导入 ${okCount} 项：${desc}`, "ok");
    }
  }

  async function triggerDemoClip() {
    els.btnDemoClip.disabled = true;
    els.btnEmptyDemo.disabled = true;
    showToast("正在生成 3s 合成演示视频与音效…");
    try {
      const report = await invoke("add_demo_clip");
      handleImportReport(report);
    } catch (err) {
      showToast(`生成演示素材失败：${err}`, "error");
    } finally {
      els.btnDemoClip.disabled = false;
      els.btnEmptyDemo.disabled = false;
    }
  }

  async function init() {
    if (!invoke) {
      els.projectName.textContent = "Tauri API unavailable";
      return;
    }

    els.scrubber.addEventListener("pointerdown", () => { scrubberDragging = true; });
    els.scrubber.addEventListener("pointerup", () => { scrubberDragging = false; });
    els.scrubber.addEventListener("input", () => {
      const frame = Number(els.scrubber.value) || 0;
      const fps = Math.max(1, Number(currentSnapshot?.preview_state?.fps) || 30);
      const totalFrames = Math.max(1, currentSnapshot?.total_frames || 1);
      els.playheadReadout.textContent = `${fmtTime(frame / fps)} / ${fmtTime(currentSnapshot?.inspection?.total_duration_sec || 0)}`;
      els.frameReadout.textContent = `Frame ${frame} / ${Math.max(0, totalFrames - 1)} @ ${fps}fps`;
    });
    els.scrubber.addEventListener("change", async () => {
      scrubberDragging = false;
      if (seekInFlight) return;
      seekInFlight = true;
      try {
        const frame = Number(els.scrubber.value) || 0;
        const updated = await invoke("seek_frame", { frame });
        renderSnapshot(updated, true);
      } catch (err) {
        showToast(`跳转失败：${err}`, "error");
      } finally {
        seekInFlight = false;
      }
    });

    els.btnPrev.addEventListener("click", async () => {
      if (seekInFlight) return;
      seekInFlight = true;
      try {
        const cur = currentSnapshot?.preview_state?.playhead_frame || 0;
        const next = Math.max(0, cur - 1);
        const updated = await invoke("seek_frame", { frame: next });
        renderSnapshot(updated, true);
      } catch (err) {
        showToast(String(err), "error");
      } finally {
        seekInFlight = false;
      }
    });

    els.btnNext.addEventListener("click", async () => {
      if (seekInFlight) return;
      seekInFlight = true;
      try {
        const cur = currentSnapshot?.preview_state?.playhead_frame || 0;
        const maxFrame = Math.max(0, (currentSnapshot?.total_frames || 1) - 1);
        const next = Math.min(maxFrame, cur + 1);
        const updated = await invoke("seek_frame", { frame: next });
        renderSnapshot(updated, true);
      } catch (err) {
        showToast(String(err), "error");
      } finally {
        seekInFlight = false;
      }
    });

    els.btnPlay.addEventListener("click", async () => {
      try {
        const updated = await invoke("toggle_play");
        renderSnapshot(updated, false);
      } catch (err) {
        showToast(`无法播放：${err}`, "error");
      }
    });

    els.btnUndo.addEventListener("click", async () => {
      try {
        const updated = await invoke("undo_project");
        renderSnapshot(updated, true);
        showToast("已撤销上一步操作", "ok");
      } catch (err) {
        showToast(`撤销失败：${err}`, "error");
      }
    });

    els.btnRedo.addEventListener("click", async () => {
      try {
        const updated = await invoke("redo_project");
        renderSnapshot(updated, true);
        showToast("已重做操作", "ok");
      } catch (err) {
        showToast(`重做失败：${err}`, "error");
      }
    });

    els.btnExport.addEventListener("click", async () => {
      els.btnExport.disabled = true;
      showToast("正在通过 FFmpeg 导出 MP4 成片…");
      try {
        const res = await invoke("export_mp4", { outputPath: null });
        showToast(`导出成功：${res.output_path} (${res.duration_sec.toFixed(2)}s)`, "ok");
      } catch (err) {
        showToast(`导出失败：${err}`, "error");
      } finally {
        els.btnExport.disabled = false;
      }
    });

    els.importForm.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      const raw = els.importPath.value.trim();
      if (!raw) return;
      const target = els.importTarget.value;
      showToast("正在导入素材…");
      try {
        const report = await invoke("import_media_paths", {
          paths: [raw],
          target: target === "auto" ? null : target,
        });
        els.importPath.value = "";
        handleImportReport(report);
      } catch (err) {
        showToast(`导入失败：${err}`, "error");
      }
    });

    els.btnDemoClip.addEventListener("click", triggerDemoClip);
    els.btnEmptyDemo.addEventListener("click", triggerDemoClip);

    els.markerForm.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      const timeSec = Number(els.markerTime.value) || 0;
      const label = els.markerLabel.value.trim();
      const color = els.markerColor.value || null;
      const note = els.markerNote.value.trim() || null;
      if (!label) return;
      try {
        const updated = await invoke("add_marker", { timeSec, label, color, note });
        els.markerLabel.value = "";
        els.markerNote.value = "";
        renderSnapshot(updated, false);
        showToast(`已添加标记：${label}`, "ok");
      } catch (err) {
        showToast(`添加标记失败：${err}`, "error");
      }
    });

    if (listen) {
      await listen("preview-updated", (event) => {
        renderSnapshot(event.payload, true);
      });
      await listen("drag-hover", (event) => {
        const { active, count } = event.payload || {};
        els.dropOverlay.classList.toggle("hidden", !active);
        if (active && count > 0) {
          els.dropSubtitle.textContent = `松开导入 ${count} 个文件 — 支持 MP4 / MOV / WAV / MP3 / LUT(.cube) / SRT`;
        }
      });
      await listen("import-result", (event) => {
        handleImportReport(event.payload);
      });
    }

    const initial = await invoke("get_session_snapshot");
    renderSnapshot(initial, true);
  }

  window.addEventListener("DOMContentLoaded", init);
})();
