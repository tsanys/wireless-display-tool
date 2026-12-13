---
name: WDT
description: Pair a laptop with a TV through a calm, readable AV control surface.
colors:
  graphite-base: "#1F2123"
  graphite-panel: "#2B2E31"
  graphite-raised: "#363A3E"
  graphite-border: "#44484D"
  warm-primary-text: "#E7E4DE"
  warm-secondary-text: "#A9A7A2"
  metadata-muted: "#8A8C8F"
  copper-action: "#C27A45"
  copper-hover: "#D18B55"
  copper-pressed: "#A8653A"
  focus-ring: "#C27A45"
  on-copper: "#1F2123"
  patina-connected: "#6F9C8A"
  patina-surface: "#2A3A34"
  on-patina: "#1F2123"
  warning: "#D9A441"
  danger: "#D8645A"
  danger-surface: "#3A2523"
  qr-paper: "#FFFFFF"
typography:
  display:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"Segoe UI\", system-ui, sans-serif"
    fontSize: "clamp(29px, 3.2vw, 39px)"
    fontWeight: 680
    lineHeight: 1.14
    letterSpacing: "-0.035em"
  headline:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"Segoe UI\", system-ui, sans-serif"
    fontSize: "21px"
    fontWeight: 680
    lineHeight: 1.3
    letterSpacing: "-0.03em"
  title:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"Segoe UI\", system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 650
    lineHeight: 1.4
  body:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"Segoe UI\", system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 400
    lineHeight: 1.5
  label:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"Segoe UI\", system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 650
    lineHeight: 1.4
  pairing-code:
    fontFamily: "-apple-system, BlinkMacSystemFont, \"Segoe UI\", system-ui, sans-serif"
    fontSize: "clamp(44px, 6vw, 68px)"
    fontWeight: 650
    lineHeight: 1.04
    letterSpacing: "0.075em"
rounded:
  xs: "3px"
  sm: "5px"
  md: "6px"
  lg: "8px"
components:
  button-primary:
    backgroundColor: "{colors.copper-action}"
    textColor: "{colors.on-copper}"
    typography: "{typography.label}"
    rounded: "{rounded.md}"
    padding: "0 17px"
    height: "48px"
  button-secondary:
    backgroundColor: "transparent"
    textColor: "{colors.warm-primary-text}"
    typography: "{typography.label}"
    rounded: "{rounded.md}"
    padding: "0 17px"
    height: "48px"
  input-field:
    backgroundColor: "{colors.graphite-base}"
    textColor: "{colors.warm-primary-text}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    padding: "8px 11px"
    height: "44px"
  pairing-card:
    backgroundColor: "{colors.graphite-panel}"
    textColor: "{colors.warm-primary-text}"
    rounded: "{rounded.lg}"
    padding: "clamp(19px, 3vw, 34px)"
---

# Design System: WDT

## Overview

**Creative North Star: "The AV Patch Panel"**

WDT presents a practical connection task as a clear signal path: laptop, receiver, display, and audio route. The interface feels like a well-made piece of AV equipment in a dim living room: quiet graphite controls, direct labels, and color reserved for the action, connection, or attention state it identifies.

The sender keeps the pairing code and TV discovery together, with display and audio choices close by. Android TV uses the same material and color roles with larger type and remote-friendly targets. The interface favors real device state and recovery guidance over decorative diagrams.

**Key Characteristics:**
- Dark graphite surfaces with warm, legible text.
- Copper identifies the primary action and keyboard or D-pad focus.
- Patina identifies an active connection.
- Flat regions are separated with borders and small surface shifts.

## Colors

Graphite carries the workspace; copper, patina, amber, and red each have a single state or interaction role.

### Primary
- **Worn Copper**: Reserve for the primary action and the visible keyboard or D-pad focus ring. Use the darker graphite text token on filled copper controls.

### Secondary
- **Soft Patina**: Use for connected state indicators and connected badges, paired with the dark patina surface.
- **Muted Amber**: Use for connecting or attention states.
- **Oxide Red**: Use for failures and disconnect states, with its dark surface for callouts.

### Neutral
- **Graphite Base**: Main canvas, fixed action dock, and select field background.
- **Graphite Panel**: Cards, side settings panel, and device surfaces.
- **Raised Graphite**: Selected controls, hover surfaces, and nested information blocks.
- **Graphite Divider**: Structural borders and separators.
- **Warm Chalk**: Primary text across the sender and TV receiver.
- **Ash Text**: Secondary descriptions and supporting instructions.
- **Stone Metadata**: Small metadata and captions only; avoid it for ordinary body text on the panel surface.
- **QR Paper**: The QR code's scan field remains white so the code remains reliably scannable.

**The Single-Job Color Rule.** Copper marks action and focus; patina marks a connected state. Warning and danger colors identify their respective states. Keep those jobs separate.

**The Contrast Rule.** Keep ordinary text at a 4.5:1 contrast ratio or better against its surface. Use the muted metadata color only for captions where its contrast is sufficient.

## Typography

**Display Font:** Platform UI sans (`-apple-system`, `BlinkMacSystemFont`, `Segoe UI`, `system-ui`, sans-serif)
**Body Font:** Platform UI sans; Android TV uses the system sans face.
**Label/Mono Font:** Platform UI sans with tabular figures for pairing codes; diagnostics use a system monospace stack.

**Character:** Compact and direct on desktop, with clear numeric alignment for codes and session values. On TV, platform text scales up for viewing distance and remote navigation.

### Hierarchy
- **Display** (weight 680, responsive 29–39px, line-height 1.14): Sender task heading.
- **Headline** (weight 660–680, 20–21px, line-height about 1.3): Main section headings and settings panel title.
- **Title** (weight 630–700, 13–18px on sender, 24–32sp on TV controls and headings): Control labels, device names, and TV setup sections.
- **Body** (weight 400, 14–15px on sender, at least 24sp for TV instructions, line-height 1.5): Instructions and explanatory copy.
- **Label** (weight 600–700, 11–13px on sender): Compact field labels and supporting metadata; TV labels use the larger remote-readable scale.
- **Pairing code** (weight 650, responsive 42–68px on sender, tabular numerals, 0.075em tracking): Six-digit code shown to the TV user.

**The Distance-First TV Rule.** Keep Android TV body instructions at 24sp or larger and headings at 32sp or larger. Desktop sizing follows the denser laptop workspace.

## Layout

The sender uses a two-column workspace on wide windows: pairing, discovery, and session summary occupy the main column; display, audio, and advanced controls sit in a narrower settings rail. At 960px and below the rail stacks after the main task area. At 620px and below the pairing code and QR stack, the session summary becomes two columns, and the persistent action dock spans the viewport. A smaller 380px breakpoint tightens header and summary copy. The main task stays above a fixed start/stop dock.

Android TV uses a fullscreen setup surface with a large instruction and pairing region beside a scrollable connection panel when space allows. The layout stacks on narrower TV windows while retaining readable instructions and accessible remote focus. Use at least 48dp for focus/touch targets. Keep content scrollable rather than clipping it.

## Elevation & Depth

The system is flat. It uses no drop shadows, gradients, or colored glow. Borders and small graphite surface changes distinguish cards and selected controls; the copper outline identifies focus. The QR scan area is the one functional white surface.

**The Flat Surface Rule.** Separate regions with surface tone and border; do not add decorative depth effects.

## Shapes

Controls and cards use restrained rounded corners from 5px to 8px. Inputs and selectors use a 6px radius; major cards use 8px; smaller notices and code blocks use 5px. Thin graphite borders define edges without turning every item into a separate card. The WDT mark pairs a simple display outline with copper signal arcs inside a graphite tile. TV selectors keep a generous rectangular hit area suited to directional movement.

## Components

### Buttons
- **Shape:** Compact rounded rectangle (6px) on desktop; broad focusable target on Android TV.
- **Primary:** One persistent start/stop action per view. The enabled start action uses copper with graphite text and a 48px minimum height on desktop; TV actions use large remote-readable sizing.
- **Hover / Focus:** Hover shifts copper to its lighter token. Keyboard or D-pad focus uses a 3px copper outline with a 2px offset and a 1.03 scale increase.
- **Secondary:** Transparent background, graphite border, and warm primary text. Destructive actions use red with a dark red surface.
- **Disabled:** Raised graphite surface and secondary text; disabled controls do not imitate the enabled copper action.

### Cards / Containers
- **Corner Style:** 6px for compact choices and 8px for main panels.
- **Background:** Graphite panel for pairing and settings; raised graphite for selected or nested content.
- **Shadow Strategy:** None; boundaries come from tone and border.
- **Border:** Thin graphite divider; selected sender device rows remain neutral rather than receiving a new accent.
- **Internal Padding:** Responsive on the pairing card; 18–24dp for TV panels and 19–34px on the sender card.

### Inputs / Fields
- **Style:** Graphite base fill, graphite border, warm primary text, 6px radius, and at least 44px height on desktop.
- **Focus:** 3px copper outline with a 2px offset and 1.03 scale.
- **Error / Disabled:** Disabled fields use raised graphite and secondary text. Error states pair red with explicit recovery copy.

### Status Indicators
- **Style:** A small dot or concise badge paired with a readable state label.
- **State:** Patina for connected, amber for connecting or attention, red for failure. Copper is reserved for action and focus.

### Pairing Ticket
The code is the focal content of this card. Keep its six digits large and tabular, explain where the user enters it, and preserve a white QR scan field around a graphite QR pattern.

## Do's and Don'ts

### Do:
- **Do** use the supplied graphite, copper, patina, warning, and danger tokens for their established roles.
- **Do** keep one copper primary action per view and label the action in plain language.
- **Do** make D-pad focus visible from a sofa with a 3px copper ring, 2px offset, and 1.03 scale.
- **Do** preserve the QR code's white scanning field and graphite pattern.
- **Do** provide status text alongside color indicators.

### Don't:
- **Don't** use copper to indicate a connection state or patina as a focus ring.
- **Don't** introduce additional decorative accent colors, gradients, glow, or colored shadows.
- **Don't** use pure black as a surface or pure white as ordinary text.
- **Don't** use the muted metadata token for ordinary text where it misses the required contrast.
- **Don't** reduce TV body instructions below 24sp or TV headings below 32sp.

## Asset provenance

Source and export history for icon assets is tracked in
[`docs/ASSET_PROVENANCE.md`](docs/ASSET_PROVENANCE.md). The current desktop
raster exports still need their generator and exact export command recorded.
