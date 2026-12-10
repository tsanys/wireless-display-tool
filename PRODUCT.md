# Product

<!-- impeccable:product-schema 1 -->

## Platform

adaptive

## Users

People who want to show a laptop screen on an Android TV or Google TV on their local network.

## Product Purpose

WDT sends a laptop's screen and optional system audio to a nearby TV. Success means users can find the TV, pair the devices, and start sharing without deploying a service or moving media through the cloud.

## Positioning

WDT pairs through a six-digit session code, discovers receivers on the LAN, and sends media directly between laptop and TV with WebRTC P2P.

## Operating Context

The user opens Sender on macOS or Windows and Receiver on Android TV or Google TV. Both devices need to be on the same local network. The sender discovers TVs automatically; QR and manual connection details support fallback and troubleshooting. Setup and playback are controlled with a laptop interface or a TV remote.

## Capabilities and Constraints

- Sender is a Tauri desktop app for macOS and Windows; Receiver is a native Android TV / Google TV app.
- Screen video and optional system audio travel directly over the local network. The sender embeds signaling; no cloud account or deployed service is required.
- Receiver discovery uses mDNS/NSD. A six-digit pairing code is generated per sender session and is not advertised over mDNS.
- Supported controls include mirror mode, available displays, four audio routes, video resolution, frame rate, and quality presets. Extended display is experimental and capability-gated.
- The interface ships in English and Indonesian and follows the system locale.
- macOS may require Screen Recording permission and network access. Windows may require private-network firewall access.
- A local diagnostic export is available and excludes pairing tokens, IP addresses, and credentials.
- Windows runtime behavior and accessibility with TalkBack are not yet hardware-verified.

## Brand Commitments

WDT's dark-first visual system uses the user-specified Tembaga palette. Copper marks primary action and focus; patina marks connected state; warning and danger remain status colors. Follow the supplied color tokens, D-pad focus, typography, and surface rules in the redesign.

## Evidence on Hand

- Product and workflow facts: `README.md`.
- Sender implementation: `sender-app/`.
- Android TV receiver implementation: `receiver-app/`.
- Current user-provided WDT Tembaga palette and anti-slop direction: this session.

## Product Principles

- Keep setup centered on finding a receiver and completing pairing.
- Make connection state and the next action clear on both laptop and TV.
- Keep media local and pairing details private.
- Keep advanced controls available without crowding the basic pairing task.
- Make the interface usable with both desktop input and a TV remote.

## Accessibility & Inclusion

The Android TV interface must work with D-pad navigation and legible TV-distance text. Desktop controls must remain keyboard-accessible and adapt to narrow windows.
