---
version: 1
slug: "sender-app-index-html"
primary_target: "sender-app/index.html"
related_targets: ["receiver-app/app/src/main/res/layout/activity_main.xml"]
---

# WDT UI/UX revamp

## Direction contract

**Scope** — Sender desktop workspace and Android TV receiver setup/session surfaces. Both sides help someone put a laptop screen on a TV over the same local network.

**THESIS** — Make pairing and the next action the interface. Replace simulated signal diagrams and nested dashboard cards with an AV input panel whose labels, routes, and states all come from real devices and controls.

**OWN-WORLD** — Dark graphite surfaces in a dim living room. Flat borders separate working regions. Copper marks the primary action and keyboard/D-pad focus; patina marks an active connection; amber and red mark real attention states. Typography uses platform UI faces and tabular figures for pairing codes.

**STORY** — Sender opens with a readable six-digit code and actual receiver discovery. The user selects a TV, checks display and audio routing, then starts sharing. Receiver searches for the laptop, accepts the same code, and explains what to do when discovery or connection fails.

**FIRST VIEWPORT** — On wide sender windows, pairing identity and receiver availability occupy the main column while display/audio controls remain in a compact side column. The selected TV and session settings sit above one persistent start/stop action. Narrow windows stack these in task order. The TV screen keeps a short instruction block beside a large, scrollable connection panel; D-pad focus is unmistakable at every width.

**FORM** — An AV patch panel: explicit source, destination, display, and audio routes grouped by the decision they support. Form 7 of 7 grounded directions; seed `c83f9cfa`.

**FINISH** — unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance.

## Tembaga tokens

| Role | Token | Value |
|---|---|---|
| Main background | `--bg` | `#1F2123` |
| Surface 1 | `--surface-1` | `#2B2E31` |
| Surface 2 | `--surface-2` | `#363A3E` |
| Border | `--border` | `#44484D` |
| Primary text | `--text-primary` | `#E7E4DE` |
| Secondary text | `--text-secondary` | `#A9A7A2` |
| Muted metadata | `--text-muted` | `#8A8C8F` |
| Copper action/focus | `--copper` | `#C27A45` |
| Copper hover | `--copper-hover` | `#D18B55` |
| Copper pressed | `--copper-pressed` | `#A8653A` |
| Text on copper | `--on-copper` | `#1F2123` |
| Patina status | `--patina` | `#6F9C8A` |
| Patina status surface | `--patina-soft` | `#2A3A34` |
| Text on patina | `--on-patina` | `#1F2123` |
| Warning | `--warning` | `#D9A441` |
| Danger | `--danger` | `#D8645A` |
| Danger surface | `--danger-soft` | `#3A2523` |

Copper is never a status color and patina is never a focus color. No gradients, glow, or colored shadows. Primary buttons use copper with on-copper text; each screen has one primary action. Status uses color plus a word or icon. Keep small text at 4.5:1 or better. Avoid the muted token for normal-size body text on surfaces where it does not reach that contrast.

## Surface behavior

- Sender preserves the pairing code, QR, discovery list, display selection, four audio routes, quality settings, diagnostics, and English/Indonesian UI.
- Receiver preserves mDNS discovery, six-digit pairing, manual fallback, TV naming, low-latency option, session overlay, and disconnect confirmation.
- Empty discovery explains that Sender must be open on the same local network. Errors name a recovery action. Connected status uses patina; warning and failure use their own roles.
- Desktop supports a narrow Tauri window by stacking the work areas. TV controls support remote navigation, use large legible type, and expose a copper 3–4px D-pad focus ring with a 2px visual gap and 1.03 scale.
- Body text on TV is at least 24sp; TV headings are at least 32sp. Touch/focus targets are at least 48dp.
- The optional warm light desktop theme is not part of this pass.
