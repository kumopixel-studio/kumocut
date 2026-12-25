# Asset Licensing Policy (`ASSETS_LICENSE.md`)

`kumocut` strictly separates **source code licensing** (MIT) from **media asset licensing**.

## 1. Official Repository & Starter Packs

Any media asset committed to this repository or distributed in official `kumocut` starter packs MUST be freely redistributable and compatible with open-source distribution:

- **Sound effects (SFX) / audio**: **CC0-1.0** (Public Domain Dedication) or original procedurally synthesized DSP output created by `kumocut-assets::synth`.
- **Fonts**: **OFL-1.1** (SIL Open Font License) or **Apache-2.0**.
- **Color LUTs & shaders**: **CC0-1.0** or **MIT** (such as original `.cube` LUTs and MIT-licensed `gl-transitions` ports).

## 2. Prohibited in This Repository

Do **NOT** commit, mirror, or bundle any non-redistributable or restricted third-party media into this repository or official releases, including:

- Sonniss `#GameAudioGDC` bundles (free for commercial media production, **but redistribution in software/asset packs and AI training are strictly prohibited**).
- Pixabay / Mixkit audio or template packs (no standalone redistribution).
- Proprietary or paid commercial SFX, BGM, LUT, or font packages (including fonts with non-OSI custom commercial licenses).
- Brand-trademarked system sounds/ringtones (e.g., iPhone default ringtones, station jingles).

## 3. Bring Your Own Assets (BYOA)

Users who legally possess external sound libraries may import them **strictly locally** on their own machines:

```bash
kumocut asset import ./my-local-sfx \
  --catalog ./local-packs/catalog.json \
  --pack-id sonniss-gdc-2026 \
  --license proprietary-no-ai-train
```

`kumocut-assets` records machine-enforced metadata on every catalog entry:

- `redistribute_allowed`: `false` for `proprietary-rf`, `proprietary-no-ai-train`, and `unknown`.
- `ai_train_allowed`: `false` for `proprietary-no-ai-train` and `unknown`.

AI agents and export tooling can filter queries with `--redistribute-only` and `--ai-train-only` to enforce compliance automatically.
