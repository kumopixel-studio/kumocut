---
name: kumocut
description: Use kumocut (CLI or MCP) as an AI video director: analyze videos with storyboard + offline GPU Whisper ASR, edit declarative timelines with real CC0/BYOA SFX, visually verify contact sheets, audit audio headroom, and collaborate live with humans in the Tauri 60fps NLE window.
---

# kumocut AI Director Playbook

Never "blind edit" a video without first understanding its actual shots, dialogue, and baked-in subtitles.

## Mandatory 6-Step Director Workflow

1. **Understand the source video BEFORE cutting**
   - CLI: `kumocut --json analyze <media> --out-dir <dir> --max-shots 24 --language zh --asr-model base`
   - MCP: `video_analyze`
   - If no local Whisper model is present yet, run `kumocut asr download-model --model base` (MCP: `asr_download_model`).
   - Open the generated **`storyboard.jpg`** with your vision tool and read **`dossier.json`** (`shots`, `transcript`, `silent_spans`, `likely_has_baked_subtitles`, `director_notes`).
   - **Rule**: Only write titles, popups, captions, or callouts grounded in the ACTUAL footage and transcript. Never invent unrelated character names or fake dialogue.
   - **Rule**: If `likely_has_baked_subtitles` is `true`, place any added hook titles or captions at `top` or `center` so they never collide with existing burned-in subtitles.

2. **Load real CC0 SFX (avoid electronic synth tones for final cuts)**
   - CLI: `kumocut --json asset fetch-cc0-starter ./local-packs/cc0-sfx`
   - MCP: `asset_fetch_cc0_starter`
   - For external libraries (e.g., user-downloaded Sonniss `#GameAudioGDC`), import locally with `asset split-variations` + `asset import --license proprietary-no-ai-train` (never commit them to Git).
   - Always search `catalog.json` via `asset search` / `asset_search` and read `analysis.hit_point_sec`.

3. **Assemble the timeline & check human markers**
   - Initialize (`short-drama-9x16`, `landscape-16x9`, or `square-1x1`) and inspect (`inspect` / `timeline_inspect`) to see any human-authored `markers` left from the Tauri preview window.
   - Add clips (`add-clip` / `timeline_add_clip`), split at punchy beats (`split`), trim cleanly (`in_sec`/`out_sec`), and add transitions (`add-transition` across 18 MIT-ported styles).
   - Align every SFX by `hit_point_sec` so impact peaks land on exact action/cut frames.
   - Add sidechain ducking (`add-ducking`) whenever BGM plays under speech.
   - Use director macros (`drama.slap_combo`, `drama.flashback`, `drama.cliffhanger_freeze`, `drama.wechat_reveal`, `drama.character_intro`) **only when justified by the actual scene**.

4. **Check live collaborative UI sync**
   - Every timeline mutation notifies the running `kumocut-ui` window via `<project>.preview.json` (`ui_control_url`). Humans can scrub at 60fps with real audio, trim clips, drag SFX blocks, or leave director markers that appear immediately on your next `timeline_inspect`.

5. **Render, visually verify, and audit audio**
   - Render: `kumocut --json render <project> --out <output.mp4>` (`render_video`).
   - Visual self-check: `kumocut --json preview contact-sheet <output.mp4> --out <grid.jpg> --cols 4 --rows 3` (`preview_contact_sheet`). Inspect `grid.jpg` directly with vision to verify framing, text legibility, transitions, and no subtitle collisions.
   - Audio self-check: `kumocut --json audit audio <output.mp4>` (`audit_audio`). Confirm **`clipping_warning: false`** and balanced `mean_volume_db` (around `-18` to `-12 dB`). Lower main clip volume (e.g. `0.8`) or SFX gain if peaking too hot.

6. **Iterate safely**
   - Every edit records an undo snapshot in `<project>.history.json`. Revert mistakes via `timeline undo` / `timeline_undo`.

## Asset Compliance Rule

- Never commit or redistribute external non-CC0 assets (`redistribute_allowed: false`).
- Never feed assets marked `ai_train_allowed: false` into AI training pipelines.
