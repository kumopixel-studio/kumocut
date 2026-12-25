---
name: kumocut
description: Use kumocut (CLI or MCP) to inspect media, edit declarative JSON timelines, align SFX by hit_point_sec, render videos, inspect contact-sheet grids, and audit audio.
---

# kumocut Agent Skill

`kumocut` is an AI-Native video editing engine designed for agent workflows. Always prefer `--json` output in CLI mode, or invoke the corresponding tool through `kumocut mcp`.

## Core Workflow

1. **Probe raw media first**
   - CLI: `kumocut --json probe <media>`
   - MCP: `media_probe`
   - Always check `duration_sec`, `width`, `height`, `fps`, and `has_audio` before placing clips.

2. **Initialize a project**
   - Presets: `short-drama-9x16` (`1080x1920`), `landscape-16x9` (`1920x1080`), `square-1x1` (`1080x1080`).
   - CLI: `kumocut --json init <project.timeline.json> --name "<title>" --preset short-drama-9x16`
   - MCP: `project_init`

3. **Assemble video & inspect timeline state**
   - Add clips with `timeline add-clip` / `timeline_add_clip`.
   - Split clips for punchy pacing with `timeline split` / `timeline_split_clip`.
   - Call `inspect` / `timeline_inspect` after edits to obtain short IDs (`v1`, `v2`, `sfx1`, `sub1`, `fx1`), computed timeline ranges, and validation warnings.

4. **Search license-safe assets & align SFX by `hit_point_sec`**
   - Query `asset search` / `asset_search`. Pass `--redistribute-only` or `--ai-train-only` whenever output assets or pipelines require strict compliance.
   - Read `analysis.hit_point_sec` from the search result and pass it to `--hit-point` / `hit_point_sec` when calling `timeline add-sfx` / `timeline_add_sfx`.
   - `kumocut` automatically shifts the SFX placement earlier so the energy peak lands squarely on `at_sec` (and trims leading audio if `hit_point_sec > at_sec`).

5. **Add subtitles & visual effects**
   - Wrap emphasized words in `**double asterisks**` inside subtitle text (e.g., `"You **knew** all along!"`) to trigger accent color + scale pop styling in ASS output.
   - Use `flash-white`, `shake`, `fade-in`, and `fade-out` sparingly at emotional beats and cuts.
   - Optionally attach a `.cube` LUT via `timeline set-lut` / `timeline_set_lut` (e.g. `packs/starter-cc0/luts/warm_memory.cube`).

6. **Render, visually verify, and audit audio**
   - Render: `kumocut --json render <project> --out <output.mp4>` (`render_video`).
   - Visual self-check (low token cost): `kumocut --json preview contact-sheet <output.mp4> --out <grid.jpg> --cols 4 --rows 3` (`preview_contact_sheet`). Open the resulting JPEG with your vision tool to verify framing, effects, LUT tone, and subtitle legibility.
   - Audio self-check: `kumocut --json audit audio <output.mp4>` (`audit_audio`). Check `clipping_warning`, `too_quiet_warning`, and `silent_spans`.

7. **Iterate safely**
   - Every mutation records an undo snapshot in `<project>.history.json`.
   - Revert mistakes with `timeline undo` / `timeline_undo` and re-apply with `timeline redo` / `timeline_redo`.
   - Remove unwanted elements by short ID via `timeline remove` / `timeline_remove`.

## Compliance Reminder

- Never upload or redistribute external non-CC0 assets (`redistribute_allowed: false`) inside shared repos or tools.
- Never feed assets marked `ai_train_allowed: false` into model training pipelines.
