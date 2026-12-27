(() => {
  const tauri = window.__TAURI__;
  const invoke = tauri?.core?.invoke;
  const listen = tauri?.event?.listen;

  const els = {
    projectName: document.getElementById("project-name"),
    canvasDims: document.getElementById("canvas-dims"),
    actorBadge: document.getElementById("sync-actor-badge"),
    revBadge: document.getElementById("sync-rev-badge"),
    urlBadge: document.getElementById("sync-url-badge"),
    btnUndo: document.getElementById("btn-undo"),
    btnRedo: document.getElementById("btn-redo"),
    btnSplit: document.getElementById("btn-split"),
    btnQuickMarker: document.getElementById("btn-quick-marker"),
    btnHealth: document.getElementById("btn-health-badge"),
    healthPopover: document.getElementById("health-popover"),
    exportLufs: document.getElementById("export-lufs"),
    exportHwAccel: document.getElementById("export-hw-accel"),
    hwStatusPill: document.getElementById("hw-status-pill"),
    btnExport: document.getElementById("btn-export"),
    genreGrid: document.getElementById("genre-grid"),
    dirVoiceText: document.getElementById("dir-voice-text"),
    dirVoiceName: document.getElementById("dir-voice-name"),
    dirChapters: document.getElementById("dir-chapters"),
    dirBgmPath: document.getElementById("dir-bgm-path"),
    dirQuote: document.getElementById("dir-quote"),
    btnDirAutoEdit: document.getElementById("btn-dir-auto-edit"),
    btnDirReframe: document.getElementById("btn-dir-reframe"),
    btnDirGrade: document.getElementById("btn-dir-grade"),
    btnDirLook: document.getElementById("btn-dir-look"),
    btnDirBeats: document.getElementById("btn-dir-beats"),
    btnDirPunchIn: document.getElementById("btn-dir-punch-in"),
    btnDirPolish: document.getElementById("btn-dir-polish"),
    dirVoicePreset: document.getElementById("dir-voice-preset"),
    btnDirEnhance: document.getElementById("btn-dir-enhance"),
    btnDirRemix: document.getElementById("btn-dir-remix"),
    btnAutoSfx: document.getElementById("btn-auto-sfx"),
    btnDuckAmbience: document.getElementById("btn-duck-ambience"),
    dirLCutSec: document.getElementById("dir-l-cut-sec"),
    btnSmartTransitions: document.getElementById("btn-smart-transitions"),
    btnAlignCuts: document.getElementById("btn-align-cuts"),
    btnAuditReadability: document.getElementById("btn-audit-readability"),
    btnFixSafeZones: document.getElementById("btn-fix-safe-zones"),
    readabilityStatus: document.getElementById("readability-status"),
    btnAuditPacing: document.getElementById("btn-audit-pacing"),
    btnPatternInterrupts: document.getElementById("btn-pattern-interrupts"),
    pacingStatus: document.getElementById("pacing-status"),
    btnColdOpenHook: document.getElementById("btn-cold-open-hook"),
    btnAuditMix: document.getElementById("btn-audit-mix"),
    mixStatus: document.getElementById("mix-status"),
    btnAutoMix: document.getElementById("btn-auto-mix"),
    btnApplyJCuts: document.getElementById("btn-apply-j-cuts"),
    btnSnapDialogueCuts: document.getElementById("btn-snap-dialogue-cuts"),
    btnMusicBreath: document.getElementById("btn-music-breath"),
    btnEmphasizeSubtitles: document.getElementById("btn-emphasize-subtitles"),
    btnRiserImpacts: document.getElementById("btn-riser-impacts"),
    btnClimaxStings: document.getElementById("btn-climax-stings"),
    btnSpeedRamps: document.getElementById("btn-speed-ramps"),
    btnSpotVectorSfx: document.getElementById("btn-spot-vector-sfx"),
    btnPacingCurve: document.getElementById("btn-pacing-curve"),
    btnMasterFinish: document.getElementById("btn-master-finish"),
    btnPublishReady: document.getElementById("btn-publish-ready"),
    btnSnapOverlays: document.getElementById("btn-snap-overlays"),
    btnPolishSubtitles: document.getElementById("btn-polish-subtitles"),
    btnSmoothSeams: document.getElementById("btn-smooth-seams"),
    btnDeliveryPack: document.getElementById("btn-delivery-pack"),
    btnSyncBroll: document.getElementById("btn-sync-broll"),
    btnChapterCards: document.getElementById("btn-chapter-cards"),
    btnAuditStory: document.getElementById("btn-audit-story"),
    btnEndCard: document.getElementById("btn-end-card"),
    btnBalanceAmbience: document.getElementById("btn-balance-ambience"),
    btnAuditOverlays: document.getElementById("btn-audit-overlays"),
    btnDodgeSubjects: document.getElementById("btn-dodge-subjects"),
    btnFixPhrasing: document.getElementById("btn-fix-phrasing"),
    btnFocalKenBurns: document.getElementById("btn-focal-ken-burns"),
    btnAuditAudioContinuity: document.getElementById("btn-audit-audio-continuity"),
    btnAuditFraming: document.getElementById("btn-audit-framing"),
    btnClosingHero: document.getElementById("btn-closing-hero"),
    btnAuditTransitions: document.getElementById("btn-audit-transitions"),
    btnRebalanceTransitions: document.getElementById("btn-rebalance-transitions"),
    btnAuditVisualPacing: document.getElementById("btn-audit-visual-pacing"),
    btnOutroHold: document.getElementById("btn-outro-hold"),
    btnAuditShotBoundaries: document.getElementById("btn-audit-shot-boundaries"),
    btnCleanBoundaries: document.getElementById("btn-clean-boundaries"),
    btnAuditColor: document.getElementById("btn-audit-color"),
    btnMatchColor: document.getElementById("btn-match-color"),
    btnAuditBakedText: document.getElementById("btn-audit-baked-text"),
    btnCleanBakedText: document.getElementById("btn-clean-baked-text"),
    btnAuditEyetrace: document.getElementById("btn-audit-eyetrace"),
    btnOptimizeEyetrace: document.getElementById("btn-optimize-eyetrace"),
    btnAuditSubtitleHygiene: document.getElementById("btn-audit-subtitle-hygiene"),
    btnHealSubtitles: document.getElementById("btn-heal-subtitles"),
    btnAuditBlankFrames: document.getElementById("btn-audit-blank-frames"),
    btnCleanBlanks: document.getElementById("btn-clean-blanks"),
    btnAuditSpeechCuts: document.getElementById("btn-audit-speech-cuts"),
    btnCleanSpeechCuts: document.getElementById("btn-clean-speech-cuts"),
    btnAuditTitleFraming: document.getElementById("btn-audit-title-framing"),
    btnFixTitleFraming: document.getElementById("btn-fix-title-framing"),
    btnAuditDialogueOverlaps: document.getElementById("btn-audit-dialogue-overlaps"),
    btnCleanDialogueOverlaps: document.getElementById("btn-clean-dialogue-overlaps"),
    btnExportFcpxml: document.getElementById("btn-export-fcpxml"),
    btnExportEdl: document.getElementById("btn-export-edl"),
    btnExportBatch: document.getElementById("btn-export-batch"),
    btnExportPublish: document.getElementById("btn-export-publish"),
    btnAutoChapters: document.getElementById("btn-auto-chapters"),
    btnExportStoryboard: document.getElementById("btn-export-storyboard"),
    storyboardPreviewWrap: document.getElementById("storyboard-preview-wrap"),
    storyboardPreviewImg: document.getElementById("storyboard-preview-img"),
    chaptersPreview: document.getElementById("chapters-preview"),
    libUrl: document.getElementById("lib-url"),
    libTitle: document.getElementById("lib-title"),
    btnLibAdd: document.getElementById("btn-lib-add"),
    libList: document.getElementById("lib-list"),
    btnMakeProxies: document.getElementById("btn-make-proxies"),
    proxyStatus: document.getElementById("proxy-status"),
    btnDetectBars: document.getElementById("btn-detect-bars"),
    barsStatus: document.getElementById("bars-status"),
    btnDetectText: document.getElementById("btn-detect-text"),
    textDetectStatus: document.getElementById("text-detect-status"),
    btnEdgeSafe: document.getElementById("btn-edge-safe"),
    thumbHeadline: document.getElementById("thumb-headline"),
    thumbSubheadline: document.getElementById("thumb-subheadline"),
    thumbBadge: document.getElementById("thumb-badge"),
    thumbLayout: document.getElementById("thumb-layout"),
    btnGenThumb: document.getElementById("btn-gen-thumb"),
    thumbPreviewImg: document.getElementById("thumb-preview-img"),
    brandNameInput: document.getElementById("brand-name-input"),
    btnApplyBrandKit: document.getElementById("btn-apply-brand-kit"),
    btnExportGif: document.getElementById("btn-export-gif"),
    gifPreviewWrap: document.getElementById("gif-preview-wrap"),
    gifPreviewImg: document.getElementById("gif-preview-img"),
    shortsAutoAsr: document.getElementById("shorts-auto-asr"),
    btnExtractShorts: document.getElementById("btn-extract-shorts"),
    shortsResults: document.getElementById("shorts-results"),
    providerPill: document.getElementById("provider-status-pill"),
    btnAbToggle: document.getElementById("btn-ab-toggle"),
    docuStatus: document.getElementById("docu-status"),
    btnDocuPlan: document.getElementById("btn-docu-plan"),
    btnDocuAudit: document.getElementById("btn-docu-audit"),
    btnDocuBundle: document.getElementById("btn-docu-bundle"),
    docuSegments: document.getElementById("docu-segments"),
    btnTrRefresh: document.getElementById("btn-tr-refresh"),
    btnTrTrim: document.getElementById("btn-tr-trim"),
    btnTrApply: document.getElementById("btn-tr-apply"),
    trSummary: document.getElementById("tr-summary"),
    trTokens: document.getElementById("tr-tokens"),
    toast: document.getElementById("toast-banner"),
    dropOverlay: document.getElementById("drop-overlay"),
    dropSubtitle: document.getElementById("drop-subtitle"),
    importForm: document.getElementById("import-form"),
    importPath: document.getElementById("import-path"),
    importTarget: document.getElementById("import-target"),
    btnDemoClip: document.getElementById("btn-demo-clip"),
    btnEmptyDemo: document.getElementById("btn-empty-demo"),
    quickSubForm: document.getElementById("quick-sub-form"),
    quickSubText: document.getElementById("quick-sub-text"),
    quickSubStyle: document.getElementById("quick-sub-style"),
    quickSubPos: document.getElementById("quick-sub-pos"),
    quickSubAnim: document.getElementById("quick-sub-anim"),
    macroForm: document.getElementById("macro-form"),
    macroKind: document.getElementById("macro-kind"),
    macroArg1: document.getElementById("macro-arg1"),
    macroArg2: document.getElementById("macro-arg2"),
    markerCount: document.getElementById("marker-count"),
    markerForm: document.getElementById("marker-form"),
    markerTime: document.getElementById("marker-time"),
    markerColor: document.getElementById("marker-color"),
    markerLabel: document.getElementById("marker-label"),
    markerNote: document.getElementById("marker-note"),
    markerList: document.getElementById("marker-list"),
    modeLive: document.getElementById("mode-live"),
    modeGpu: document.getElementById("mode-gpu"),
    playerStatus: document.getElementById("player-status"),
    aspectFrame: document.getElementById("aspect-frame"),
    fxLayer: document.getElementById("fx-layer"),
    liveVideoBg: document.getElementById("live-video-bg"),
    liveVideo: document.getElementById("live-video"),
    gpuFrame: document.getElementById("gpu-frame"),
    flashLayer: document.getElementById("flash-layer"),
    vignetteLayer: document.getElementById("vignette-layer"),
    vectorLayer: document.getElementById("vector-layer"),
    subtitleLayer: document.getElementById("subtitle-layer"),
    emptyHint: document.getElementById("empty-hint"),
    renderError: document.getElementById("render-error-banner"),
    btnPrev: document.getElementById("btn-prev-frame"),
    btnPlay: document.getElementById("btn-play-pause"),
    btnNext: document.getElementById("btn-next-frame"),
    playheadReadout: document.getElementById("playhead-readout"),
    frameReadout: document.getElementById("frame-readout"),
    masterVolume: document.getElementById("master-volume"),
    timelineZoom: document.getElementById("timeline-zoom"),
    selectedIdPill: document.getElementById("selected-id-pill"),
    inspectorBody: document.getElementById("inspector-body"),
    timelineViewport: document.getElementById("timeline-viewport"),
    timelineCanvas: document.getElementById("timeline-canvas"),
    timeRuler: document.getElementById("time-ruler"),
    laneMarkers: document.getElementById("lane-markers"),
    laneText: document.getElementById("lane-text"),
    laneOverlay: document.getElementById("lane-overlay"),
    laneVideo: document.getElementById("lane-video"),
    laneBeds: document.getElementById("lane-beds"),
    laneSfx: document.getElementById("lane-sfx"),
    laneBgm: document.getElementById("lane-bgm"),
    playheadNeedle: document.getElementById("playhead-needle"),
  };

  let snap = null;
  let bridgeUrl = window.location?.origin?.startsWith("http") ? window.location.origin : "";
  let selectedGenre = "explainer";
  let lastAudit = null;
  let lastGate = null;
  let lastTranscript = null;
  let deletedTokenIds = new Set();
  let abOriginalOnly = false;
  let pxPerSec = 80;
  let previewMode = "live"; // "live" | "gpu"
  let masterVolume = 0.9;
  let masterTimeSec = 0;
  let isPlaying = false;
  let lastRafTs = 0;
  let lastSyncTs = 0;
  let activeVideoKey = "";
  let selectedId = null;
  let selectedKind = null;
  let toastTimer = null;
  let waveformMemo = new Map();
  let sfxAudioMap = new Map();
  let bgmAudioMap = new Map();
  let sfxTriggeredThisRun = new Set();
  let lastVectorFetchKey = "";
  let gpuFetchToken = 0;

  function showToast(msg, kind = "info") {
    els.toast.textContent = msg;
    els.toast.className = "toast";
    if (kind === "ok") els.toast.classList.add("toast-ok");
    if (kind === "error") els.toast.classList.add("toast-error");
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => els.toast.classList.add("hidden"), 4500);
  }

  function baseName(p) {
    const parts = String(p || "").split(/[\\/]/);
    return parts[parts.length - 1] || p || "";
  }

  function fmtTime(sec) {
    const s = Math.max(0, Number(sec) || 0);
    const m = Math.floor(s / 60);
    const r = (s - m * 60).toFixed(3).padStart(6, "0");
    return `${String(m).padStart(2, "0")}:${r}`;
  }

  function dbToGain(db) {
    return Math.max(0, Math.min(1.5, Math.pow(10, (Number(db) || 0) / 20)));
  }

  function mediaUrl(filePath) {
    return `${bridgeUrl}/media?path=${encodeURIComponent(filePath)}`;
  }

  function thumbUrl(filePath, sec, width = 96) {
    return `${bridgeUrl}/thumb?path=${encodeURIComponent(filePath)}&t=${sec.toFixed(2)}&w=${width}`;
  }

  async function fetchWaveform(filePath, bars = 120) {
    const key = `${filePath}|${bars}`;
    if (waveformMemo.has(key)) return waveformMemo.get(key);
    try {
      const resp = await fetch(`${bridgeUrl}/waveform?path=${encodeURIComponent(filePath)}&bars=${bars}`);
      if (!resp.ok) return null;
      const data = await resp.json();
      waveformMemo.set(key, data.bars || []);
      return data.bars || [];
    } catch {
      return null;
    }
  }

  function drawWaveformCanvas(canvas, bars, color) {
    if (!bars || bars.length === 0) return;
    const w = Math.max(20, canvas.clientWidth || 120);
    const h = Math.max(12, canvas.clientHeight || 28);
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext("2d");
    ctx.clearRect(0, 0, w, h);
    ctx.fillStyle = color;
    const step = w / bars.length;
    for (let i = 0; i < bars.length; i++) {
      const amp = Math.max(0.06, bars[i] || 0);
      const bh = amp * (h - 2);
      ctx.fillRect(i * step, (h - bh) * 0.5, Math.max(1, step - 0.8), bh);
    }
  }

  function totalDuration() {
    return Math.max(0, Number(snap?.inspection?.total_duration_sec) || 0);
  }

  function fpsValue() {
    return Math.max(1, Number(snap?.preview_state?.fps) || Number(snap?.project?.canvas?.fps) || 30);
  }

  function findActiveVideoClip(t) {
    const clips = snap?.inspection?.video_clips || [];
    for (const c of clips) {
      if (t >= c.timeline_start_sec && t <= c.timeline_end_sec) return c;
    }
    return clips.length > 0 ? clips[clips.length - 1] : null;
  }

  function setPlayheadUI(t) {
    const dur = totalDuration();
    const fps = fpsValue();
    els.playheadReadout.textContent = `${fmtTime(t)} / ${fmtTime(dur)}`;
    els.frameReadout.textContent = `f${Math.round(t * fps)}`;
    els.playheadNeedle.style.left = `${t * pxPerSec}px`;
    if (document.activeElement !== els.markerTime) {
      els.markerTime.value = t.toFixed(2);
    }
  }

  function renderSubtitleOverlay(t) {
    const subs = snap?.inspection?.subtitle_track || [];
    const active = subs.find(
      (s) => t >= s.start_sec && t <= s.end_sec && (!abOriginalOnly || s.source !== "ai_narration")
    );
    els.subtitleLayer.innerHTML = "";
    if (!active) return;
    els.subtitleLayer.className = `subtitle-layer pos-${active.position || "bottom"}`;
    const div = document.createElement("div");
    div.className = `sub-bubble style-${active.style || "default"} src-${active.source || "standard"}`;

    // Safe DOM rendering for **keyword** highlights (no raw innerHTML)
    let rest = String(active.text || "");
    while (true) {
      const i0 = rest.indexOf("**");
      if (i0 < 0) {
        if (rest) div.appendChild(document.createTextNode(rest));
        break;
      }
      if (i0 > 0) div.appendChild(document.createTextNode(rest.slice(0, i0)));
      const after = rest.slice(i0 + 2);
      const i1 = after.indexOf("**");
      if (i1 < 0) {
        div.appendChild(document.createTextNode("**" + after));
        break;
      }
      const kw = document.createElement("span");
      kw.className = "sub-kw";
      kw.textContent = after.slice(0, i1);
      div.appendChild(kw);
      rest = after.slice(i1 + 2);
    }
    els.subtitleLayer.appendChild(div);
  }

  function renderEffectsOverlay(t) {
    const effects = snap?.inspection?.effects || [];
    let flashOpacity = 0;
    let shakeX = 0;
    let shakeY = 0;
    let scale = 1;
    let showVignette = false;
    let opacity = 1;

    for (const fx of effects) {
      const k = fx.kind || {};
      const dur = Math.max(0.01, Number(k.duration_sec) || 0.2);
      if (t < fx.start_sec || t > fx.start_sec + dur) continue;
      const u = (t - fx.start_sec) / dur;
      if (k.type === "flash_white") {
        flashOpacity = Math.max(flashOpacity, (Number(k.opacity) || 0.85) * (1 - u));
      } else if (k.type === "shake") {
        const amp = (Number(k.intensity) || 12) * 0.65 * (1 - u);
        shakeX += Math.sin(t * 95) * amp;
        shakeY += Math.cos(t * 115) * amp;
      } else if (k.type === "zoom_punch") {
        const sAmp = (Number(k.scale) || 1.15) - 1;
        scale *= 1 + sAmp * Math.sin(Math.PI * u);
      } else if (k.type === "vignette") {
        showVignette = true;
      } else if (k.type === "fade_in") {
        opacity = Math.min(opacity, u);
      } else if (k.type === "fade_out") {
        opacity = Math.min(opacity, 1 - u);
      }
    }

    els.flashLayer.style.opacity = String(flashOpacity.toFixed(3));
    els.vignetteLayer.classList.toggle("hidden", !showVignette);
    els.fxLayer.style.transform = `translate(${shakeX.toFixed(1)}px, ${shakeY.toFixed(1)}px) scale(${scale.toFixed(3)})`;
    els.fxLayer.style.opacity = String(Math.max(0, Math.min(1, opacity)).toFixed(3));
  }

  async function renderVectorOverlays(t) {
    if (!bridgeUrl || previewMode !== "live") {
      els.vectorLayer.innerHTML = "";
      return;
    }
    const bucket = (Math.round(t * 10) / 10).toFixed(1);
    const activeIds = (snap?.inspection?.vector_overlays || [])
      .filter((v) => t >= v.start_sec && t <= v.end_sec)
      .map((v) => v.id)
      .join(",");
    const cacheKey = `${snap?.preview_state?.revision || 0}|${activeIds}|${activeIds ? bucket : "none"}`;
    if (cacheKey === lastVectorFetchKey) return;
    lastVectorFetchKey = cacheKey;

    if (!activeIds) {
      els.vectorLayer.innerHTML = "";
      return;
    }
    try {
      const resp = await fetch(`${bridgeUrl}/vector-meta?t=${bucket}`);
      if (!resp.ok) return;
      const meta = await resp.json();
      els.vectorLayer.innerHTML = "";
      for (const item of meta.items || []) {
        const pngResp = await fetch(item.url);
        if (!pngResp.ok) continue;
        const ox = Number(pngResp.headers.get("X-Overlay-X") || 0);
        const oy = Number(pngResp.headers.get("X-Overlay-Y") || 0);
        const cw = Math.max(1, Number(pngResp.headers.get("X-Canvas-W") || 1));
        const ch = Math.max(1, Number(pngResp.headers.get("X-Canvas-H") || 1));
        const blob = await pngResp.blob();
        const img = document.createElement("img");
        img.src = URL.createObjectURL(blob);
        img.style.left = `${(ox / cw) * 100}%`;
        img.style.top = `${(oy / ch) * 100}%`;
        img.onload = () => {
          img.style.width = `${(img.naturalWidth / cw) * 100}%`;
          img.style.height = "auto";
        };
        els.vectorLayer.appendChild(img);
      }
    } catch {
      // ignore transient preview overlay fetch failures
    }
  }

  function syncAudioElements(t, playing) {
    // SFX triggers
    const sfxList = snap?.inspection?.sfx_placements || [];
    for (const s of sfxList) {
      let audio = sfxAudioMap.get(s.id);
      if (!audio || audio.dataset.src !== s.source) {
        audio = new Audio(mediaUrl(s.source));
        audio.dataset.src = s.source;
        audio.preload = "auto";
        sfxAudioMap.set(s.id, audio);
      }
      audio.volume = Math.min(1, masterVolume * dbToGain(s.volume_db));
      if (!playing) {
        audio.pause();
        continue;
      }
      const effStart = Number(s.effective_start_sec) || 0;
      if (t >= effStart && t < effStart + 0.18 && !sfxTriggeredThisRun.has(s.id)) {
        sfxTriggeredThisRun.add(s.id);
        audio.currentTime = Number(s.effective_trim_start_sec) || 0;
        audio.play().catch(() => {});
      }
    }

    // BGM loops
    const bgmList = snap?.inspection?.bgm_track || [];
    for (const b of bgmList) {
      let audio = bgmAudioMap.get(b.id);
      if (!audio || audio.dataset.src !== b.source) {
        audio = new Audio(mediaUrl(b.source));
        audio.dataset.src = b.source;
        audio.loop = Boolean(b.loop_audio);
        audio.preload = "auto";
        bgmAudioMap.set(b.id, audio);
      }
      const endSec = b.end_sec ?? totalDuration();
      const inSpan = t >= b.start_sec && t <= endSec;
      audio.volume = Math.min(1, masterVolume * dbToGain(b.volume_db));
      if (playing && inSpan) {
        const target = Math.max(0, t - b.start_sec);
        if (Math.abs(audio.currentTime - target) > 0.35 && audio.readyState >= 1) {
          audio.currentTime = audio.duration ? target % audio.duration : target;
        }
        if (audio.paused) audio.play().catch(() => {});
      } else if (!audio.paused) {
        audio.pause();
      }
    }
  }

  function evalClipKf(rawClip, prop, localSec, fallback) {
    const kfs = (rawClip?.keyframes || [])
      .filter((k) => k && k.property === prop)
      .sort((a, b) => Number(a.time_sec) - Number(b.time_sec));
    if (kfs.length === 0) return fallback;
    if (localSec <= Number(kfs[0].time_sec)) return Number(kfs[0].value);
    for (let i = 0; i < kfs.length - 1; i++) {
      const a = kfs[i];
      const b = kfs[i + 1];
      const t0 = Number(a.time_sec);
      const t1 = Number(b.time_sec);
      if (localSec <= t1) {
        const span = Math.max(1e-6, t1 - t0);
        const u = Math.max(0, Math.min(1, (localSec - t0) / span));
        return Number(a.value) + (Number(b.value) - Number(a.value)) * u;
      }
    }
    return Number(kfs[kfs.length - 1].value);
  }

  function syncVideoElement(t, playing, forceSeek = false) {
    if (!bridgeUrl) return;
    const clip = findActiveVideoClip(t);
    if (!clip) {
      els.liveVideo.pause();
      els.liveVideo.removeAttribute("src");
      if (els.liveVideoBg) {
        els.liveVideoBg.pause();
        els.liveVideoBg.removeAttribute("src");
        els.liveVideoBg.classList.add("hidden");
      }
      activeVideoKey = "";
      return;
    }

    const wantUrl = mediaUrl(clip.source);
    if (activeVideoKey !== clip.id + "|" + wantUrl) {
      activeVideoKey = clip.id + "|" + wantUrl;
      els.liveVideo.src = wantUrl;
      els.liveVideo.load();
      if (els.liveVideoBg) {
        els.liveVideoBg.src = wantUrl;
        els.liveVideoBg.load();
      }
    }
    const rawClip = (snap?.project?.video_track || []).find((c) => c.id === clip.id);
    const clipRelT = Math.max(0, t - clip.timeline_start_sec);
    const cx = Math.max(-1, Math.min(1, evalClipKf(rawClip, "crop_x", clipRelT, Number(rawClip?.crop_x) || 0)));
    const cy = Math.max(-1, Math.min(1, evalClipKf(rawClip, "crop_y", clipRelT, Number(rawClip?.crop_y) || 0)));
    const fm = rawClip?.fit_mode || "cover";
    const useBlurFill = fm === "blur_fill";
    els.liveVideo.style.objectFit = (fm === "contain" || useBlurFill) ? "contain" : "cover";
    els.liveVideo.style.objectPosition = useBlurFill
      ? "50% 50%"
      : `${((cx + 1) * 50).toFixed(2)}% ${((cy + 1) * 50).toFixed(2)}%`;

    const spd = Number(clip.speed) > 0 ? Number(clip.speed) : 1.0;
    const localT = Math.max(clip.in_sec, Math.min(clip.out_sec, clip.in_sec + (t - clip.timeline_start_sec) * spd));
    els.liveVideo.playbackRate = Math.min(4.0, Math.max(0.25, spd));
    els.liveVideo.muted = Boolean(clip.mute);
    els.liveVideo.volume = Math.min(1, Math.max(0, masterVolume * (Number(clip.volume) || 1)));

    if (els.liveVideoBg) {
      const showBg = useBlurFill && previewMode === "live";
      els.liveVideoBg.classList.toggle("hidden", !showBg);
      if (showBg) {
        els.liveVideoBg.playbackRate = els.liveVideo.playbackRate;
        els.liveVideoBg.muted = true;
        if (forceSeek || !playing || Math.abs(els.liveVideoBg.currentTime - localT) > 0.16) {
          if (els.liveVideoBg.readyState >= 1) {
            try { els.liveVideoBg.currentTime = localT; } catch {}
          } else {
            const bgTarget = localT;
            els.liveVideoBg.addEventListener("loadedmetadata", () => {
              try { els.liveVideoBg.currentTime = bgTarget; } catch {}
            }, { once: true });
          }
        }
        if (playing && els.liveVideoBg.paused) els.liveVideoBg.play().catch(() => {});
        else if (!playing && !els.liveVideoBg.paused) els.liveVideoBg.pause();
      } else if (!els.liveVideoBg.paused) {
        els.liveVideoBg.pause();
      }
    }

    if (forceSeek || !playing || Math.abs(els.liveVideo.currentTime - localT) > 0.16) {
      if (els.liveVideo.readyState >= 1) {
        try { els.liveVideo.currentTime = localT; } catch {}
      } else {
        const target = localT;
        els.liveVideo.addEventListener("loadedmetadata", () => {
          try { els.liveVideo.currentTime = target; } catch {}
        }, { once: true });
      }
    }

    if (previewMode === "live" && playing) {
      if (els.liveVideo.paused) els.liveVideo.play().catch(() => {});
    } else if (!els.liveVideo.paused) {
      els.liveVideo.pause();
    }
  }

  let gpuFrameBlobUrl = "";
  async function refreshGpuFrameIfNeeded() {
    if (previewMode !== "gpu") return;
    const token = ++gpuFetchToken;
    els.playerStatus.textContent = "GPU 精确渲染中…";
    try {
      if (invoke) {
        await invoke("seek_time", { timeSec: masterTimeSec });
        const b64 = await invoke("get_preview_frame_png_base64");
        if (token !== gpuFetchToken) return;
        if (b64) els.gpuFrame.src = `data:image/png;base64,${b64}`;
      } else {
        const resp = await fetch(`/frame?t=${masterTimeSec.toFixed(3)}&rev=${Date.now()}`, { cache: "no-store" });
        if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
        const blob = await resp.blob();
        if (token !== gpuFetchToken) return;
        const nextUrl = URL.createObjectURL(blob);
        const prevUrl = gpuFrameBlobUrl;
        gpuFrameBlobUrl = nextUrl;
        els.gpuFrame.src = nextUrl;
        if (prevUrl) URL.revokeObjectURL(prevUrl);
      }
      els.playerStatus.textContent = "GPU 单帧精确";
    } catch (err) {
      els.playerStatus.textContent = String(err);
    }
  }

  function pauseAllPlayback() {
    isPlaying = false;
    els.btnPlay.textContent = "播放";
    els.liveVideo.pause();
    if (els.liveVideoBg) els.liveVideoBg.pause();
    for (const a of sfxAudioMap.values()) a.pause();
    for (const a of bgmAudioMap.values()) a.pause();
    if (invoke) {
      invoke("sync_playhead", { timeSec: masterTimeSec, isPlaying: false }).catch(() => {});
    }
  }

  function startPlayback() {
    if (totalDuration() <= 0) {
      showToast("时间线还是空的，先拖入视频或点击「一键生成 3s 演示素材」", "error");
      return;
    }
    if (previewMode === "gpu") {
      setPreviewMode("live");
    }
    if (masterTimeSec >= totalDuration() - 0.02) {
      masterTimeSec = 0;
    }
    sfxTriggeredThisRun.clear();
    isPlaying = true;
    lastRafTs = performance.now();
    els.btnPlay.textContent = "暂停";
    syncVideoElement(masterTimeSec, true, true);
    if (invoke) {
      invoke("sync_playhead", { timeSec: masterTimeSec, isPlaying: true }).catch(() => {});
    }
  }

  function seekTo(sec, pushRemote = true) {
    const dur = totalDuration();
    masterTimeSec = dur > 0 ? Math.max(0, Math.min(dur, sec)) : 0;
    sfxTriggeredThisRun.clear();
    setPlayheadUI(masterTimeSec);
    syncVideoElement(masterTimeSec, isPlaying, true);
    syncAudioElements(masterTimeSec, isPlaying);
    renderSubtitleOverlay(masterTimeSec);
    renderEffectsOverlay(masterTimeSec);
    renderVectorOverlays(masterTimeSec);
    if (previewMode === "gpu") {
      refreshGpuFrameIfNeeded();
    } else if (pushRemote && invoke) {
      invoke("sync_playhead", { timeSec: masterTimeSec, isPlaying }).catch(() => {});
    }
  }

  function rafLoop(now) {
    if (isPlaying) {
      const dt = Math.min(0.1, Math.max(0, (now - lastRafTs) / 1000));
      lastRafTs = now;
      masterTimeSec += dt;
      const dur = totalDuration();
      if (masterTimeSec >= dur) {
        masterTimeSec = 0;
        sfxTriggeredThisRun.clear();
        syncVideoElement(0, true, true);
      }
      setPlayheadUI(masterTimeSec);
      syncVideoElement(masterTimeSec, true, false);
      syncAudioElements(masterTimeSec, true);
      renderSubtitleOverlay(masterTimeSec);
      renderEffectsOverlay(masterTimeSec);
      renderVectorOverlays(masterTimeSec);

      if (now - lastSyncTs > 350 && invoke) {
        lastSyncTs = now;
        invoke("sync_playhead", { timeSec: masterTimeSec, isPlaying: true }).catch(() => {});
      }
    }
    requestAnimationFrame(rafLoop);
  }

  function setPreviewMode(mode) {
    previewMode = mode;
    els.modeLive.classList.toggle("active", mode === "live");
    els.modeGpu.classList.toggle("active", mode === "gpu");
    els.liveVideo.classList.toggle("hidden", mode !== "live");
    if (els.liveVideoBg && mode !== "live") els.liveVideoBg.classList.add("hidden");
    els.gpuFrame.classList.toggle("hidden", mode !== "gpu");
    els.subtitleLayer.classList.toggle("hidden", mode !== "live");
    els.vectorLayer.classList.toggle("hidden", mode !== "live");
    if (mode === "gpu") {
      pauseAllPlayback();
      refreshGpuFrameIfNeeded();
    } else {
      els.playerStatus.textContent = "60fps 实时有声";
      seekTo(masterTimeSec, false);
    }
  }

  function makeDraggable(el, itemId, getStartSec, onCommit) {
    let startX = 0;
    let origTime = 0;
    let moved = false;
    el.addEventListener("pointerdown", (ev) => {
      if (ev.target.closest(".trim-handle")) return;
      ev.stopPropagation();
      startX = ev.clientX;
      origTime = getStartSec();
      moved = false;
      el.setPointerCapture(ev.pointerId);
      const onMove = (me) => {
        const dx = me.clientX - startX;
        if (Math.abs(dx) > 3) moved = true;
        if (moved) {
          const nt = Math.max(0, origTime + dx / pxPerSec);
          el.style.left = `${nt * pxPerSec}px`;
        }
      };
      const onUp = async (ue) => {
        el.releasePointerCapture(ue.pointerId);
        el.removeEventListener("pointermove", onMove);
        el.removeEventListener("pointerup", onUp);
        if (moved) {
          const dx = ue.clientX - startX;
          const nt = Math.max(0, origTime + dx / pxPerSec);
          await onCommit(itemId, nt);
        }
      };
      el.addEventListener("pointermove", onMove);
      el.addEventListener("pointerup", onUp);
    });
  }

  function renderTimeline() {
    if (!snap) return;
    const ins = snap.inspection;
    const dur = Math.max(10, totalDuration() + 4);
    const totalW = Math.max(els.timelineViewport.clientWidth || 800, Math.ceil(dur * pxPerSec));
    els.timelineCanvas.style.width = `${totalW}px`;

    // Ruler
    els.timeRuler.innerHTML = "";
    const step = pxPerSec >= 100 ? 1 : pxPerSec >= 45 ? 2 : 5;
    for (let s = 0; s <= dur; s += 1) {
      const tick = document.createElement("div");
      const major = s % step === 0;
      tick.className = `ruler-tick ${major ? "major" : ""}`;
      tick.style.left = `${s * pxPerSec}px`;
      els.timeRuler.appendChild(tick);
      if (major) {
        const lbl = document.createElement("div");
        lbl.className = "ruler-label";
        lbl.style.left = `${s * pxPerSec}px`;
        lbl.textContent = `${s}s`;
        els.timeRuler.appendChild(lbl);
      }
    }

    // Clear lanes
    for (const lane of [els.laneMarkers, els.laneText, els.laneOverlay, els.laneVideo, els.laneSfx, els.laneBgm]) {
      lane.innerHTML = "";
    }

    // Markers
    for (const m of ins.markers || []) {
      const b = document.createElement("div");
      b.className = `tl-block blk-marker ${selectedId === m.id ? "selected" : ""}`;
      b.style.left = `${m.time_sec * pxPerSec}px`;
      b.style.background = m.color || "#f59e0b";
      b.title = `${m.author}: ${m.label} (${m.time_sec.toFixed(2)}s)`;
      b.addEventListener("click", (ev) => {
        ev.stopPropagation();
        selectItem("marker", m.id);
        seekTo(m.time_sec, true);
      });
      els.laneMarkers.appendChild(b);
    }

    // Subtitles & Vector overlays
    for (const sub of ins.subtitle_track || []) {
      const b = document.createElement("div");
      b.className = `tl-block blk-sub ${selectedId === sub.id ? "selected" : ""}`;
      b.style.left = `${sub.start_sec * pxPerSec}px`;
      b.style.width = `${Math.max(18, (sub.end_sec - sub.start_sec) * pxPerSec)}px`;
      const lbl = document.createElement("span");
      lbl.className = "blk-label";
      lbl.textContent = sub.text;
      b.appendChild(lbl);
      b.addEventListener("click", (ev) => { ev.stopPropagation(); selectItem("subtitle", sub.id); });
      makeDraggable(b, sub.id, () => sub.start_sec, async (id, nt) => {
        await callAndRefresh("move_item_time", { id, newTimeSec: nt });
      });
      els.laneText.appendChild(b);
    }
    const vecRowEnds = [];
    const vecSorted = [...(ins.vector_overlays || [])].sort((a, b) => a.start_sec - b.start_sec);
    for (const vec of vecSorted) {
      let row = vecRowEnds.findIndex((endT) => endT <= vec.start_sec + 0.05);
      if (row < 0) row = Math.min(vecRowEnds.length, 2);
      vecRowEnds[row] = Math.max(vecRowEnds[row] || 0, vec.end_sec);
      const b = document.createElement("div");
      b.className = `tl-block blk-vec ${selectedId === vec.id ? "selected" : ""}`;
      b.style.left = `${vec.start_sec * pxPerSec}px`;
      b.style.width = `${Math.max(20, (vec.end_sec - vec.start_sec) * pxPerSec)}px`;
      b.style.top = "auto";
      b.style.bottom = `${2 + row * 13}px`;
      b.style.height = "11px";
      b.title = `包装 ${vec.id} (${vec.start_sec.toFixed(1)}s–${vec.end_sec.toFixed(1)}s)`;
      const lbl = document.createElement("span");
      lbl.className = "blk-label";
      lbl.textContent = `包装 ${vec.id}`;
      b.appendChild(lbl);
      b.addEventListener("click", (ev) => { ev.stopPropagation(); selectItem("vector", vec.id); });
      makeDraggable(b, vec.id, () => vec.start_sec, async (id, nt) => {
        await callAndRefresh("move_item_time", { id, newTimeSec: nt });
      });
      els.laneText.appendChild(b);
    }

    // Overlays & FX
    for (const ov of ins.overlay_track || []) {
      const durOv = Math.max(0.1, ov.out_sec - ov.in_sec);
      const b = document.createElement("div");
      b.className = `tl-block blk-overlay ${selectedId === ov.id ? "selected" : ""}`;
      b.style.left = `${ov.timeline_start_sec * pxPerSec}px`;
      b.style.width = `${Math.max(20, durOv * pxPerSec)}px`;
      const lbl = document.createElement("span");
      lbl.className = "blk-label";
      lbl.textContent = `${ov.id} · ${baseName(ov.source)}`;
      b.appendChild(lbl);
      b.addEventListener("click", (ev) => { ev.stopPropagation(); selectItem("overlay", ov.id); });
      makeDraggable(b, ov.id, () => ov.timeline_start_sec, async (id, nt) => {
        await callAndRefresh("move_item_time", { id, newTimeSec: nt });
      });
      els.laneOverlay.appendChild(b);
    }
    for (const fx of ins.effects || []) {
      const fxDur = Math.max(0.1, Number(fx.kind?.duration_sec) || 0.25);
      const b = document.createElement("div");
      b.className = `tl-block blk-fx ${selectedId === fx.id ? "selected" : ""}`;
      b.style.left = `${fx.start_sec * pxPerSec}px`;
      b.style.width = `${Math.max(16, fxDur * pxPerSec)}px`;
      const lbl = document.createElement("span");
      lbl.className = "blk-label";
      lbl.textContent = fx.kind?.type || fx.id;
      b.appendChild(lbl);
      b.addEventListener("click", (ev) => { ev.stopPropagation(); selectItem("effect", fx.id); });
      makeDraggable(b, fx.id, () => fx.start_sec, async (id, nt) => {
        await callAndRefresh("move_item_time", { id, newTimeSec: nt });
      });
      els.laneOverlay.appendChild(b);
    }

    // Video clips with filmstrip thumbnails, waveforms, and trim handles
    const vClips = ins.video_clips || [];
    for (const clip of vClips) {
      const clipW = Math.max(28, clip.duration_sec * pxPerSec);
      const b = document.createElement("div");
      b.className = `tl-block blk-video ${selectedId === clip.id ? "selected" : ""}`;
      b.style.left = `${clip.timeline_start_sec * pxPerSec}px`;
      b.style.width = `${clipW}px`;

      if (bridgeUrl) {
        const thumbs = document.createElement("div");
        thumbs.className = "blk-thumbs";
        const thumbCount = Math.min(12, Math.max(1, Math.ceil(clipW / 44)));
        for (let i = 0; i < thumbCount; i++) {
          const srcSpan = Math.max(0.05, clip.out_sec - clip.in_sec);
          const tSample = clip.in_sec + ((i + 0.5) / thumbCount) * srcSpan;
          const img = document.createElement("img");
          img.loading = "lazy";
          img.src = thumbUrl(clip.source, tSample, 96);
          thumbs.appendChild(img);
        }
        b.appendChild(thumbs);

        const wave = document.createElement("canvas");
        wave.className = "blk-wave";
        b.appendChild(wave);
        fetchWaveform(clip.source, 100).then((bars) => {
          if (bars) drawWaveformCanvas(wave, bars, "rgba(125,211,252,0.72)");
        });
      }

      const lbl = document.createElement("span");
      lbl.className = "blk-label";
      lbl.textContent = `${clip.id} · ${baseName(clip.source)}`;
      b.appendChild(lbl);

      // Left trim handle
      const hL = document.createElement("div");
      hL.className = "trim-handle trim-left";
      hL.addEventListener("pointerdown", (ev) => {
        ev.stopPropagation();
        const startX = ev.clientX;
        const origIn = clip.in_sec;
        hL.setPointerCapture(ev.pointerId);
        const onUp = async (ue) => {
          hL.releasePointerCapture(ue.pointerId);
          hL.removeEventListener("pointerup", onUp);
          const dx = ue.clientX - startX;
          const newIn = Math.max(0, Math.min(clip.out_sec - 0.1, origIn + dx / pxPerSec));
          if (Math.abs(newIn - origIn) > 0.02) {
            await callAndRefresh("trim_clip", { id: clip.id, inSec: newIn, outSec: clip.out_sec });
          }
        };
        hL.addEventListener("pointerup", onUp);
      });
      b.appendChild(hL);

      // Right trim handle
      const hR = document.createElement("div");
      hR.className = "trim-handle trim-right";
      hR.addEventListener("pointerdown", (ev) => {
        ev.stopPropagation();
        const startX = ev.clientX;
        const origOut = clip.out_sec;
        hR.setPointerCapture(ev.pointerId);
        const onUp = async (ue) => {
          hR.releasePointerCapture(ue.pointerId);
          hR.removeEventListener("pointerup", onUp);
          const dx = ue.clientX - startX;
          const newOut = Math.max(clip.in_sec + 0.1, origOut + dx / pxPerSec);
          if (Math.abs(newOut - origOut) > 0.02) {
            await callAndRefresh("trim_clip", { id: clip.id, inSec: clip.in_sec, outSec: newOut });
          }
        };
        hR.addEventListener("pointerup", onUp);
      });
      b.appendChild(hR);

      b.addEventListener("click", (ev) => { ev.stopPropagation(); selectItem("video", clip.id); });
      els.laneVideo.appendChild(b);
    }

    // Transition badges between video clips
    for (const tr of ins.transitions || []) {
      const leftClip = vClips[tr.after_clip_index];
      if (!leftClip) continue;
      const badge = document.createElement("div");
      badge.className = "tr-badge";
      badge.style.left = `${leftClip.timeline_end_sec * pxPerSec}px`;
      badge.textContent = "⇄";
      badge.title = `${tr.kind} (${tr.duration_sec}s) — 点击删除`;
      badge.addEventListener("click", (ev) => {
        ev.stopPropagation();
        selectItem("transition", tr.id);
      });
      els.laneVideo.appendChild(badge);
    }

    // Clear A0 lane before re-rendering
    if (els.laneBeds) els.laneBeds.innerHTML = "";
    // Render DocuStudio protected zone bands across V1 & A0
    for (const pz of snap?.project?.protected_zones || []) {
      const zW = Math.max(8, (pz.end_sec - pz.start_sec) * pxPerSec);
      for (const lane of [els.laneVideo, els.laneBeds]) {
        if (!lane) continue;
        const band = document.createElement("div");
        band.className = "protected-zone-band";
        band.style.left = `${pz.start_sec * pxPerSec}px`;
        band.style.width = `${zW}px`;
        band.title = `受保护区 (${pz.kind}): ${pz.label || pz.id} [${pz.start_sec.toFixed(2)}s–${pz.end_sec.toFixed(2)}s]`;
        lane.appendChild(band);
      }
    }
    for (const bed of snap?.project?.audio_beds || []) {
      const bStart = Number(bed.start_sec) || 0;
      const bEnd = bed.end_sec ?? totalDuration();
      const bDur = Math.max(1.0, bEnd - bStart);
      const b = document.createElement("div");
      b.className = `tl-block blk-bed ${selectedId === bed.id ? "selected" : ""}`;
      b.style.left = `${bStart * pxPerSec}px`;
      b.style.width = `${Math.max(40, bDur * pxPerSec)}px`;
      if (bridgeUrl) {
        const wave = document.createElement("canvas");
        wave.className = "blk-wave blk-wave-full";
        b.appendChild(wave);
        fetchWaveform(bed.source, 128).then((bars) => {
          if (bars) drawWaveformCanvas(wave, bars, "rgba(165,180,252,0.72)");
        });
      }
      const lbl = document.createElement("span");
      lbl.className = "blk-label";
      lbl.textContent = `${bed.id} · ${bed.kind || "voiceover"} · ${baseName(bed.source)}`;
      b.appendChild(lbl);
      if (bed.voice_polish) {
        const vp = document.createElement("span");
        vp.className = "vp-pill";
        vp.textContent = "VP";
        vp.title = "voice_polish 人声美化已开启";
        b.appendChild(vp);
      }
      b.addEventListener("click", (ev) => { ev.stopPropagation(); selectItem("bed", bed.id); });
      if (els.laneBeds) els.laneBeds.appendChild(b);
    }

    // SFX lane with 2-row non-overlapping pill packing, waveforms & yellow hit-point markers
    const sfxRowEnds = [0, 0];
    const sfxSorted = [...(ins.sfx_placements || [])].sort(
      (a, b) => a.effective_start_sec - b.effective_start_sec
    );
    for (const s of sfxSorted) {
      const wPx = Math.max(36, 0.85 * pxPerSec);
      const leftPx = s.effective_start_sec * pxPerSec;
      let row = sfxRowEnds.findIndex((endPx) => endPx <= leftPx - 2);
      if (row < 0) row = sfxRowEnds[0] <= sfxRowEnds[1] ? 0 : 1;
      sfxRowEnds[row] = Math.max(sfxRowEnds[row], leftPx + wPx);
      const b = document.createElement("div");
      b.className = `tl-block blk-sfx ${selectedId === s.id ? "selected" : ""}`;
      b.style.left = `${leftPx}px`;
      b.style.width = `${wPx}px`;
      b.style.top = row === 0 ? "2px" : "21px";
      b.style.bottom = "auto";
      b.style.height = "18px";

      if (bridgeUrl) {
        const wave = document.createElement("canvas");
        wave.className = "blk-wave blk-wave-full";
        b.appendChild(wave);
        fetchWaveform(s.source, 64).then((bars) => {
          if (bars) drawWaveformCanvas(wave, bars, "rgba(253,224,71,0.65)");
        });
      }

      const hitX = Math.max(2, (s.at_sec - s.effective_start_sec) * pxPerSec);
      const hl = document.createElement("div");
      hl.className = "hit-line";
      hl.style.left = `${Math.min(wPx - 2, hitX)}px`;
      hl.title = `爆点 hit_point @ ${s.at_sec.toFixed(2)}s`;
      b.appendChild(hl);

      const lbl = document.createElement("span");
      lbl.className = "blk-label";
      const cleanSfx = baseName(s.source).replace(/^sfx_cinema_|^sfx_/, "").replace(/\.(wav|mp3|ogg|flac)$/i, "");
      lbl.textContent = `${s.id} · ${cleanSfx}`;
      b.appendChild(lbl);

      b.addEventListener("click", (ev) => { ev.stopPropagation(); selectItem("sfx", s.id); });
      makeDraggable(b, s.id, () => s.at_sec, async (id, nt) => {
        await callAndRefresh("move_item_time", { id, newTimeSec: nt });
      });
      els.laneSfx.appendChild(b);
    }

    // BGM lane
    for (const bgm of ins.bgm_track || []) {
      const bgmEnd = bgm.end_sec ?? totalDuration();
      const bDur = Math.max(1.0, bgmEnd - bgm.start_sec);
      const b = document.createElement("div");
      b.className = `tl-block blk-bgm ${selectedId === bgm.id ? "selected" : ""}`;
      b.style.left = `${bgm.start_sec * pxPerSec}px`;
      b.style.width = `${Math.max(40, bDur * pxPerSec)}px`;

      if (bridgeUrl) {
        const wave = document.createElement("canvas");
        wave.className = "blk-wave blk-wave-full";
        b.appendChild(wave);
        fetchWaveform(bgm.source, 128).then((bars) => {
          if (bars) drawWaveformCanvas(wave, bars, "rgba(110,231,183,0.62)");
        });
      }

      const lbl = document.createElement("span");
      lbl.className = "blk-label";
      lbl.textContent = `${bgm.id} · ${baseName(bgm.source)} (${bgm.volume_db}dB)`;
      b.appendChild(lbl);

      b.addEventListener("click", (ev) => { ev.stopPropagation(); selectItem("bgm", bgm.id); });
      makeDraggable(b, bgm.id, () => bgm.start_sec, async (id, nt) => {
        await callAndRefresh("move_item_time", { id, newTimeSec: nt });
      });
      els.laneBgm.appendChild(b);
    }

    setPlayheadUI(masterTimeSec);
  }

  function renderMarkersList() {
    const markers = snap?.inspection?.markers || [];
    els.markerCount.textContent = String(markers.length);
    els.markerList.innerHTML = "";
    for (const m of markers) {
      const li = document.createElement("li");
      li.className = "marker-item";
      li.style.borderLeftColor = m.color || "#f59e0b";
      li.addEventListener("click", (ev) => {
        if (ev.target.closest("button")) return;
        selectItem("marker", m.id);
        seekTo(m.time_sec, true);
      });
      const top = document.createElement("div");
      top.className = "marker-top";
      const author = document.createElement("span");
      author.className = `marker-author ${m.author === "human" ? "author-human" : "author-ai"}`;
      author.textContent = `${m.author} · ${m.time_sec.toFixed(2)}s`;
      const x = document.createElement("button");
      x.className = "btn-x";
      x.textContent = "✕";
      x.addEventListener("click", () => callAndRefresh("remove_marker", { id: m.id }));
      top.appendChild(author);
      top.appendChild(x);
      const lbl = document.createElement("div");
      lbl.textContent = m.label;
      li.appendChild(top);
      li.appendChild(lbl);
      if (m.note) {
        const nt = document.createElement("div");
        nt.className = "muted";
        nt.textContent = m.note;
        li.appendChild(nt);
      }
      els.markerList.appendChild(li);
    }
  }

  function selectItem(kind, id) {
    selectedKind = kind;
    selectedId = id;
    els.selectedIdPill.textContent = id || "未选中";
    renderTimeline();
    renderInspector();
  }

  function renderInspector() {
    const body = els.inspectorBody;
    body.innerHTML = "";
    if (!snap || !selectedId) {
      const div = document.createElement("div");
      div.className = "empty-inspector";
      div.textContent = "点击下方时间线上的任意片段、字幕、音效或标记即可编辑属性。";
      body.appendChild(div);
      return;
    }

    const ins = snap.inspection;
    const addField = (labelText, inputEl) => {
      const lbl = document.createElement("label");
      lbl.textContent = labelText;
      lbl.appendChild(inputEl);
      body.appendChild(lbl);
    };
    const addDeleteBtn = (cmd = "remove_item") => {
      const btn = document.createElement("button");
      btn.className = "btn btn-danger btn-sm btn-block";
      btn.textContent = `删除 ${selectedId}`;
      btn.addEventListener("click", async () => {
        const rmId = selectedId;
        selectedId = null;
        selectedKind = null;
        await callAndRefresh(cmd, { id: rmId });
      });
      body.appendChild(btn);
    };

    if (selectedKind === "video") {
      const clip = (ins.video_clips || []).find((c) => c.id === selectedId);
      const rawClip = (snap.project?.video_track || []).find((c) => c.id === selectedId) || {};
      if (!clip) return;
      const inEl = document.createElement("input");
      inEl.type = "number"; inEl.step = "0.05"; inEl.value = clip.in_sec.toFixed(2);
      const outEl = document.createElement("input");
      outEl.type = "number"; outEl.step = "0.05"; outEl.value = clip.out_sec.toFixed(2);
      const volEl = document.createElement("input");
      volEl.type = "range"; volEl.min = "0"; volEl.max = "2"; volEl.step = "0.05"; volEl.value = String(clip.volume);
      const muteEl = document.createElement("input");
      muteEl.type = "checkbox"; muteEl.checked = Boolean(clip.mute);
      const optFlowEl = document.createElement("input");
      optFlowEl.id = "clip-optical-flow";
      optFlowEl.type = "checkbox"; optFlowEl.checked = Boolean(rawClip.optical_flow);
      const fitEl = document.createElement("select");
      for (const [v, t] of [["cover", "填满 Cover"], ["contain", "完整 Contain"], ["blur_fill", "模糊背景 BlurFill"]]) {
        const o = document.createElement("option"); o.value = v; o.textContent = t;
        if ((rawClip.fit_mode || "cover") === v) o.selected = true;
        fitEl.appendChild(o);
      }
      const motionEl = document.createElement("select");
      for (const [v, t] of [["none", "静止"], ["slow_zoom_in", "慢推"], ["slow_zoom_out", "慢拉"], ["handheld", "手持"], ["zoom_punch_in", "冲击推进"]]) {
        const o = document.createElement("option"); o.value = v; o.textContent = t;
        if ((rawClip.motion || "none") === v) o.selected = true;
        motionEl.appendChild(o);
      }
      const cropXEl = document.createElement("input");
      cropXEl.type = "range"; cropXEl.min = "-1"; cropXEl.max = "1"; cropXEl.step = "0.02"; cropXEl.value = String(rawClip.crop_x ?? 0);
      const cropYEl = document.createElement("input");
      cropYEl.type = "range"; cropYEl.min = "-1"; cropYEl.max = "1"; cropYEl.step = "0.02"; cropYEl.value = String(rawClip.crop_y ?? 0);
      const spdEl = document.createElement("input");
      spdEl.type = "number"; spdEl.step = "0.05"; spdEl.min = "0.25"; spdEl.max = "4"; spdEl.value = String(rawClip.speed ?? 1.0);
      const spdEndEl = document.createElement("input");
      spdEndEl.type = "number"; spdEndEl.step = "0.05"; spdEndEl.min = "0.25"; spdEndEl.max = "4";
      spdEndEl.placeholder = "恒速留空";
      spdEndEl.value = rawClip.speed_end != null ? String(rawClip.speed_end) : "";
      const briEl = document.createElement("input");
      briEl.type = "range"; briEl.min = "-0.3"; briEl.max = "0.3"; briEl.step = "0.01"; briEl.value = String(rawClip.brightness ?? 0);
      const conEl = document.createElement("input");
      conEl.type = "range"; conEl.min = "0.6"; conEl.max = "1.6"; conEl.step = "0.02"; conEl.value = String(rawClip.contrast ?? 1);
      const satEl = document.createElement("input");
      satEl.type = "range"; satEl.min = "0.2"; satEl.max = "1.8"; satEl.step = "0.02"; satEl.value = String(rawClip.saturation ?? 1);

      addField("素材文件", Object.assign(document.createElement("input"), { value: baseName(clip.source), readOnly: true }));
      addField("源入点 In (s)", inEl);
      addField("源出点 Out (s)", outEl);
      addField("适配模式", fitEl);
      addField("运镜 Motion", motionEl);
      addField("构图焦点 Crop X", cropXEl);
      addField("构图焦点 Crop Y", cropYEl);
      addField("起始倍速", spdEl);
      addField("结尾倍速（变速曲线）", spdEndEl);
      addField("亮度 Brightness", briEl);
      addField("对比度 Contrast", conEl);
      addField("饱和度 Saturation", satEl);
      addField("片段音量", volEl);
      const muteLbl = document.createElement("label");
      muteLbl.style.flexDirection = "row";
      muteLbl.style.alignItems = "center";
      muteLbl.appendChild(muteEl);
      muteLbl.appendChild(document.createTextNode(" 静音该片段"));
      body.appendChild(muteLbl);
      const flowLbl = document.createElement("label");
      flowLbl.style.flexDirection = "row";
      flowLbl.style.alignItems = "center";
      flowLbl.appendChild(optFlowEl);
      flowLbl.appendChild(document.createTextNode(" 光流慢放 (minterpolate)"));
      body.appendChild(flowLbl);

      const applyBtn = document.createElement("button");
      applyBtn.className = "btn btn-primary btn-sm btn-block";
      applyBtn.textContent = "应用全部片段属性";
      applyBtn.addEventListener("click", async () => {
        const req = {
          id: clip.id,
          in_sec: Number(inEl.value),
          out_sec: Number(outEl.value),
          volume: Number(volEl.value),
          mute: muteEl.checked,
          optical_flow: optFlowEl.checked,
          fit_mode: fitEl.value,
          motion: motionEl.value,
          crop_x: Number(cropXEl.value),
          crop_y: Number(cropYEl.value),
          speed: Number(spdEl.value),
          speed_end: spdEndEl.value.trim() ? Number(spdEndEl.value) : null,
          clear_speed_end: !spdEndEl.value.trim(),
          brightness: Number(briEl.value),
          contrast: Number(conEl.value),
          saturation: Number(satEl.value),
        };
        const updated = await rpc("update_clip_props", "POST", "/clip/update", { req, ...req });
        if (updated) {
          applySnapshot(updated, false);
          showToast(`已更新 ${clip.id}`, "ok");
        }
      });
      body.appendChild(applyBtn);
      addDeleteBtn();
    } else if (selectedKind === "subtitle") {
      const sub = (ins.subtitle_track || []).find((s) => s.id === selectedId);
      if (!sub) return;
      const txtEl = document.createElement("textarea");
      txtEl.rows = 3; txtEl.value = sub.text;
      const stEl = document.createElement("input");
      stEl.type = "number"; stEl.step = "0.05"; stEl.value = sub.start_sec.toFixed(2);
      const enEl = document.createElement("input");
      enEl.type = "number"; enEl.step = "0.05"; enEl.value = sub.end_sec.toFixed(2);
      const styleEl = document.createElement("select");
      for (const [v, t] of [["punch", "短剧强调"], ["default", "标准对白"], ["title_card", "居中标题"]]) {
        const o = document.createElement("option"); o.value = v; o.textContent = t;
        if (sub.style === v) o.selected = true;
        styleEl.appendChild(o);
      }
      const posEl = document.createElement("select");
      for (const [v, t] of [["bottom", "底部"], ["top", "顶部"], ["center", "居中"]]) {
        const o = document.createElement("option"); o.value = v; o.textContent = t;
        if (sub.position === v) o.selected = true;
        posEl.appendChild(o);
      }
      addField("字幕文本（**词**高亮）", txtEl);
      addField("开始 (s)", stEl);
      addField("结束 (s)", enEl);
      addField("样式", styleEl);
      addField("位置", posEl);

      const saveBtn = document.createElement("button");
      saveBtn.className = "btn btn-primary btn-sm btn-block";
      saveBtn.textContent = "保存字幕修改";
      saveBtn.addEventListener("click", () => {
        callAndRefresh("update_subtitle", {
          id: sub.id, text: txtEl.value, startSec: Number(stEl.value), endSec: Number(enEl.value),
          style: styleEl.value, position: posEl.value,
        });
      });
      body.appendChild(saveBtn);
      addDeleteBtn();
    } else if (selectedKind === "sfx") {
      const s = (ins.sfx_placements || []).find((x) => x.id === selectedId);
      if (!s) return;
      const atEl = document.createElement("input");
      atEl.type = "number"; atEl.step = "0.05"; atEl.value = s.at_sec.toFixed(2);
      addField("音效文件", Object.assign(document.createElement("input"), { value: baseName(s.source), readOnly: true }));
      addField("爆点对齐时刻 (s)", atEl);
      addField("Hit Point (s)", Object.assign(document.createElement("input"), { value: s.hit_point_sec.toFixed(3), readOnly: true }));
      const moveBtn = document.createElement("button");
      moveBtn.className = "btn btn-primary btn-sm btn-block";
      moveBtn.textContent = "移动音效";
      moveBtn.addEventListener("click", () => callAndRefresh("move_item_time", { id: s.id, newTimeSec: Number(atEl.value) }));
      body.appendChild(moveBtn);
      addDeleteBtn();
    } else if (selectedKind === "marker") {
      const m = (ins.markers || []).find((x) => x.id === selectedId);
      if (!m) return;
      addField("作者", Object.assign(document.createElement("input"), { value: m.author, readOnly: true }));
      addField("标题", Object.assign(document.createElement("input"), { value: m.label, readOnly: true }));
      addField("备注", Object.assign(document.createElement("textarea"), { value: m.note || "", readOnly: true, rows: 3 }));
      addDeleteBtn("remove_marker");
    } else {
      addField("对象 ID", Object.assign(document.createElement("input"), { value: selectedId, readOnly: true }));
      addDeleteBtn();
    }
  }

  function applySnapshot(nextSnap, resetPlayhead = false) {
    if (!nextSnap) return;
    snap = nextSnap;
    const ps = nextSnap.preview_state;
    const ins = nextSnap.inspection;
    if (ps.ui_control_url) bridgeUrl = ps.ui_control_url;

    els.projectName.textContent = ins?.name || "kumocut";
    els.canvasDims.textContent = `${ins.width}×${ins.height} @ ${ins.fps}fps`;
    const actor = ps.last_updated_by || "cli";
    els.actorBadge.textContent = `actor: ${actor}`;
    els.actorBadge.className = `badge ${actor === "ui" ? "badge-human" : "badge-ai"}`;
    els.revBadge.textContent = `rev ${ps.revision}`;
    els.urlBadge.textContent = bridgeUrl ? `bridge: ${bridgeUrl.replace("http://", "")}` : "bridge: -";

    if (ins.width > 0 && ins.height > 0) {
      els.aspectFrame.style.aspectRatio = `${ins.width} / ${ins.height}`;
    }

    const empty = (ins.video_clip_count || 0) === 0;
    els.emptyHint.classList.toggle("hidden", !empty);
    if (nextSnap.last_render_error) {
      els.renderError.textContent = nextSnap.last_render_error;
      els.renderError.classList.remove("hidden");
    } else {
      els.renderError.classList.add("hidden");
    }

    if (resetPlayhead || !isPlaying) {
      masterTimeSec = Math.max(0, Math.min(totalDuration(), Number(ps.playhead_sec) || 0));
    }

    renderTimeline();
    renderMarkersList();
    renderInspector();
    syncVideoElement(masterTimeSec, isPlaying, resetPlayhead);
    renderSubtitleOverlay(masterTimeSec);
    renderEffectsOverlay(masterTimeSec);
    renderVectorOverlays(masterTimeSec);
    refreshHealthAudit();
  }

  async function rpc(tauriCmd, httpMethod, httpPath, body = null) {
    if (invoke) {
      return await invoke(tauriCmd, body || {});
    }
    const base = bridgeUrl || (window.location?.origin || "");
    const opts = { method: httpMethod, headers: {} };
    if (body !== null && httpMethod !== "GET") {
      opts.headers["Content-Type"] = "application/json";
      opts.body = JSON.stringify(body);
    }
    const resp = await fetch(`${base}${httpPath}`, opts);
    const data = await resp.json().catch(() => ({}));
    if (!resp.ok) {
      throw new Error(data.error || `HTTP ${resp.status}`);
    }
    return data;
  }

  async function refreshHealthAudit() {
    if (!els.btnHealth) return;
    try {
      const data = await rpc("get_cut_audit", "GET", "/audit/cut", null);
      lastAudit = data;
      try {
        const gateRes = await rpc("get_quality_gate", "GET", "/audit/gate", null);
        lastGate = gateRes?.report || null;
      } catch {
        lastGate = null;
      }
      const n = Number(data?.warning_count || 0);
      const gateErr = Number(lastGate?.error_count || 0);
      const gateWarn = lastGate ? Number(lastGate.warning_count || 0) : n;
      const scoreSuffix = lastGate ? ` · ${lastGate.score_0_100}分` : "";
      const isOk = gateErr === 0 && gateWarn === 0 && (!lastGate || lastGate.passed);
      els.btnHealth.textContent = (isOk ? "✓ 0 告警" : `⚠ ${gateWarn} 告警`) + scoreSuffix;
      els.btnHealth.className = `health-badge ${isOk ? "health-ok" : "health-warn"}`;
    } catch {
      // Keep badge silent if project empty
    }
  }

  async function refreshProviders() {
    if (!els.providerPill) return;
    try {
      const data = await rpc("list_providers", "GET", "/providers", null);
      const ready = Number(data?.ready_count || 0);
      const total = Number(data?.total_count || 0);
      els.providerPill.textContent = `providers: ${ready}/${total}`;
      els.providerPill.title = (data?.probes || [])
        .map((p) => `${p.provider_id}: ${p.status} (${p.detail})`)
        .join("\n");
    } catch {
      els.providerPill.textContent = "providers: -";
    }
  }

  function renderDocuState(st) {
    if (!els.docuStatus || !els.docuSegments) return;
    const audit = st?.audit || {};
    const duckStr = st?.original_duck_db != null ? `${st.original_duck_db} dB` : "关闭";
    const breathPct = ((Number(audit.breathing_room_ratio ?? 1)) * 100).toFixed(1);
    const pzCount = (st?.protected_zones || []).length;
    els.docuStatus.textContent = `模式 ${st?.docu_mode || "standard"} · 反向闪避 ${duckStr} · 留白 ${breathPct}% · 保护区 ${pzCount} · 错误 ${audit.error_count || 0} / 告警 ${audit.warning_count || 0}`;

    els.docuSegments.innerHTML = "";
    const segs = st?.narration_segments || [];
    if (segs.length === 0) {
      const empty = document.createElement("div");
      empty.className = "muted";
      empty.textContent = "暂无分段旁白（点击「规划留白空档」或通过 CLI/MCP 添加）。";
      els.docuSegments.appendChild(empty);
      return;
    }

    for (const seg of segs) {
      const card = document.createElement("div");
      card.className = `docu-card ${seg.locked ? "locked" : ""}`;
      const head = document.createElement("div");
      head.className = "docu-card-head";
      const ts = document.createElement("span");
      ts.className = "mono muted";
      ts.textContent = `${seg.id} · ${Number(seg.start_sec).toFixed(2)}–${Number(seg.end_sec).toFixed(2)}s (v${seg.version || 1})`;
      head.appendChild(ts);

      const badges = document.createElement("div");
      badges.className = "docu-badges";
      const slotDur = Math.max(0.05, Number(seg.end_sec) - Number(seg.start_sec));
      if (seg.audio_duration_sec != null && seg.audio_duration_sec > slotDur + 0.15) {
        const ov = document.createElement("span");
        ov.className = "docu-badge docu-badge-err";
        ov.textContent = `+${(seg.audio_duration_sec - slotDur).toFixed(2)}s 溢出`;
        badges.appendChild(ov);
      }
      const fc = document.createElement("span");
      fc.className = `docu-badge ${seg.fact_checked ? "docu-badge-ok" : "docu-badge-warn"}`;
      fc.textContent = seg.fact_checked ? "✓ 已核查" : "待核查";
      badges.appendChild(fc);
      head.appendChild(badges);
      card.appendChild(head);

      const ta = document.createElement("textarea");
      ta.rows = 2;
      ta.value = seg.text || "";
      ta.disabled = Boolean(seg.locked);
      card.appendChild(ta);

      if (seg.evidence_note) {
        const ev = document.createElement("div");
        ev.className = "muted";
        ev.textContent = `证据：${seg.evidence_note}`;
        card.appendChild(ev);
      }

      const actions = document.createElement("div");
      actions.className = "docu-card-actions";

      const saveBtn = document.createElement("button");
      saveBtn.type = "button";
      saveBtn.className = "btn btn-sm";
      saveBtn.textContent = "保存";
      saveBtn.disabled = Boolean(seg.locked);
      saveBtn.addEventListener("click", async () => {
        try {
          const res = await rpc("docu_update_narration", "POST", "/docu/narration/update", {
            id: seg.id,
            text: ta.value,
          });
          if (res?.snapshot) applySnapshot(res.snapshot, false);
          if (res?.state) renderDocuState(res.state);
          showToast(`已保存旁白 ${seg.id}`, "ok");
        } catch (err) { showToast(`保存失败：${err}`, "error"); }
      });

      const synthBtn = document.createElement("button");
      synthBtn.type = "button";
      synthBtn.className = "btn btn-primary btn-sm";
      synthBtn.textContent = "↻ 配音";
      synthBtn.addEventListener("click", async () => {
        synthBtn.disabled = true;
        try {
          const res = await rpc("docu_synth_segment", "POST", "/docu/narration/synth", {
            seg_id: seg.id,
            allow_offline_tts: true,
          });
          if (res?.snapshot) applySnapshot(res.snapshot, false);
          if (res?.state) renderDocuState(res.state);
          const rep = res?.report || {};
          showToast(`${seg.id} 配音完成（缓存命中=${rep.cache_hit}，溢出=${rep.overflow_sec || 0}s）`, "ok");
        } catch (err) { showToast(`配音失败：${err}`, "error"); }
        finally { synthBtn.disabled = false; }
      });

      const lockBtn = document.createElement("button");
      lockBtn.type = "button";
      lockBtn.className = "btn btn-sm";
      lockBtn.textContent = seg.locked ? "🔒 解锁" : "🔓 锁定";
      lockBtn.addEventListener("click", async () => {
        try {
          const res = await rpc("docu_lock_narration", "POST", "/docu/narration/lock", {
            seg_id: seg.id,
            locked: !seg.locked,
          });
          if (res?.snapshot) applySnapshot(res.snapshot, false);
          if (res?.state) renderDocuState(res.state);
          showToast(`${seg.id} ${!seg.locked ? "已锁定" : "已解锁"}`, "ok");
        } catch (err) { showToast(`锁定切换失败：${err}`, "error"); }
      });

      actions.appendChild(saveBtn);
      actions.appendChild(synthBtn);
      actions.appendChild(lockBtn);
      card.appendChild(actions);
      els.docuSegments.appendChild(card);
    }
  }

  async function refreshDocuState() {
    if (!els.docuStatus) return;
    els.docuStatus.textContent = "正在加载纪录片状态…";
    try {
      const st = await rpc("get_docu_state", "GET", "/docu/state", null);
      renderDocuState(st);
    } catch (err) {
      els.docuStatus.textContent = `加载失败：${err}`;
    }
  }

  function renderTranscriptTokens(tr) {
    lastTranscript = tr;
    if (!els.trTokens || !els.trSummary) return;
    const tokens = tr?.tokens || [];
    els.trSummary.textContent = tokens.length === 0
      ? "暂无字幕词级数据（先导入字幕或执行 AI 一键成片）"
      : `${tokens.length} 词段 · 口癖 ${tr.filler_count || 0} · 停顿 ${tr.long_pause_count || 0} · 总长 ${Number(tr.total_duration_sec || 0).toFixed(2)}s`;
    els.trTokens.innerHTML = "";
    for (const tok of tokens) {
      const btn = document.createElement("button");
      btn.type = "button";
      const cls = ["tok-pill"];
      if (tok.is_filler) cls.push("tok-filler");
      if (tok.kind === "pause") cls.push("tok-pause");
      if (deletedTokenIds.has(tok.id)) cls.push("tok-deleted");
      btn.className = cls.join(" ");
      btn.textContent = tok.text;
      btn.title = `${Number(tok.start_sec).toFixed(2)}s–${Number(tok.end_sec).toFixed(2)}s（点击标记删除）`;
      btn.addEventListener("click", () => {
        if (deletedTokenIds.has(tok.id)) deletedTokenIds.delete(tok.id);
        else deletedTokenIds.add(tok.id);
        btn.classList.toggle("tok-deleted", deletedTokenIds.has(tok.id));
        if (els.btnTrApply) els.btnTrApply.disabled = deletedTokenIds.size === 0;
      });
      els.trTokens.appendChild(btn);
    }
    if (els.btnTrApply) els.btnTrApply.disabled = deletedTokenIds.size === 0;
  }

  async function refreshTranscript() {
    if (!els.trTokens) return;
    if (els.trSummary) els.trSummary.textContent = "正在加载文稿…";
    try {
      const tr = await rpc("get_transcript", "GET", "/transcript?min_pause_sec=0.35", null);
      deletedTokenIds.clear();
      renderTranscriptTokens(tr);
    } catch (err) {
      if (els.trSummary) els.trSummary.textContent = `加载文稿失败：${err}`;
    }
  }

  function renderHealthPopover() {
    if (!els.healthPopover) return;
    els.healthPopover.innerHTML = "";
    if (lastGate) {
      const hdr = document.createElement("div");
      hdr.className = "health-item";
      const label = document.createElement("strong");
      label.textContent = `Quality Gate: ${lastGate.score_0_100}/100 (${lastGate.passed ? "PASS" : "WARN"}) · 错误 ${lastGate.error_count} / 告警 ${lastGate.warning_count}`;
      hdr.appendChild(label);
      els.healthPopover.appendChild(hdr);
      for (const errMsg of lastGate.blocking_errors || []) {
        const erow = document.createElement("div");
        erow.className = "health-item";
        erow.textContent = `阻断：${errMsg}`;
        els.healthPopover.appendChild(erow);
      }
      for (const wMsg of lastGate.warnings || []) {
        const wrow = document.createElement("div");
        wrow.className = "health-item";
        wrow.textContent = `门禁告警：${wMsg}`;
        els.healthPopover.appendChild(wrow);
      }
      for (const sug of lastGate.suggestions || []) {
        const srow = document.createElement("div");
        srow.className = "muted";
        srow.style.padding = "2px 8px";
        srow.textContent = `建议：${sug}`;
        els.healthPopover.appendChild(srow);
      }
      if ((lastGate.warning_count || 0) > 0 || (lastGate.error_count || 0) > 0 || !lastGate.passed) {
        const fixWrap = document.createElement("div");
        fixWrap.style.padding = "6px 8px 4px";
        const fixBtn = document.createElement("button");
        fixBtn.id = "btn-audit-fix";
        fixBtn.type = "button";
        fixBtn.className = "btn btn-accent btn-sm btn-block";
        fixBtn.textContent = "一键修复门禁告警（目标 100 分）";
        fixBtn.addEventListener("click", async () => {
          fixBtn.disabled = true;
          fixBtn.textContent = "正在自动修复门禁告警…";
          try {
            const res = await rpc("audit_auto_fix", "POST", "/audit/fix", { apply_grade: true });
            if (res?.snapshot) applySnapshot(res.snapshot, false);
            await refreshHealthAudit();
            renderHealthPopover();
            const r = res?.report || {};
            showToast(`门禁自动修复：${r.before_score ?? "-"}分 → ${r.after_score ?? "-"}分（修复 ${(r.fixes_applied || []).length} 项）`, "ok");
          } catch (err) {
            fixBtn.disabled = false;
            fixBtn.textContent = "一键修复门禁告警（目标 100 分）";
            showToast(`门禁自动修复失败：${err}`, "error");
          }
        });
        fixWrap.appendChild(fixBtn);
        els.healthPopover.appendChild(fixWrap);
      }
    }
    const rep = lastAudit?.report;
    const items = [];
    for (const j of rep?.cut_jumps || []) {
      if (j.warning) items.push({ t: j.cut_time_sec, text: `跳变告警：${j.left_clip_id} -> ${j.right_clip_id} (ΔY=${Number(j.delta_y).toFixed(1)})` });
    }
    for (const msg of rep?.pacing_warnings || []) items.push({ t: 0, text: `节奏告警：${msg}` });
    for (const msg of rep?.subtitle_warnings || []) items.push({ t: 0, text: `字幕告警：${msg}` });
    for (const msg of rep?.probe_warnings || []) items.push({ t: 0, text: `素材告警：${msg}` });

    const gateHasIssues = lastGate && ((lastGate.error_count || 0) > 0 || (lastGate.warning_count || 0) > 0);
    if (items.length === 0) {
      if (!gateHasIssues) {
        const ok = document.createElement("div");
        ok.className = "muted";
        ok.textContent = "✓ 剪辑连续性、节奏、字幕与素材探测全部零告警！";
        els.healthPopover.appendChild(ok);
      }
      return;
    }
    for (const it of items) {
      const row = document.createElement("div");
      row.className = "health-item";
      const span = document.createElement("span");
      span.textContent = it.text;
      const ts = document.createElement("span");
      ts.className = "mono muted";
      ts.textContent = `${Number(it.t || 0).toFixed(2)}s`;
      row.appendChild(span);
      row.appendChild(ts);
      row.addEventListener("click", () => {
        seekTo(Number(it.t || 0), true);
        els.healthPopover.classList.add("hidden");
      });
      els.healthPopover.appendChild(row);
    }
  }

  async function callAndRefresh(cmd, args = {}) {
    const httpMap = {
      undo_project: ["POST", "/undo"],
      redo_project: ["POST", "/redo"],
      split_at_playhead: ["POST", "/split"],
      remove_item: ["POST", "/remove"],
      add_quick_subtitle: ["POST", "/subtitle/add"],
      add_quick_effect: ["POST", "/effect/add"],
      add_quick_transition: ["POST", "/transition/add"],
    };
    try {
      let updated;
      if (invoke) {
        updated = await invoke(cmd, args);
      } else if (httpMap[cmd]) {
        const [m, p] = httpMap[cmd];
        const body = {
          ...args,
          start_sec: args.startSec,
          end_sec: args.endSec,
          duration_sec: args.durationSec,
          after_clip_index: args.afterClipIndex,
        };
        updated = await rpc(cmd, m, p, body);
      } else {
        showToast("当前网页模式暂不支持该项桌面命令", "info");
        return null;
      }
      applySnapshot(updated, false);
      return updated;
    } catch (err) {
      showToast(String(err), "error");
      return null;
    }
  }

  function handleImportReport(report) {
    if (!report) return;
    if (report.snapshot) applySnapshot(report.snapshot, false);
    const okCount = (report.imported || []).length;
    const errs = report.errors || [];
    if (errs.length > 0 && okCount === 0) showToast(`导入失败：${errs.join("；")}`, "error");
    else if (errs.length > 0) showToast(`已导入 ${okCount} 项，部分失败：${errs.join("；")}`, "error");
    else if (okCount > 0) showToast(`已导入 ${okCount} 项：${report.imported.map((i) => i.id).join(", ")}`, "ok");
  }

  async function triggerDemoClip() {
    els.btnDemoClip.disabled = true;
    els.btnEmptyDemo.disabled = true;
    showToast("正在生成 3s 合成演示素材…");
    try {
      const report = await rpc("add_demo_clip", "POST", "/demo-clip", {});
      handleImportReport(report);
      seekTo(0.3, false);
    } catch (err) {
      showToast(`生成演示素材失败：${err}`, "error");
    } finally {
      els.btnDemoClip.disabled = false;
      els.btnEmptyDemo.disabled = false;
    }
  }

  async function init() {
    // Tabs
    document.querySelectorAll(".tab-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        const target = btn.dataset.tab;
        document.querySelectorAll(".tab-btn").forEach((b) => b.classList.toggle("active", b === btn));
        document.querySelectorAll(".tab-body").forEach((p) => p.classList.toggle("active", p.id === `tab-${target}`));
        if (target === "transcript") refreshTranscript();
        if (target === "docu") refreshDocuState();
        if (target === "library") refreshAssetLibrary();
      });
    });

    els.btnAbToggle?.addEventListener("click", () => {
      abOriginalOnly = !abOriginalOnly;
      els.btnAbToggle.classList.toggle("ab-original", abOriginalOnly);
      els.btnAbToggle.textContent = abOriginalOnly ? "原片预览 (A)" : "成片 (B)";
      renderSubtitleOverlay(masterTimeSec);
      showToast(abOriginalOnly ? "已切换至原片现场声画预览 (A)" : "已切换至旁白成片预览 (B)", "info");
    });

    els.btnDocuPlan?.addEventListener("click", async () => {
      try {
        const res = await rpc("docu_plan_gaps", "POST", "/docu/plan-gaps", {
          min_gap_sec: 1.5, speech_pad_sec: 0.25, reserve_ambient_ratio: 0.28,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        if (res?.state) renderDocuState(res.state);
        showToast(`规划完成：${(res?.report?.gaps || []).length} 处留白空档（新增保护区 ${res?.report?.seeded_zones_added || 0}）`, "ok");
      } catch (err) { showToast(`规划失败：${err}`, "error"); }
    });

    els.btnDocuAudit?.addEventListener("click", async () => {
      try {
        const aud = await rpc("docu_audit", "GET", "/docu/audit", null);
        showToast(`纪实体检：错误 ${aud?.error_count || 0} / 告警 ${aud?.warning_count || 0} · 留白 ${((aud?.breathing_room_ratio || 0) * 100).toFixed(1)}%`, aud?.error_count ? "error" : "ok");
        refreshDocuState();
      } catch (err) { showToast(`体检失败：${err}`, "error"); }
    });

    els.btnDocuBundle?.addEventListener("click", async () => {
      els.btnDocuBundle.disabled = true;
      showToast("正在导出 DocuStudio 完整交付包（MP4+双SRT+脚本+纯旁白分轨）…");
      try {
        const rep = await rpc("docu_export_bundle", "POST", "/docu/export-bundle", { crf: 22, preset: "fast", target_lufs: -16 });
        showToast(`导出成功：${rep?.out_dir || "-"}`, "ok");
      } catch (err) { showToast(`导出失败：${err}`, "error"); }
      finally { els.btnDocuBundle.disabled = false; }
    });

    // Ruler scrub
    const scrubFromEvent = (ev) => {
      const rect = els.timeRuler.getBoundingClientRect();
      const x = Math.max(0, ev.clientX - rect.left);
      seekTo(x / pxPerSec, true);
    };
    els.timeRuler.addEventListener("pointerdown", (ev) => {
      els.timeRuler.setPointerCapture(ev.pointerId);
      scrubFromEvent(ev);
      const onMove = (me) => scrubFromEvent(me);
      const onUp = (ue) => {
        els.timeRuler.releasePointerCapture(ue.pointerId);
        els.timeRuler.removeEventListener("pointermove", onMove);
        els.timeRuler.removeEventListener("pointerup", onUp);
      };
      els.timeRuler.addEventListener("pointermove", onMove);
      els.timeRuler.addEventListener("pointerup", onUp);
    });

    // Buttons
    els.btnPlay.addEventListener("click", () => (isPlaying ? pauseAllPlayback() : startPlayback()));
    els.btnPrev.addEventListener("click", () => { pauseAllPlayback(); seekTo(masterTimeSec - 1 / fpsValue(), true); });
    els.btnNext.addEventListener("click", () => { pauseAllPlayback(); seekTo(masterTimeSec + 1 / fpsValue(), true); });
    els.btnUndo.addEventListener("click", async () => { if (await callAndRefresh("undo_project")) showToast("已撤销", "ok"); });
    els.btnRedo.addEventListener("click", async () => { if (await callAndRefresh("redo_project")) showToast("已重做", "ok"); });
    els.btnSplit.addEventListener("click", async () => { if (await callAndRefresh("split_at_playhead")) showToast("已在播放头分割", "ok"); });
    els.btnQuickMarker.addEventListener("click", () => {
      document.querySelector('.tab-btn[data-tab="collab"]')?.click();
      els.markerTime.value = masterTimeSec.toFixed(2);
      els.markerLabel.focus();
    });
    // AI Director genre cards & 1-click assistants
    els.genreGrid?.querySelectorAll(".genre-card").forEach((card) => {
      card.addEventListener("click", () => {
        selectedGenre = card.dataset.genre || "explainer";
        els.genreGrid.querySelectorAll(".genre-card").forEach((c) => c.classList.toggle("active", c === card));
      });
    });

    els.btnDirAutoEdit?.addEventListener("click", async () => {
      els.btnDirAutoEdit.disabled = true;
      showToast(`AI 导演正在按 [${selectedGenre}] 一键编排与配音…`);
      try {
        const chapters = (els.dirChapters?.value || "").split(/[,，\n\r;；|]+/).map((s) => s.trim()).filter(Boolean);
        const payload = {
          genre: selectedGenre,
          voice_text: els.dirVoiceText?.value?.trim() || null,
          voice_name: els.dirVoiceName?.value || null,
          bgm_path: els.dirBgmPath?.value?.trim() || null,
          quote_highlight: els.dirQuote?.value?.trim() || null,
          chapters,
        };
        const res = await rpc("director_auto_edit_cmd", "POST", "/director/auto-edit", invoke ? { req: payload } : payload);
        if (res?.snapshot) applySnapshot(res.snapshot, true);
        showToast(`AI 一键成片完成！时长 ${res?.report?.total_duration_sec ?? "-"}s，告警 ${res?.report?.warnings_after_polish ?? 0}`, "ok");
      } catch (err) {
        showToast(`AI 一键成片失败：${err}`, "error");
      } finally {
        els.btnDirAutoEdit.disabled = false;
      }
    });

    els.btnDirReframe?.addEventListener("click", async () => {
      showToast("正在智能追焦重构图…");
      try {
        const res = await rpc("director_auto_reframe", "POST", "/director/auto-reframe", { sample_fps: 3, dynamic: true });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        showToast(`已完成智能竖屏构图（${res?.report?.clips_processed ?? 0} 镜）`, "ok");
      } catch (err) { showToast(`重构图失败：${err}`, "error"); }
    });

    els.btnDirGrade?.addEventListener("click", async () => {
      showToast("正在统一全片曝光与对比度…");
      try {
        const res = await rpc("director_auto_grade", "POST", "/director/auto-grade", { soften_seams: true });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        showToast(`已统一调色（目标 Y=${res?.report?.target_y ?? "-"}，柔化接缝 ${res?.report?.seams_softened ?? 0} 处）`, "ok");
      } catch (err) { showToast(`自动调色失败：${err}`, "error"); }
    });

    els.btnDirLook?.addEventListener("click", async () => {
      showToast(`正在为 [${selectedGenre}] 应用克制电影调色…`);
      try {
        const res = await rpc("director_apply_look", "POST", "/director/apply-look", { genre: selectedGenre });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        await refreshHealthAudit();
        showToast(`已应用电影调色：${res?.report?.look ?? "-"}（题材 ${res?.report?.genre ?? selectedGenre}）`, "ok");
      } catch (err) { showToast(`电影调色失败：${err}`, "error"); }
    });

    els.btnDirBeats?.addEventListener("click", async () => {
      showToast("正在吸附切点至音乐节拍…");
      try {
        const res = await rpc("director_snap_beats", "POST", "/director/snap-beats", { max_shift: 0.25, prefer_bars: true });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        showToast(`节拍吸附完成（调整 ${res?.report?.snapped_count ?? 0} 个切点）`, "ok");
      } catch (err) { showToast(`踩点对齐失败：${err}`, "error"); }
    });

    els.btnDirPunchIn?.addEventListener("click", async () => {
      showToast("正在对同源跳剪执行交替推镜与 J-cut 平滑…");
      try {
        const res = await rpc("director_auto_punch_in", "POST", "/director/auto-punch-in", { scale: 1.12, j_cut_lead_sec: 0.10 });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        showToast(`自动推镜完成（推镜 ${res?.report?.punch_ins_applied ?? 0} 处，J-cut ${res?.report?.j_cuts_applied ?? 0} 处）`, "ok");
      } catch (err) { showToast(`自动推镜失败：${err}`, "error"); }
    });

    els.btnDirPolish?.addEventListener("click", async () => {
      showToast("正在执行导演一键精修…");
      try {
        const res = await rpc("director_polish_cmd", "POST", "/director/polish", { snap_beats: true, auto_reframe: false, auto_grade: true });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        showToast(`导演精修完成：告警 ${res?.report?.before_warnings ?? "-"} → ${res?.report?.after_warnings ?? "-"}`, "ok");
      } catch (err) { showToast(`精修失败：${err}`, "error"); }
    });

    els.btnDirRemix?.addEventListener("click", async () => {
      els.btnDirRemix.disabled = true;
      showToast("正在按音乐小节智能重混 BGM 以匹配片长收尾…");
      try {
        const payload = {
          bgm_path: els.dirBgmPath?.value?.trim() || null,
          target_duration_sec: totalDuration() > 0 ? totalDuration() : null,
          volume_db: -14.0,
        };
        const res = await rpc("director_remix_bgm", "POST", "/director/remix-bgm", payload);
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        showToast(`BGM 重混完成（${res?.report?.method || "-"}）：${Number(res?.report?.output_duration_sec || 0).toFixed(2)}s`, "ok");
      } catch (err) { showToast(`BGM 重混失败：${err}`, "error"); }
      finally { els.btnDirRemix.disabled = false; }
    });

    els.btnAutoSfx?.addEventListener("click", async () => {
      els.btnAutoSfx.disabled = true;
      els.btnAutoSfx.title = `当前品类：${selectedGenre}`;
      showToast(`正在按 [${selectedGenre}] 合成并铺设转场音效…`);
      try {
        const res = await rpc("auto_sfx", "POST", "/director/auto-sfx", {
          genre: selectedGenre,
          max_hits: 4,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        showToast(
          `已智能铺设 ${r.added_count ?? 0} 条转场 SFX（跳过已存在 ${r.skipped_existing ?? 0}）`,
          "ok"
        );
        await refreshHealthAudit();
      } catch (err) { showToast(`转场 SFX 铺设失败：${err}`, "error"); }
      finally { els.btnAutoSfx.disabled = false; }
    });

    els.btnDuckAmbience?.addEventListener("click", async () => {
      els.btnDuckAmbience.disabled = true;
      showToast("正在为原生环境声写入呼吸感人声避让关键帧…");
      try {
        const duckDb = (selectedGenre === "explore-vlog" || selectedGenre === "documentary") ? -10.0 : -7.5;
        const res = await rpc("duck_ambience", "POST", "/director/duck-ambience", {
          duck_db: duckDb,
          min_breath_sec: 0.85,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        showToast(
          `环境声避让完成：更新 ${r.clips_updated ?? 0} 条镜头（跳过 ${r.skipped_existing ?? 0}，写入 ${r.keyframes_written ?? 0} 个关键帧）`,
          "ok"
        );
        await refreshHealthAudit();
      } catch (err) { showToast(`环境声避让失败：${err}`, "error"); }
      finally { els.btnDuckAmbience.disabled = false; }
    });

    els.btnAlignCuts?.addEventListener("click", async () => {
      els.btnAlignCuts.disabled = true;
      showToast("正在将内部切点对齐到语句停顿…");
      try {
        const res = await rpc("align_cuts", "POST", "/director/align-cuts", { max_shift_sec: 1.4 });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        showToast(
          `切点对齐完成：调整 ${r.aligned_count ?? 0} 处（跳过已对齐 ${r.skipped_already_aligned ?? 0} 处）`,
          "ok"
        );
        await refreshHealthAudit();
      } catch (err) { showToast(`切点对齐失败：${err}`, "error"); }
      finally { els.btnAlignCuts.disabled = false; }
    });

    els.btnSmartTransitions?.addEventListener("click", async () => {
      els.btnSmartTransitions.disabled = true;
      const rawLCut = els.dirLCutSec?.value ?? "";
      const lCutSec = rawLCut === "" ? null : parseFloat(rawLCut);
      const enableLCuts = rawLCut !== "0.0";
      showToast(`正在按 [${selectedGenre}] 添加智能转场 / L-Cut…`);
      try {
        const res = await rpc("smart_transitions", "POST", "/director/smart-transitions", {
          genre: selectedGenre,
          max_transitions: 4,
          l_cuts: enableLCuts,
          l_cut_sec: lCutSec,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        showToast(
          `智能转场完成：新增 ${r.transitions_added ?? 0} 处转场，${r.l_cuts_applied ?? 0} 处 L-Cut（${Number(r.l_cut_sec ?? 0).toFixed(2)}s，handles=${r.handles_extended ?? 0}）`,
          "ok"
        );
        await refreshHealthAudit();
      } catch (err) { showToast(`智能转场失败：${err}`, "error"); }
      finally { els.btnSmartTransitions.disabled = false; }
    });

    els.btnAuditReadability?.addEventListener("click", async () => {
      els.btnAuditReadability.disabled = true;
      showToast("正在体检字幕背景亮度与 9:16 安全区…");
      try {
        const res = await rpc("audit_readability", "POST", "/audit/readability", { max_samples: 8 });
        const r = res?.report || {};
        const szCount = (r.vertical_safe_zone_warnings || []).length;
        const msg = `采样 ${r.sampled_count ?? 0} 条：高亮 ${r.bright_count ?? 0} / 强眩光 ${r.high_glare_count ?? 0}（maxY=${Number(r.max_roi_luma ?? 0).toFixed(1)}），安全区告警 ${szCount}`;
        if (els.readabilityStatus) {
          els.readabilityStatus.textContent = msg;
          els.readabilityStatus.classList.remove("hidden");
        }
        showToast(msg, szCount > 0 || (r.high_glare_count ?? 0) > 0 ? "warn" : "ok");
      } catch (err) { showToast(`对比度体检失败：${err}`, "error"); }
      finally { els.btnAuditReadability.disabled = false; }
    });

    els.btnFixSafeZones?.addEventListener("click", async () => {
      els.btnFixSafeZones.disabled = true;
      showToast("正在修复 9:16 安全区并消除图层碰撞…");
      try {
        const res = await rpc("fix_safe_zones", "POST", "/director/fix-safe-zones", {});
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `安全区修复完成：移动 ${r.safe_zone_moved ?? 0} 个图层，消解碰撞 ${r.collisions_resolved ?? 0} 处`;
        if (els.readabilityStatus) {
          els.readabilityStatus.textContent = msg;
          els.readabilityStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`安全区修复失败：${err}`, "error"); }
      finally { els.btnFixSafeZones.disabled = false; }
    });

    els.btnAuditPacing?.addEventListener("click", async () => {
      els.btnAuditPacing.disabled = true;
      showToast("正在诊断 3 秒留存 Hook 与长镜头防闷风险…");
      try {
        const res = await rpc("audit_pacing", "POST", "/audit/pacing", { max_hold_sec: 4.5 });
        const r = res?.report || {};
        const risks = (r.drop_off_risks || []).length;
        const hookTxt = r.hook_ready ? "Hook ✓" : "Hook ⚠";
        const msg = `留存分 ${r.retention_score_0_100 ?? 0}/100 · ASL ${Number(r.avg_shot_len_sec ?? 0).toFixed(1)}s · 防闷风险 ${risks} 处 · ${hookTxt}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, risks > 0 || !r.hook_ready ? "warn" : "ok");
      } catch (err) { showToast(`留存诊断失败：${err}`, "error"); }
      finally { els.btnAuditPacing.disabled = false; }
    });

    els.btnPatternInterrupts?.addEventListener("click", async () => {
      els.btnPatternInterrupts.disabled = true;
      showToast(`正在按 [${selectedGenre}] 注入节奏防闷运镜 / 推镜…`);
      try {
        const res = await rpc("pattern_interrupts", "POST", "/director/pattern-interrupts", {
          genre: selectedGenre,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `节奏防闷完成：升级 ${r.interrupts_added ?? 0} 条长镜头（已动态 ${r.skipped_already_dynamic ?? 0} 条）`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`节奏防闷失败：${err}`, "error"); }
      finally { els.btnPatternInterrupts.disabled = false; }
    });

    els.btnColdOpenHook?.addEventListener("click", async () => {
      els.btnColdOpenHook.disabled = true;
      showToast("正在抽取高能片段前置为 3 秒 Hook（ZoomPunchIn + FlashCut）…");
      try {
        const res = await rpc("cold_open_hook", "POST", "/director/cold-open-hook", {
          hook_sec: 2.0,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        if (r.already_has_hook) {
          showToast("已存在前置高能钩子，已跳过", "info");
        } else {
          showToast(
            `前置高能钩子已插入 (+${Number(r.timeline_shift_sec ?? 0).toFixed(2)}s, FlashCut)`,
            "ok"
          );
        }
        await refreshHealthAudit();
      } catch (err) { showToast(`前置钩子失败：${err}`, "error"); }
      finally { els.btnColdOpenHook.disabled = false; }
    });

    els.btnAuditMix?.addEventListener("click", async () => {
      els.btnAuditMix.disabled = true;
      showToast("正在体检人声 / BGM / SFX 混音平衡与闪避余量…");
      try {
        const res = await rpc("audit_mix", "POST", "/audit/mix", { genre: selectedGenre });
        const r = res?.report || {};
        const warns = (r.warnings || []).length;
        const duckTxt = r.bgm_ducked ? "✓" : "⚠";
        const msg = `混音分 ${r.mix_score_0_100 ?? 0}/100 · 告警 ${warns} · 闪避 ${duckTxt} · 目标 ${r.target_lufs ?? -16} LUFS`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, warns > 0 ? "warn" : "ok");
      } catch (err) { showToast(`混音体检失败：${err}`, "error"); }
      finally { els.btnAuditMix.disabled = false; }
    });

    els.btnAutoMix?.addEventListener("click", async () => {
      els.btnAutoMix.disabled = true;
      showToast(`正在按 [${selectedGenre}] 一键平衡混音（VO精修/闪避/SFX压限）…`);
      try {
        const res = await rpc("auto_mix", "POST", "/director/auto-mix", { genre: selectedGenre });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const fixes = (r.fixes_applied || []).length;
        const msg = `混音自动平衡：${r.before_score ?? 0} → ${r.after_score ?? 0}/100（修复 ${fixes} 项）`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`智能混音失败：${err}`, "error"); }
      finally { els.btnAutoMix.disabled = false; }
    });

    els.btnApplyJCuts?.addEventListener("click", async () => {
      els.btnApplyJCuts.disabled = true;
      showToast(`正在按 [${selectedGenre}] 应用声音先入 (J-Cut)…`);
      try {
        const res = await rpc("apply_j_cuts", "POST", "/director/apply-j-cuts", {
          genre: selectedGenre,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `J-Cut 声音先入：应用 ${r.j_cuts_applied ?? 0} 处（lead=${Number(r.target_lead_sec ?? 0).toFixed(2)}s）`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.j_cuts_applied ?? 0) > 0 ? "ok" : "info");
      } catch (err) { showToast(`J-Cut 应用失败：${err}`, "error"); }
      finally { els.btnApplyJCuts.disabled = false; }
    });

    els.btnSnapDialogueCuts?.addEventListener("click", async () => {
      els.btnSnapDialogueCuts.disabled = true;
      showToast("正在扫描对白静音气口（不切字对齐）…");
      try {
        const res = await rpc("snap_dialogue_cuts", "POST", "/director/snap-dialogue-cuts", {
          noise_db: -34.0,
          min_silence_sec: 0.18,
          max_shift_sec: 0.90,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `气口对齐：调整 ${r.clips_snapped ?? 0}/${r.clips_scanned ?? 0} 段（边界 ${r.boundaries_snapped ?? 0} 处）`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.clips_snapped ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`气口对齐失败：${err}`, "error"); }
      finally { els.btnSnapDialogueCuts.disabled = false; }
    });

    els.btnMusicBreath?.addEventListener("click", async () => {
      els.btnMusicBreath.disabled = true;
      showToast("正在高能切点前注入音乐抽离留白…");
      try {
        const res = await rpc("music_breath", "POST", "/director/music-breath", {
          breath_sec: 0.45,
          drop_db: -26.0,
          max_drops: 2,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `音乐抽离：注入 ${r.dropouts_added ?? 0} 处（${Number(r.breath_sec ?? 0.45).toFixed(2)}s / ${Number(r.drop_db ?? -26).toFixed(0)}dB）`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, (r.dropouts_added ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`音乐抽离失败：${err}`, "error"); }
      finally { els.btnMusicBreath.disabled = false; }
    });

    els.btnEmphasizeSubtitles?.addEventListener("click", async () => {
      els.btnEmphasizeSubtitles.disabled = true;
      showToast(`正在按 [${selectedGenre}] 自动提取字幕焦点词高亮…`);
      try {
        const res = await rpc("emphasize_subtitles", "POST", "/director/emphasize-subtitles", {
          genre: selectedGenre,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `关键词高亮：强调 ${r.emphasized_count ?? 0}/${r.subtitles_scanned ?? 0} 条字幕`;
        if (els.readabilityStatus) {
          els.readabilityStatus.textContent = msg;
          els.readabilityStatus.classList.remove("hidden");
        }
        showToast(msg, (r.emphasized_count ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`关键词高亮失败：${err}`, "error"); }
      finally { els.btnEmphasizeSubtitles.disabled = false; }
    });

    els.btnRiserImpacts?.addEventListener("click", async () => {
      els.btnRiserImpacts.disabled = true;
      showToast(`正在按 [${selectedGenre}] 注入渐强 Riser + 重低音落点…`);
      try {
        const res = await rpc("riser_impacts", "POST", "/director/riser-impacts", {
          genre: selectedGenre,
          max_combos: 2,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `高潮渐强组合：新增 ${r.combos_added ?? 0} 组（Riser + Sub-Drop）`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, (r.combos_added ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`渐强组合注入失败：${err}`, "error"); }
      finally { els.btnRiserImpacts.disabled = false; }
    });

    els.btnClimaxStings?.addEventListener("click", async () => {
      els.btnClimaxStings.disabled = true;
      showToast(`正在按 [${selectedGenre}] 同步注入高潮三联爆发…`);
      try {
        const res = await rpc("climax_stings", "POST", "/director/climax-stings", {
          genre: selectedGenre,
          max_stings: 2,
          include_visual_fx: true,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `高潮三联爆发：新增 ${r.stings_added ?? 0} 组（抽离 ${r.breath_dropouts_added ?? 0} · 音效 ${r.sfx_combos_added ?? 0} · 冲击 ${r.visual_fx_added ?? 0}）`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, (r.stings_added ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`高潮三联注入失败：${err}`, "error"); }
      finally { els.btnClimaxStings.disabled = false; }
    });

    els.btnSpeedRamps?.addEventListener("click", async () => {
      els.btnSpeedRamps.disabled = true;
      showToast(`正在按 [${selectedGenre}] 应用曲线变速卡点…`);
      try {
        const res = await rpc("speed_ramps", "POST", "/director/speed-ramps", {
          genre: selectedGenre,
          max_ramps: 3,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `曲线变速：应用 ${r.ramps_applied ?? 0} 段（跳过对白 ${r.skipped_dialogue ?? 0} · 时长 ${r.total_duration_before_sec ?? 0}s→${r.total_duration_after_sec ?? 0}s）`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.ramps_applied ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`曲线变速应用失败：${err}`, "error"); }
      finally { els.btnSpeedRamps.disabled = false; }
    });

    els.btnSpotVectorSfx?.addEventListener("click", async () => {
      els.btnSpotVectorSfx.disabled = true;
      showToast("正在为矢量包装入场自动点映触感拟音…");
      try {
        const res = await rpc("spot_vector_sfx", "POST", "/director/spot-vector-sfx", {
          min_spacing_sec: 0.8,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `图形拟音点映：新增 ${r.sfx_added ?? 0}/${r.overlays_scanned ?? 0} 处（跳过非拟音 ${r.skipped_non_tactile ?? 0}）`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, (r.sfx_added ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`图形拟音点映失败：${err}`, "error"); }
      finally { els.btnSpotVectorSfx.disabled = false; }
    });

    els.btnPacingCurve?.addEventListener("click", async () => {
      els.btnPacingCurve.disabled = true;
      showToast("正在塑形情绪呼吸曲线（accelerando）…");
      try {
        const res = await rpc("pacing_curve", "POST", "/director/pacing-curve", {
          curve: "accelerando",
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = r.already_applied
          ? "情绪呼吸曲线：已应用过（幂等跳过）"
          : `情绪呼吸曲线：调整 ${r.clips_adjusted ?? 0}/${r.clips_scanned ?? 0} 段（时长 ${r.total_duration_before_sec ?? 0}s→${r.total_duration_after_sec ?? 0}s）`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.clips_adjusted ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`情绪呼吸曲线失败：${err}`, "error"); }
      finally { els.btnPacingCurve.disabled = false; }
    });

    els.btnMasterFinish?.addEventListener("click", async () => {
      els.btnMasterFinish.disabled = true;
      showToast(`正在按 [${selectedGenre}] 执行一键大师母带精修…`);
      try {
        const res = await rpc("master_finish", "POST", "/director/master-finish", {
          genre: selectedGenre,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const pMsg = `大师精修 [${r.genre ?? selectedGenre}]：质检 ${r.before_gate_score ?? 0}→${r.after_gate_score ?? 0} · 节奏 ${r.after_pacing_score ?? 0} · 混音 ${r.after_mix_score ?? 0}`;
        const mMsg = `精修完成：拟音+${r.vector_sfx_added ?? 0} · 高潮+${r.climax_stings_added ?? 0} · 变速+${r.speed_ramps_applied ?? 0} · 曲线${r.pacing_clips_adjusted ?? 0} · 目标 ${r.target_lufs ?? -16} LUFS`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = pMsg;
          els.pacingStatus.classList.remove("hidden");
        }
        if (els.mixStatus) {
          els.mixStatus.textContent = mMsg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(pMsg, (r.after_gate_score ?? 0) >= 95 ? "ok" : "warn");
        await refreshHealthAudit();
      } catch (err) { showToast(`一键大师母带精修失败：${err}`, "error"); }
      finally { els.btnMasterFinish.disabled = false; }
    });

    els.btnPublishReady?.addEventListener("click", async () => {
      els.btnPublishReady.disabled = true;
      showToast("正在运行四维发片就绪体检（质检/节奏/混音/字幕）…");
      try {
        const res = await rpc("publish_ready", "POST", "/audit/publish-ready", {
          genre: selectedGenre,
        });
        const r = res?.report || {};
        const msg = `发片评级 ${r.grade ?? "?"} (${r.overall_score_0_100 ?? 0}/100 · ${r.publish_ready ? "可发布" : "需修复"}) | 质检 ${r.gate_score_0_100 ?? 0} · 节奏 ${r.pacing_score_0_100 ?? 0} · 混音 ${r.mix_score_0_100 ?? 0} · 字幕 ${r.readability_score_0_100 ?? 0}`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, r.grade === "S" ? "ok" : (r.publish_ready ? "warn" : "error"));
      } catch (err) { showToast(`全维度发片体检失败：${err}`, "error"); }
      finally { els.btnPublishReady.disabled = false; }
    });

    els.btnSnapOverlays?.addEventListener("click", async () => {
      els.btnSnapOverlays.disabled = true;
      showToast("正在将包装卡片贴合最近镜头切点并联动拟音…");
      try {
        const res = await rpc("snap_overlays", "POST", "/director/snap-overlays", {
          max_snap_sec: 3.2,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `卡片贴合切点：调整 ${r.overlays_snapped ?? 0}/${r.overlays_scanned ?? 0} 张（联动拟音 ${r.sfx_realigned ?? 0}）`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.overlays_snapped ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`卡片贴合切点失败：${err}`, "error"); }
      finally { els.btnSnapOverlays.disabled = false; }
    });

    els.btnPolishSubtitles?.addEventListener("click", async () => {
      els.btnPolishSubtitles.disabled = true;
      showToast("正在净化字幕繁简/口吃并对齐人声起音…");
      try {
        const res = await rpc("polish_subtitles", "POST", "/director/polish-subtitles", {
          align_to_speech: true,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `字幕净化对齐：净化 ${r.text_cleaned ?? 0} · 词表替换 ${r.glossary_replacements ?? 0} · 气口微调 ${r.timing_nudged ?? 0} · 去重 ${r.clamped_short_or_overlap ?? 0}`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, ((r.text_cleaned ?? 0) + (r.timing_nudged ?? 0)) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`字幕净化与气口对齐失败：${err}`, "error"); }
      finally { els.btnPolishSubtitles.disabled = false; }
    });

    els.btnSmoothSeams?.addEventListener("click", async () => {
      els.btnSmoothSeams.disabled = true;
      showToast(`正在按 [${selectedGenre}] 检测并柔化明暗跳切…`);
      try {
        const res = await rpc("smooth_seams", "POST", "/director/smooth-seams", {
          genre: selectedGenre,
          min_delta_y: 45.0,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `明暗衔接柔化：刺眼切口 ${r.harsh_seams_found ?? 0} · 转场+${r.transitions_added ?? 0} · 亮度微调 ${r.brightness_nudged ?? 0}（跳过 ${r.skipped_existing ?? 0}）`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, ((r.transitions_added ?? 0) + (r.brightness_nudged ?? 0)) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`镜头明暗衔接柔化失败：${err}`, "error"); }
      finally { els.btnSmoothSeams.disabled = false; }
    });

    els.btnDeliveryPack?.addEventListener("click", async () => {
      els.btnDeliveryPack.disabled = true;
      showToast(`正在生成 [${selectedGenre}] 社交成片发布包（封面/字幕/章节/双语标题）…`);
      try {
        const res = await rpc("delivery_pack", "POST", "/director/delivery-pack", {
          genre: selectedGenre,
        });
        const r = res?.report || {};
        const msg = `发布包已生成：评级 ${r.publish_grade ?? "?"} (${r.overall_score_0_100 ?? 0}/100) · 共 ${r.files_written ?? 0} 个文件`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, r.publish_grade === "S" ? "ok" : "warn");
      } catch (err) { showToast(`一键成片发布包失败：${err}`, "error"); }
      finally { els.btnDeliveryPack.disabled = false; }
    });

    els.btnSyncBroll?.addEventListener("click", async () => {
      els.btnSyncBroll.disabled = true;
      showToast("正在按口播/字幕语义重排画面素材…");
      try {
        const res = await rpc("sync_broll", "POST", "/director/sync-broll", {});
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `语义重排画面：分析 ${r.clauses_analyzed ?? 0} 句 · 调整 ${r.clips_realigned ?? 0} 段 · 素材源 ${r.distinct_sources_used ?? 0} 个`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.clips_realigned ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`口播语义重排失败：${err}`, "error"); }
      finally { els.btnSyncBroll.disabled = false; }
    });

    els.btnChapterCards?.addEventListener("click", async () => {
      els.btnChapterCards.disabled = true;
      showToast("正在生成多幕章节条与底部进度轨…");
      try {
        const chaptersRaw = els.dirChapters?.value?.trim() || "";
        const res = await rpc("chapter_cards", "POST", "/director/chapter-cards", {
          chapters: chaptersRaw || null,
          progress_bar: true,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `多幕章节条：${(r.chapters || []).length} 幕 · 章节条 ${r.chapter_bars_written ?? 0} · 进度轨 ${r.progress_bar_added ? "已添加" : "跳过"}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.chapter_bars_written ?? 0) > 0 ? "ok" : "info");
        await refreshHealthAudit();
      } catch (err) { showToast(`多幕章节条失败：${err}`, "error"); }
      finally { els.btnChapterCards.disabled = false; }
    });

    els.btnAuditStory?.addEventListener("click", async () => {
      els.btnAuditStory.disabled = true;
      showToast("正在体检口播/字幕与画面的语义一致性…");
      try {
        const res = await rpc("audit_story", "POST", "/audit/story", {});
        const r = res?.report || {};
        const msg = `语义一致性：${r.story_score_0_100 ?? 0}/100 · 命中 ${r.matched_clauses ?? 0}/${r.clauses_with_visual_cue ?? 0} · 错位 ${(r.mismatches || []).length}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.mismatches || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`图文语义一致性体检失败：${err}`, "error"); }
      finally { els.btnAuditStory.disabled = false; }
    });

    els.btnEndCard?.addEventListener("click", async () => {
      els.btnEndCard.disabled = true;
      showToast("正在添加电影呼吸片尾落版与音乐收尾…");
      try {
        const headline = els.dirQuote?.value?.trim() || "记录每一次出发";
        const res = await rpc("end_card", "POST", "/director/end-card", {
          headline,
          duration_sec: 2.4,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `片尾落版已添加：${r.headline ?? headline} [${Number(r.start_sec ?? 0).toFixed(2)}..${Number(r.end_sec ?? 0).toFixed(2)}s]`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`电影片尾落版失败：${err}`, "error"); }
      finally { els.btnEndCard.disabled = false; }
    });

    els.btnBalanceAmbience?.addEventListener("click", async () => {
      els.btnBalanceAmbience.disabled = true;
      showToast("正在检测现场音 RMS 并智能平衡音量与闪避深度…");
      try {
        const res = await rpc("balance_ambience", "POST", "/director/balance-ambience", {
          target_ambience_db: -24.0,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `现场音平衡：检测 ${r.clips_analyzed ?? 0} 段 · 调节 ${r.clips_leveled ?? 0} 段 · 闪避 ${r.recommended_original_duck_db ?? "—"} dB`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`现场音智能平衡失败：${err}`, "error"); }
      finally { els.btnBalanceAmbience.disabled = false; }
    });

    els.btnAuditOverlays?.addEventListener("click", async () => {
      els.btnAuditOverlays.disabled = true;
      showToast("正在体检视觉图层跨切点、章节偏移与密度…");
      try {
        const res = await rpc("audit_overlays", "POST", "/audit/overlays", {});
        const r = res?.report || {};
        const msg = `视觉图层体检：${r.overlay_score_0_100 ?? 0}/100 · 跨切点 ${r.cross_cut_cards ?? 0} · 章节偏移 ${r.chapter_cut_drifts ?? 0}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`视觉图层切点体检失败：${err}`, "error"); }
      finally { els.btnAuditOverlays.disabled = false; }
    });

    els.btnDodgeSubjects?.addEventListener("click", async () => {
      els.btnDodgeSubjects.disabled = true;
      showToast("正在分析画面视觉焦点并避让主体…");
      try {
        const res = await rpc("dodge_subjects", "POST", "/director/dodge-subjects", {});
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `卡片避让主体：扫描 ${r.overlays_scanned ?? 0} 张 · 移动 ${r.overlays_moved ?? 0} 张`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`卡片智能避让失败：${err}`, "error"); }
      finally { els.btnDodgeSubjects.disabled = false; }
    });

    els.btnFixPhrasing?.addEventListener("click", async () => {
      els.btnFixPhrasing.disabled = true;
      showToast("正在修复悬空动宾断句与过短孤立字幕…");
      try {
        const res = await rpc("fix_phrasing", "POST", "/director/fix-phrasing", {});
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `字幕断句精修：重排 ${r.cues_rebalanced ?? 0} 处 · 评分 ${r.phrasing_score_0_100 ?? 100}/100`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`字幕智能断句精修失败：${err}`, "error"); }
      finally { els.btnFixPhrasing.disabled = false; }
    });

    els.btnFocalKenBurns?.addEventListener("click", async () => {
      els.btnFocalKenBurns.disabled = true;
      showToast("正在计算画面视觉焦点并生成电影推拉镜关键帧…");
      try {
        const res = await rpc("focal_ken_burns", "POST", "/director/focal-ken-burns", {
          max_zoom_scale: 1.08,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `焦点推拉镜：扫描 ${r.clips_scanned ?? 0} 段 · 动画 ${r.clips_animated ?? 0} 段`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`焦点电影推拉镜失败：${err}`, "error"); }
      finally { els.btnFocalKenBurns.disabled = false; }
    });

    els.btnAuditAudioContinuity?.addEventListener("click", async () => {
      els.btnAuditAudioContinuity.disabled = true;
      showToast("正在体检音轨跳变、BGM 淡入淡出与口播重叠…");
      try {
        const res = await rpc("audit_audio_continuity", "POST", "/audit/audio-continuity", {});
        const r = res?.report || {};
        const msg = `音轨衔接体检：${r.continuity_score_0_100 ?? 0}/100 · 跳变 ${r.clip_gain_jumps ?? 0} · BGM淡变 ${r.bgm_fade_issues ?? 0}`;
        if (els.mixStatus) {
          els.mixStatus.textContent = msg;
          els.mixStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`音轨衔接呼吸体检失败：${err}`, "error"); }
      finally { els.btnAuditAudioContinuity.disabled = false; }
    });

    els.btnAuditFraming?.addEventListener("click", async () => {
      els.btnAuditFraming.disabled = true;
      showToast("正在体检边缘闯入干扰、收尾镜头张力与竖屏构图…");
      try {
        const res = await rpc("audit_framing", "POST", "/audit/framing", {});
        const r = res?.report || {};
        const msg = `构图收尾体检：${r.framing_score_0_100 ?? 0}/100 · 边缘闯入 ${r.edge_intrusion_count ?? 0} · 弱收尾 ${r.weak_closing_shot ? "是" : "否"}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`镜头构图与收尾体检失败：${err}`, "error"); }
      finally { els.btnAuditFraming.disabled = false; }
    });

    els.btnClosingHero?.addEventListener("click", async () => {
      els.btnClosingHero.disabled = true;
      showToast("正在检索更高能、无干扰的收尾主景窗口…");
      try {
        const res = await rpc("closing_hero", "POST", "/director/closing-hero", {
          min_hold_sec: 1.8,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = r.upgraded
          ? `收尾主景升格：已升格 (${r.old_score ?? 0}→${r.new_score ?? 0})`
          : `收尾主景升格：已达标 (${r.reason ?? "ok"})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`收尾主景镜头升格失败：${err}`, "error"); }
      finally { els.btnClosingHero.disabled = false; }
    });

    els.btnAuditTransitions?.addEventListener("click", async () => {
      els.btnAuditTransitions.disabled = true;
      showToast("正在体检转场色温冲突、超长溶解与节奏密度…");
      try {
        const res = await rpc("audit_transitions", "POST", "/audit/transitions", {});
        const r = res?.report || {};
        const msg = `转场色温体检：${r.harmony_score_0_100 ?? 0}/100 · 色温冲突 ${r.color_clash_count ?? 0} · 超长 ${r.duration_issues ?? 0}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`转场色温与节奏体检失败：${err}`, "error"); }
      finally { els.btnAuditTransitions.disabled = false; }
    });

    els.btnRebalanceTransitions?.addEventListener("click", async () => {
      els.btnRebalanceTransitions.disabled = true;
      showToast("正在将跨色温叠化升级为黑场呼吸并收紧冗余转场…");
      try {
        const res = await rpc("rebalance_transitions", "POST", "/director/rebalance-transitions", {
          genre: els.dirGenre?.value || "documentary",
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `转场精修：黑场升级 ${r.upgraded_to_burn_black ?? 0} · 裁短 ${r.durations_clamped ?? 0} · 去冗余 ${r.removed_excess ?? 0} (${r.before_score_0_100 ?? 0}→${r.after_score_0_100 ?? 0})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`转场色温与节制精修失败：${err}`, "error"); }
      finally { els.btnRebalanceTransitions.disabled = false; }
    });

    els.btnAuditVisualPacing?.addEventListener("click", async () => {
      els.btnAuditVisualPacing.disabled = true;
      showToast("正在体检同源跳切、超短闪镜与片尾急收…");
      try {
        const res = await rpc("audit_visual_pacing", "POST", "/audit/visual-pacing", {});
        const r = res?.report || {};
        const msg = `视觉节奏体检：${r.visual_pacing_score_0_100 ?? 0}/100 · 跳切 ${r.jump_cut_count ?? 0} · 急收尾 ${r.abrupt_outro ? "是" : "否"}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`镜头视觉跳切与节奏体检失败：${err}`, "error"); }
      finally { els.btnAuditVisualPacing.disabled = false; }
    });

    els.btnOutroHold?.addEventListener("click", async () => {
      els.btnOutroHold.disabled = true;
      showToast("正在追加片尾呼吸留白并延展 BGM/黑场淡出…");
      try {
        const res = await rpc("outro_hold", "POST", "/director/outro-hold", {
          extra_hold_sec: 0.6,
          fade_sec: 1.1,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = r.applied
          ? `片尾呼吸延展：+${r.hold_added_sec ?? 0}s (淡出 ${r.fade_out_sec ?? 0}s)`
          : `片尾呼吸延展：已应用 (${r.reason ?? "ok"})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`片尾黑场呼吸延展失败：${err}`, "error"); }
      finally { els.btnOutroHold.disabled = false; }
    });

    els.btnAuditShotBoundaries?.addEventListener("click", async () => {
      els.btnAuditShotBoundaries.disabled = true;
      showToast("正在扫描片段头尾内嵌硬切（闪头/闪尾）…");
      try {
        const res = await rpc("audit_shot_boundaries", "POST", "/audit/shot-boundaries", {
          threshold: 0.24,
        });
        const r = res?.report || {};
        const msg = `闪头闪尾体检：${r.boundary_score_0_100 ?? 0}/100 · 闪头 ${r.flash_head_count ?? 0} · 闪尾 ${r.flash_tail_count ?? 0}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`片段闪头闪尾体检失败：${err}`, "error"); }
      finally { els.btnAuditShotBoundaries.disabled = false; }
    });

    els.btnCleanBoundaries?.addEventListener("click", async () => {
      els.btnCleanBoundaries.disabled = true;
      showToast("正在零漂移滑移片段入出点避开闪头闪尾…");
      try {
        const res = await rpc("clean_boundaries", "POST", "/director/clean-boundaries", {
          threshold: 0.24,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `闪头闪尾精修：已滑移 ${r.clips_slipped ?? 0} 段 (${r.before_score_0_100 ?? 0}→${r.after_score_0_100 ?? 0})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`镜头闪头闪尾精修失败：${err}`, "error"); }
      finally { els.btnCleanBoundaries.disabled = false; }
    });

    els.btnAuditColor?.addEventListener("click", async () => {
      els.btnAuditColor.disabled = true;
      showToast("正在体检多机位曝光与饱和度一致性…");
      try {
        const res = await rpc("audit_color", "POST", "/audit/color", {});
        const r = res?.report || {};
        const msg = `色彩一致体检：${r.color_score_0_100 ?? 0}/100 · 曝光 ${r.exposure_outliers ?? 0} · 饱和冲突 ${r.saturation_clashes ?? 0}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`全片色彩一致体检失败：${err}`, "error"); }
      finally { els.btnAuditColor.disabled = false; }
    });

    els.btnMatchColor?.addEventListener("click", async () => {
      els.btnMatchColor.disabled = true;
      showToast("正在温和匹配多机位曝光与饱和度（保护暗场层次）…");
      try {
        const res = await rpc("match_color", "POST", "/director/match-color", {
          strength: 0.65,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `色彩匹配：调整 ${r.clips_adjusted ?? 0} 段 (${r.before_score_0_100 ?? 0}→${r.after_score_0_100 ?? 0})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`多机位色彩自动匹配失败：${err}`, "error"); }
      finally { els.btnMatchColor.disabled = false; }
    });

    els.btnAuditBakedText?.addEventListener("click", async () => {
      els.btnAuditBakedText.disabled = true;
      showToast("正在检测素材内嵌字幕与遮挡冲突…");
      try {
        const res = await rpc("audit_baked_text", "POST", "/audit/baked-text", {
          samples_per_clip: 3,
        });
        const r = res?.report || {};
        const msg = `内嵌字幕体检：${r.baked_text_score_0_100 ?? 0}/100 · 检出 ${r.baked_text_clips ?? 0} · 遮挡冲突 ${r.overlay_collisions ?? 0}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`素材内嵌字幕体检失败：${err}`, "error"); }
      finally { els.btnAuditBakedText.disabled = false; }
    });

    els.btnCleanBakedText?.addEventListener("click", async () => {
      els.btnCleanBakedText.disabled = true;
      showToast("正在将含内嵌字幕片段滑移至同素材干净窗口…");
      try {
        const res = await rpc("clean_baked_text", "POST", "/director/clean-baked-text", {
          samples_per_clip: 3,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `内嵌字幕清理：清理 ${r.clips_cleaned ?? 0} 段 (${r.before_score_0_100 ?? 0}→${r.after_score_0_100 ?? 0})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`内嵌字幕避让滑移失败：${err}`, "error"); }
      finally { els.btnCleanBakedText.disabled = false; }
    });

    els.btnAuditEyetrace?.addEventListener("click", async () => {
      els.btnAuditEyetrace.disabled = true;
      showToast("正在体检双人构图裁脸、首帧前景遮挡与跳视…");
      try {
        const res = await rpc("audit_eyetrace", "POST", "/audit/eyetrace", {});
        const r = res?.report || {};
        const msg = `视线构图体检：${r.eyetrace_score_0_100 ?? 0}/100 · 裁脸 ${r.face_edge_clips ?? 0} · 前景遮挡 ${r.opening_foreground_blocks ?? 0} · 跳视 ${r.eyetrace_jumps ?? 0}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`视线与构图体检失败：${err}`, "error"); }
      finally { els.btnAuditEyetrace.disabled = false; }
    });

    els.btnOptimizeEyetrace?.addEventListener("click", async () => {
      els.btnOptimizeEyetrace.disabled = true;
      showToast("正在优化双人同框取景并清理首帧前景遮挡…");
      try {
        const res = await rpc("optimize_eyetrace", "POST", "/director/optimize-eyetrace", {});
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `视线构图精修：优化 ${r.clips_optimized ?? 0} 段 (${r.before_score_0_100 ?? 0}→${r.after_score_0_100 ?? 0})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`双人构图自动精修失败：${err}`, "error"); }
      finally { els.btnOptimizeEyetrace.disabled = false; }
    });

    els.btnAuditSubtitleHygiene?.addEventListener("click", async () => {
      els.btnAuditSubtitleHygiene.disabled = true;
      showToast("正在体检字幕噪词、双字幕撞车与背景眩光…");
      try {
        const res = await rpc("audit_subtitle_hygiene", "POST", "/audit/subtitle-hygiene", {});
        const r = res?.report || {};
        const msg = `字幕卫生 ${r.hygiene_score_0_100 ?? 0}/100 · 噪词 ${r.asr_noise_count ?? 0} · 双字幕 ${r.double_subtitle_count ?? 0} · 眩光 ${r.unscrimmed_glare_count ?? 0}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`字幕卫生眩光体检失败：${err}`, "error"); }
      finally { els.btnAuditSubtitleHygiene.disabled = false; }
    });

    els.btnHealSubtitles?.addEventListener("click", async () => {
      els.btnHealSubtitles.disabled = true;
      showToast("正在净化字幕噪词、消解双字幕并开启眩光护幕…");
      try {
        const res = await rpc("heal_subtitles", "POST", "/director/heal-subtitles", {});
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const scrimText = r.scrim_enabled ? "开" : "关";
        const msg = `字幕精修：清理 ${r.texts_cleaned ?? 0} · 去重 ${r.duplicate_subs_suppressed ?? 0} · 护幕 ${scrimText} (${r.before_score_0_100 ?? 0}→${r.after_score_0_100 ?? 0})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`字幕净化底幕精修失败：${err}`, "error"); }
      finally { els.btnHealSubtitles.disabled = false; }
    });

    els.btnAuditBlankFrames?.addEventListener("click", async () => {
      els.btnAuditBlankFrames.disabled = true;
      showToast("正在体检死黑空帧、黑场片头与黑场片尾…");
      try {
        const res = await rpc("audit_blank_frames", "POST", "/audit/blank-frames", {});
        const r = res?.report || {};
        const msg = `黑场体检 ${r.blank_frame_score_0_100 ?? 0}/100 · 死黑 ${r.dead_black_clips ?? 0} · 黑头 ${r.blank_leader_clips ?? 0} · 黑尾 ${r.blank_tail_clips ?? 0}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`黑场空帧死帧体检失败：${err}`, "error"); }
      finally { els.btnAuditBlankFrames.disabled = false; }
    });

    els.btnCleanBlanks?.addEventListener("click", async () => {
      els.btnCleanBlanks.disabled = true;
      showToast("正在自动裁修、重定位或移除死黑空帧片段…");
      try {
        const res = await rpc("clean_blanks", "POST", "/director/clean-blanks", {});
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `黑场清理：裁修 ${r.clips_trimmed ?? 0} · 重定位 ${r.clips_relocated ?? 0} · 移除 ${r.clips_removed ?? 0} (${r.before_score_0_100 ?? 0}→${r.after_score_0_100 ?? 0})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`黑场死帧自动清理失败：${err}`, "error"); }
      finally { els.btnCleanBlanks.disabled = false; }
    });

    els.btnAuditSpeechCuts?.addEventListener("click", async () => {
      els.btnAuditSpeechCuts.disabled = true;
      showToast("正在体检人声切字、尾音截断与片尾收束…");
      try {
        const res = await rpc("audit_speech_cuts", "POST", "/audit/speech-cuts", {});
        const r = res?.report || {};
        const msg = `人声切字 ${r.speech_cut_score_0_100 ?? 0}/100 · 开头 ${r.truncated_heads ?? 0} · 结尾 ${r.truncated_tails ?? 0} · 片尾 ${r.abrupt_outro ? "截断" : "完整"}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`人声切字尾音体检失败：${err}`, "error"); }
      finally { els.btnAuditSpeechCuts.disabled = false; }
    });

    els.btnCleanSpeechCuts?.addEventListener("click", async () => {
      els.btnCleanSpeechCuts.disabled = true;
      showToast("正在将切字边界对齐至干净气口停顿…");
      try {
        const res = await rpc("clean_speech_cuts", "POST", "/director/clean-speech-cuts", {});
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `气口精修：开头 ${r.heads_cleaned ?? 0} · 结尾 ${r.tails_cleaned ?? 0} · 片尾 ${r.outro_cleaned ?? 0} (${r.before_score_0_100 ?? 0}→${r.after_score_0_100 ?? 0})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`人声气口断字精修失败：${err}`, "error"); }
      finally { els.btnCleanSpeechCuts.disabled = false; }
    });

    els.btnAuditTitleFraming?.addEventListener("click", async () => {
      els.btnAuditTitleFraming.disabled = true;
      showToast("正在体检宽屏标题卡在竖屏裁切下的完整性…");
      try {
        const res = await rpc("audit_title_framing", "POST", "/audit/title-framing", {});
        const r = res?.report || {};
        const msg = `标题卡构图 ${r.title_framing_score_0_100 ?? 0}/100 · 裁切 ${r.clipped_title_count ?? 0}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`宽屏字幕卡裁切体检失败：${err}`, "error"); }
      finally { els.btnAuditTitleFraming.disabled = false; }
    });

    els.btnFixTitleFraming?.addEventListener("click", async () => {
      els.btnFixTitleFraming.disabled = true;
      showToast("正在将裁切的宽屏标题卡切换为模糊留边完整呈现…");
      try {
        const res = await rpc("fix_title_framing", "POST", "/director/fix-title-framing", {});
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `标题卡留边精修：修复 ${r.clips_fixed ?? 0} (${r.before_score_0_100 ?? 0}→${r.after_score_0_100 ?? 0})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`标题卡完整留边精修失败：${err}`, "error"); }
      finally { els.btnFixTitleFraming.disabled = false; }
    });

    els.btnAuditDialogueOverlaps?.addEventListener("click", async () => {
      els.btnAuditDialogueOverlaps.disabled = true;
      showToast("正在体检 J/L 切边界的对话叠音与串话…");
      try {
        const res = await rpc("audit_dialogue_overlaps", "POST", "/audit/dialogue-overlaps", {});
        const r = res?.report || {};
        const msg = `对话叠音 ${r.overlap_score_0_100 ?? 0}/100 · J切 ${r.j_cut_clashes ?? 0} · L切 ${r.l_cut_clashes ?? 0}`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, (r.issues || []).length === 0 ? "ok" : "warn");
      } catch (err) { showToast(`对话叠音串话体检失败：${err}`, "error"); }
      finally { els.btnAuditDialogueOverlaps.disabled = false; }
    });

    els.btnCleanDialogueOverlaps?.addEventListener("click", async () => {
      els.btnCleanDialogueOverlaps.disabled = true;
      showToast("正在收紧冲突的 J/L 切叠音时长…");
      try {
        const res = await rpc("clean_dialogue_overlaps", "POST", "/director/clean-dialogue-overlaps", {});
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        const msg = `叠音精修：J切 ${r.j_cuts_trimmed ?? 0} · L切 ${r.l_cuts_trimmed ?? 0} (${r.before_score_0_100 ?? 0}→${r.after_score_0_100 ?? 0})`;
        if (els.pacingStatus) {
          els.pacingStatus.textContent = msg;
          els.pacingStatus.classList.remove("hidden");
        }
        showToast(msg, "ok");
        await refreshHealthAudit();
      } catch (err) { showToast(`J/L切叠音自动精修失败：${err}`, "error"); }
      finally { els.btnCleanDialogueOverlaps.disabled = false; }
    });

    els.btnAutoChapters?.addEventListener("click", async () => {
      els.btnAutoChapters.disabled = true;
      showToast("正在自动推导章节标记与 ChapterBar…");
      try {
        const res = await rpc("auto_chapters", "POST", "/director/auto-chapters", {
          chapter_bar: true,
          max_chapters: 6,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        const r = res?.report || {};
        if (els.chaptersPreview && r.chapters_text) {
          els.chaptersPreview.textContent = r.chapters_text;
          els.chaptersPreview.classList.remove("hidden");
        }
        showToast(
          `已生成 ${r.chapters_added ?? 0} 个章节（新增标记 ${r.markers_added ?? 0}，ChapterBar ${r.chapter_bars_added ?? 0}）`,
          "ok"
        );
        await refreshHealthAudit();
      } catch (err) { showToast(`自动章节失败：${err}`, "error"); }
      finally { els.btnAutoChapters.disabled = false; }
    });

    els.btnExportStoryboard?.addEventListener("click", async () => {
      els.btnExportStoryboard.disabled = true;
      showToast("正在生成多镜头分镜表 (PNG + Markdown)…");
      try {
        const res = await rpc("export_storyboard", "POST", "/export/storyboard", {
          cols: 4,
          tile_width: 280,
        });
        if (res?.preview_url && els.storyboardPreviewImg && els.storyboardPreviewWrap) {
          els.storyboardPreviewImg.src = `${res.preview_url}&t=${Date.now()}`;
          els.storyboardPreviewWrap.classList.remove("hidden");
        }
        const r = res?.report || {};
        showToast(`分镜表已生成（${r.shot_count ?? 0} 镜头，${r.cols ?? 4}×${r.rows ?? 1}）`, "ok");
      } catch (err) { showToast(`分镜表生成失败：${err}`, "error"); }
      finally { els.btnExportStoryboard.disabled = false; }
    });

    els.btnDirEnhance?.addEventListener("click", async () => {
      els.btnDirEnhance.disabled = true;
      const preset = els.dirVoicePreset?.value || "broadcast-warm";
      showToast(`正在执行广播级人声精修（${preset}）…`);
      try {
        const res = await rpc("director_enhance_speech", "POST", "/director/enhance-speech", { preset });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        showToast(`人声精修完成：${res?.report?.preset || preset} (${Number(res?.report?.duration_sec || 0).toFixed(2)}s)`, "ok");
      } catch (err) { showToast(`人声精修失败：${err}`, "error"); }
      finally { els.btnDirEnhance.disabled = false; }
    });

    els.btnExportFcpxml?.addEventListener("click", async () => {
      els.btnExportFcpxml.disabled = true;
      try {
        const res = await rpc("export_nle", "POST", "/export/nle", { format: "fcpxml" });
        showToast(`FCPXML 1.10 已导出：${res?.output_path || "-"}`, "ok");
      } catch (err) { showToast(`导出 FCPXML 失败：${err}`, "error"); }
      finally { els.btnExportFcpxml.disabled = false; }
    });

    els.btnExportEdl?.addEventListener("click", async () => {
      els.btnExportEdl.disabled = true;
      try {
        const res = await rpc("export_nle", "POST", "/export/nle", { format: "edl" });
        showToast(`CMX 3600 EDL 已导出：${res?.output_path || "-"}`, "ok");
      } catch (err) { showToast(`导出 EDL 失败：${err}`, "error"); }
      finally { els.btnExportEdl.disabled = false; }
    });

    els.btnExportBatch?.addEventListener("click", async () => {
      els.btnExportBatch.disabled = true;
      showToast("正在批量导出 16:9 + 9:16（含自动竖屏构图与 -16 LUFS）…");
      try {
        const res = await rpc("export_batch", "POST", "/export/batch", {
          presets: ["16x9", "9x16"],
          crf: 22,
          preset: "veryfast",
          target_lufs: -16.0,
        });
        showToast(`多画幅批量导出完成：共 ${res?.exports?.length || 0} 个成片`, "ok");
      } catch (err) { showToast(`批量导出失败：${err}`, "error"); }
      finally { els.btnExportBatch.disabled = false; }
    });

    els.btnGenThumb?.addEventListener("click", async () => {
      els.btnGenThumb.disabled = true;
      showToast("正在从干净原片评分选帧并合成渐变封面…");
      try {
        const res = await rpc("generate_thumbnail", "POST", "/media/thumbnail", {
          headline: els.thumbHeadline?.value?.trim() || "精选纪实",
          subheadline: els.thumbSubheadline?.value?.trim() || "",
          badge: els.thumbBadge?.value?.trim() || "",
          layout: els.thumbLayout?.value || "bottom_center",
        });
        if (res?.preview_url && els.thumbPreviewImg) {
          els.thumbPreviewImg.src = `${res.preview_url}&_ts=${Date.now()}`;
          els.thumbPreviewImg.classList.remove("hidden");
        }
        showToast(`封面已生成 (t=${Number(res?.report?.selected_time_sec || 0).toFixed(2)}s)`, "ok");
      } catch (err) { showToast(`封面生成失败：${err}`, "error"); }
      finally { els.btnGenThumb.disabled = false; }
    });

    els.btnApplyBrandKit?.addEventListener("click", async () => {
      els.btnApplyBrandKit.disabled = true;
      showToast(`正在应用 [${selectedGenre}] 品牌套件…`);
      try {
        const res = await rpc("apply_brand_kit", "POST", "/director/brand-kit", {
          genre: selectedGenre,
          brand_name: els.brandNameInput?.value?.trim() || null,
          badge_corner: "top-right",
          room_tone: true,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        await refreshHealthAudit();
        const r = res?.report || {};
        showToast(`已应用品牌套件：${r.look ?? "-"}（水印 ${r.badge_added ? "已添加" : "无"}）`, "ok");
      } catch (err) { showToast(`品牌套件失败：${err}`, "error"); }
      finally { els.btnApplyBrandKit.disabled = false; }
    });

    els.btnExportGif?.addEventListener("click", async () => {
      els.btnExportGif.disabled = true;
      showToast("正在导出 palettegen 社媒 GIF 动图…");
      try {
        const res = await rpc("export_social_gif", "POST", "/media/export-gif", {
          duration_sec: 3.0,
          width: 480,
          fps: 12,
        });
        if (res?.preview_url && els.gifPreviewImg && els.gifPreviewWrap) {
          els.gifPreviewImg.src = `${res.preview_url}&t=${Date.now()}`;
          els.gifPreviewWrap.classList.remove("hidden");
        }
        const r = res?.report || {};
        const kb = (Number(r.size_bytes || 0) / 1024).toFixed(0);
        showToast(`已导出社媒 GIF（${r.width ?? 480}px, ${kb} KB）`, "ok");
      } catch (err) { showToast(`导出 GIF 失败：${err}`, "error"); }
      finally { els.btnExportGif.disabled = false; }
    });

    els.btnEdgeSafe?.addEventListener("click", async () => {
      els.btnEdgeSafe.disabled = true;
      showToast("正在检查边缘贴边镜头并升级 BlurFill…");
      try {
        const res = await rpc("edge_safe_reframe", "POST", "/director/edge-safe-reframe", {
          threshold: 0.85,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, false);
        await refreshHealthAudit();
        const n = Number(res?.upgraded_clips || 0);
        showToast(
          n > 0 ? `已将 ${n} 个贴边竖屏镜头升级为 BlurFill` : "未发现需要升级的贴边竖屏镜头",
          "ok"
        );
      } catch (err) { showToast(`边缘安全修复失败：${err}`, "error"); }
      finally { els.btnEdgeSafe.disabled = false; }
    });

    els.btnExtractShorts?.addEventListener("click", async () => {
      els.btnExtractShorts.disabled = true;
      showToast("正在分析音频能量并提取 9:16 高光切片…");
      try {
        const res = await rpc("extract_shorts", "POST", "/director/extract-shorts", {
          min_dur_sec: 3.0,
          max_dur_sec: 15.0,
          max_clips: 3,
          auto_asr: Boolean(els.shortsAutoAsr?.checked),
        });
        const cands = res?.report?.candidates || [];
        if (els.shortsResults) {
          els.shortsResults.innerHTML = "";
          if (cands.length === 0) {
            const empty = document.createElement("div");
            empty.className = "muted mono";
            empty.textContent = "未发现可用切片候选";
            els.shortsResults.appendChild(empty);
          } else {
            for (const c of cands) {
              const row = document.createElement("button");
              row.type = "button";
              row.className = "short-row";
              row.textContent = `#${c.rank} · ${Number(c.start_sec).toFixed(2)}s–${Number(c.end_sec).toFixed(2)}s · E=${Number(c.energy_score).toFixed(2)}`;
              row.title = c.suggested_title || "点击跳转播放头";
              row.addEventListener("click", () => seekTo(Number(c.start_sec || 0), true));
              els.shortsResults.appendChild(row);
            }
          }
        }
        showToast(`已提取 ${cands.length} 个高光切片候选`, "ok");
      } catch (err) { showToast(`切片提取失败：${err}`, "error"); }
      finally { els.btnExtractShorts.disabled = false; }
    });

    async function refreshAssetLibrary() {
      if (!els.libList) return;
      try {
        const res = await rpc("list_library", "GET", "/library", null);
        renderAssetLibrary(res?.entries || []);
      } catch (err) {
        els.libList.textContent = `加载素材库失败：${err}`;
      }
    }

    function renderAssetLibrary(entries) {
      if (!els.libList) return;
      els.libList.innerHTML = "";
      if (!entries || entries.length === 0) {
        const empty = document.createElement("div");
        empty.className = "muted mono";
        empty.textContent = "暂无已登记链接（支持 Douyin / Bilibili / YouTube 自动识别 Work ID 去重）";
        els.libList.appendChild(empty);
        return;
      }
      for (const e of entries) {
        const row = document.createElement("div");
        row.className = "lib-row";
        const top = document.createElement("div");
        top.className = "lib-row-top";
        const plat = document.createElement("span");
        plat.className = "pill-mini lib-plat";
        plat.textContent = `${e.platform || "other"}`;
        const wid = document.createElement("span");
        wid.className = "mono lib-id";
        wid.textContent = e.canonical_work_id || e.id || "-";
        top.appendChild(plat);
        top.appendChild(wid);
        const title = document.createElement("div");
        title.className = "lib-title";
        title.textContent = e.title || e.source_url || "-";
        row.appendChild(top);
        row.appendChild(title);
        els.libList.appendChild(row);
      }
    }

    els.btnLibAdd?.addEventListener("click", async () => {
      const url = els.libUrl?.value?.trim() || "";
      if (!url) { showToast("请先粘贴视频链接", "error"); return; }
      els.btnLibAdd.disabled = true;
      try {
        const res = await rpc("register_library_link", "POST", "/library/register", {
          url,
          title: els.libTitle?.value?.trim() || null,
        });
        renderAssetLibrary(res?.entries || []);
        const rep = res?.report || {};
        if (rep.deduped) {
          showToast(`检测到重复素材（${rep.canonical_work_id}），已合并跳过`, "info");
        } else {
          showToast(`已登记：${rep.canonical_work_id}`, "ok");
        }
      } catch (err) { showToast(`登记失败：${err}`, "error"); }
      finally { els.btnLibAdd.disabled = false; }
    });

    els.btnMakeProxies?.addEventListener("click", async () => {
      els.btnMakeProxies.disabled = true;
      if (els.proxyStatus) els.proxyStatus.textContent = "正在生成 640p 代理…";
      try {
        const res = await rpc("make_proxies", "POST", "/media/make-proxies", { max_width: 640 });
        const rep = res?.report || {};
        const items = rep.items || [];
        const hits = items.filter((x) => x.cache_hit).length;
        if (els.proxyStatus) {
          els.proxyStatus.textContent = `已完成 ${items.length} 个片段代理（缓存命中 ${hits}）`;
        }
        showToast(`代理生成完成：${items.length} 个片段（缓存 ${hits}）`, "ok");
      } catch (err) {
        if (els.proxyStatus) els.proxyStatus.textContent = `失败：${err}`;
        showToast(`代理生成失败：${err}`, "error");
      } finally {
        els.btnMakeProxies.disabled = false;
      }
    });

    els.btnDetectBars?.addEventListener("click", async () => {
      els.btnDetectBars.disabled = true;
      if (els.barsStatus) els.barsStatus.textContent = "正在使用 FFmpeg cropdetect 扫描黑边/竖边…";
      try {
        const res = await rpc("detect_bars", "POST", "/media/detect-bars", { sample_sec: 4.0 });
        const items = res?.items || [];
        const flagged = items.filter((x) => x.has_pillarbox || x.has_letterbox);
        if (els.barsStatus) {
          if (items.length === 0) {
            els.barsStatus.textContent = "时间线暂无视频素材";
          } else if (flagged.length === 0) {
            els.barsStatus.textContent = `已扫描 ${items.length} 个素材：均为满画幅，无黑边/竖边`;
          } else {
            els.barsStatus.textContent = flagged
              .map((x) => {
                const name = String(x.path || "").split(/[\\/]/).pop();
                const tag = x.has_pillarbox ? "竖边" : "黑边";
                return `⚠ ${name} (${tag}, crop=${x.recommended_crop || "-"})`;
              })
              .join("；");
          }
        }
        showToast(
          flagged.length > 0
            ? `发现 ${flagged.length}/${items.length} 个素材含黑边/竖边`
            : `扫描 ${items.length} 个素材：无黑边/竖边`,
          flagged.length > 0 ? "warn" : "ok"
        );
      } catch (err) {
        if (els.barsStatus) els.barsStatus.textContent = `失败：${err}`;
        showToast(`黑边检测失败：${err}`, "error");
      } finally {
        els.btnDetectBars.disabled = false;
      }
    });

    els.btnDetectText?.addEventListener("click", async () => {
      els.btnDetectText.disabled = true;
      if (els.textDetectStatus) els.textDetectStatus.textContent = "正在扫描素材下方区域内嵌字幕/角标…";
      try {
        const res = await rpc("detect_text", "POST", "/media/detect-text", { samples: 4 });
        const items = res?.items || [];
        const flagged = items.filter((x) => x.likely_has_baked_text);
        if (els.textDetectStatus) {
          if (items.length === 0) {
            els.textDetectStatus.textContent = "时间线暂无视频素材";
          } else if (flagged.length === 0) {
            els.textDetectStatus.textContent = `已扫描 ${items.length} 个素材：均无内嵌字幕/角标`;
          } else {
            els.textDetectStatus.textContent = flagged
              .map((x) => {
                const name = String(x.path || "").split(/[\\/]/).pop();
                return `⚠ ${name} (${x.dominant_zone || "text"}, conf=${Number(x.confidence || 0).toFixed(2)})`;
              })
              .join(" · ");
          }
        }
        showToast(
          flagged.length === 0
            ? `内嵌字幕扫描完成：${items.length} 个素材均干净`
            : `内嵌字幕扫描发现 ${flagged.length} 个风险素材`,
          flagged.length === 0 ? "ok" : "warn"
        );
      } catch (err) {
        if (els.textDetectStatus) els.textDetectStatus.textContent = `扫描失败：${err}`;
        showToast(`内嵌字幕扫描失败：${err}`, "error");
      } finally {
        els.btnDetectText.disabled = false;
      }
    });

    els.btnExportPublish?.addEventListener("click", async () => {
      els.btnExportPublish.disabled = true;
      try {
        const res = await rpc("export_publish", "POST", "/export/publish", {});
        if (els.chaptersPreview && res?.chapters_text) {
          els.chaptersPreview.textContent = res.chapters_text;
          els.chaptersPreview.classList.remove("hidden");
        }
        showToast("发布包已导出（SRT + VTT + 章节文本）", "ok");
      } catch (err) { showToast(`导出发布包失败：${err}`, "error"); }
      finally { els.btnExportPublish.disabled = false; }
    });

    els.btnTrRefresh?.addEventListener("click", refreshTranscript);
    els.btnTrTrim?.addEventListener("click", async () => {
      els.btnTrTrim.disabled = true;
      showToast("正在自动去除口癖与过长气口停顿…");
      try {
        const res = await rpc("transcript_trim_fillers", "POST", "/transcript/trim-fillers", {
          min_pause_sec: 0.35,
          max_pause_sec: 0.40,
          breath_pad_sec: 0.14,
        });
        if (res?.snapshot) applySnapshot(res.snapshot, true);
        deletedTokenIds.clear();
        if (res?.transcript) renderTranscriptTokens(res.transcript);
        showToast(`去气口完成：移除 ${res?.report?.fillers_removed ?? 0} 个口癖，压缩 ${res?.report?.pauses_trimmed ?? 0} 处停顿`, "ok");
      } catch (err) { showToast(`去气口失败：${err}`, "error"); }
      finally { els.btnTrTrim.disabled = false; }
    });
    els.btnTrApply?.addEventListener("click", async () => {
      if (deletedTokenIds.size === 0) return;
      els.btnTrApply.disabled = true;
      showToast("正在应用文字剪辑删除…");
      try {
        const res = await rpc("transcript_apply", "POST", "/transcript/apply", {
          min_pause_sec: 0.35,
          remove_fillers: false,
          max_pause_sec: null,
          delete_ids: Array.from(deletedTokenIds),
        });
        if (res?.snapshot) applySnapshot(res.snapshot, true);
        deletedTokenIds.clear();
        if (res?.transcript) renderTranscriptTokens(res.transcript);
        showToast(`文字剪辑完成：时长 ${Number(res?.report?.original_duration_sec || 0).toFixed(2)}s → ${Number(res?.report?.new_duration_sec || 0).toFixed(2)}s`, "ok");
      } catch (err) { showToast(`文字剪辑失败：${err}`, "error"); }
      finally { els.btnTrApply.disabled = deletedTokenIds.size === 0; }
    });

    els.btnHealth?.addEventListener("click", () => {
      if (!els.healthPopover) return;
      renderHealthPopover();
      els.healthPopover.classList.toggle("hidden");
    });

    els.btnExport.addEventListener("click", async () => {
      els.btnExport.disabled = true;
      const targetLufs = Number(els.exportLufs?.value || -16);
      const hwAccel = Boolean(els.exportHwAccel?.checked);
      showToast(`正在导出 MP4 成片 (${targetLufs} LUFS${hwAccel ? " · HW" : ""})…`);
      try {
        const res = await rpc("export_mp4", "POST", "/export", invoke ? { outputPath: null, targetLufs, hwAccel } : { output_path: null, target_lufs: targetLufs, hw_accel: hwAccel });
        showToast(`导出成功 (${res.backend_used || "ffmpeg"})：${res.output_path}`, "ok");
      } catch (err) {
        showToast(`导出失败：${err}`, "error");
      } finally {
        els.btnExport.disabled = false;
      }
    });
    els.modeLive.addEventListener("click", () => setPreviewMode("live"));
    els.modeGpu.addEventListener("click", () => setPreviewMode("gpu"));
    els.masterVolume.addEventListener("input", () => {
      masterVolume = Number(els.masterVolume.value) || 0;
      syncVideoElement(masterTimeSec, isPlaying, false);
      syncAudioElements(masterTimeSec, isPlaying);
    });
    els.timelineZoom.addEventListener("input", () => {
      pxPerSec = Number(els.timelineZoom.value) || 80;
      renderTimeline();
    });

    // Import form
    els.importForm.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      const raw = els.importPath.value.trim();
      if (!raw) return;
      const target = els.importTarget.value;
      try {
        const report = await invoke("import_media_paths", { paths: [raw], target: target === "auto" ? null : target });
        els.importPath.value = "";
        handleImportReport(report);
      } catch (err) {
        showToast(`导入失败：${err}`, "error");
      }
    });
    els.btnDemoClip.addEventListener("click", triggerDemoClip);
    els.btnEmptyDemo.addEventListener("click", triggerDemoClip);

    // Quick subtitle
    els.quickSubForm.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      const text = els.quickSubText.value.trim();
      if (!text) return;
      const startSec = masterTimeSec;
      const endSec = Math.max(startSec + 0.5, startSec + 2.5);
      await callAndRefresh("add_quick_subtitle", {
        startSec, endSec, text,
        style: els.quickSubStyle.value,
        position: els.quickSubPos.value,
        animation: els.quickSubAnim?.value || "karaoke_pop",
      });
      els.quickSubText.value = "";
      showToast("已添加字幕", "ok");
    });

    // Transitions & FX chips
    document.querySelectorAll("[data-tr]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const clips = snap?.inspection?.video_clips || [];
        if (clips.length < 2) {
          showToast("需要至少 2 段视频才能添加转场", "error");
          return;
        }
        await callAndRefresh("add_quick_transition", { afterClipIndex: 0, kind: btn.dataset.tr, durationSec: 0.4 });
        showToast(`已添加转场 ${btn.dataset.tr}`, "ok");
      });
    });
    document.querySelectorAll("[data-fx]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        await callAndRefresh("add_quick_effect", { kind: btn.dataset.fx, startSec: masterTimeSec, durationSec: 0.25 });
        showToast(`已添加特效 ${btn.dataset.fx}`, "ok");
      });
    });

    // Director macro form
    els.macroForm.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      const name = els.macroKind.value;
      const a1 = els.macroArg1.value.trim() || null;
      const a2 = els.macroArg2.value.trim() || null;
      await callAndRefresh("apply_director_macro", {
        name,
        atSec: masterTimeSec,
        startSec: masterTimeSec,
        endSec: masterTimeSec + 3.0,
        sender: name === "drama.wechat_reveal" ? a1 : null,
        text: name === "drama.wechat_reveal" ? a2 : a1,
        character: name === "drama.character_intro" ? a1 : null,
        role: name === "drama.character_intro" ? a2 : null,
      });
      showToast(`已应用宏 ${name}`, "ok");
    });

    // Marker form
    els.markerForm.addEventListener("submit", async (ev) => {
      ev.preventDefault();
      const label = els.markerLabel.value.trim();
      if (!label) return;
      await callAndRefresh("add_marker", {
        timeSec: Number(els.markerTime.value) || masterTimeSec,
        label,
        color: els.markerColor.value || null,
        note: els.markerNote.value.trim() || null,
      });
      els.markerLabel.value = "";
      els.markerNote.value = "";
      showToast("已留标记给 AI", "ok");
    });

    // Keyboard shortcuts
    window.addEventListener("keydown", (ev) => {
      const tag = document.activeElement?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (ev.code === "Space") {
        ev.preventDefault();
        isPlaying ? pauseAllPlayback() : startPlayback();
      } else if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "z") {
        ev.preventDefault();
        callAndRefresh("undo_project");
      } else if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "y") {
        ev.preventDefault();
        callAndRefresh("redo_project");
      } else if (ev.key.toLowerCase() === "s") {
        ev.preventDefault();
        callAndRefresh("split_at_playhead");
      } else if (ev.key.toLowerCase() === "m") {
        ev.preventDefault();
        els.btnQuickMarker.click();
      } else if (ev.key === "ArrowLeft") {
        ev.preventDefault();
        pauseAllPlayback();
        seekTo(masterTimeSec - 1 / fpsValue(), true);
      } else if (ev.key === "ArrowRight") {
        ev.preventDefault();
        pauseAllPlayback();
        seekTo(masterTimeSec + 1 / fpsValue(), true);
      } else if ((ev.key === "Delete" || ev.key === "Backspace") && selectedId) {
        ev.preventDefault();
        const cmd = selectedKind === "marker" ? "remove_marker" : "remove_item";
        const id = selectedId;
        selectedId = null; selectedKind = null;
        callAndRefresh(cmd, { id });
      }
    });

    // Tauri events
    if (listen) {
      await listen("preview-updated", (event) => applySnapshot(event.payload, false));
      await listen("drag-hover", (event) => {
        const { active, count } = event.payload || {};
        els.dropOverlay.classList.toggle("hidden", !active);
        if (active && count > 0) {
          els.dropSubtitle.textContent = `松开导入 ${count} 个文件 — 支持 MP4 / MOV / WAV / MP3 / LUT(.cube) / SRT`;
        }
      });
      await listen("import-result", (event) => handleImportReport(event.payload));
    }

    if (invoke) {
      const initial = await invoke("get_session_snapshot");
      applySnapshot(initial, true);
    } else if (bridgeUrl) {
      try {
        const initial = await rpc("get_session_snapshot", "GET", "/state", null);
        applySnapshot(initial, true);
      } catch (err) {
        showToast(`连接本地预览桥失败：${err}`, "error");
      }
    }
    async function refreshHwStatus() {
      if (!els.hwStatusPill) return;
      try {
        const res = await rpc("get_system_hw", "GET", "/system/hw", null);
        const encs = res?.encoders || [];
        const preferred = encs.find((e) => e.available && e.codec_name !== "libx264")
          || encs.find((e) => e.available);
        if (preferred) {
          els.hwStatusPill.textContent = `HW: ${preferred.codec_name}`;
          els.hwStatusPill.className = preferred.codec_name !== "libx264" ? "badge badge-human" : "badge badge-neutral";
          els.hwStatusPill.title = encs.map((e) => `${e.codec_name}: ${e.available ? "ready" : "unavailable"} (${e.detail})`).join("\n");
        }
      } catch {
        els.hwStatusPill.textContent = "HW: -";
      }
    }

    refreshProviders();
    refreshHwStatus();
    requestAnimationFrame(rafLoop);
  }

  window.addEventListener("DOMContentLoaded", init);
})();
