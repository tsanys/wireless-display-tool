# Asset provenance

This file records the source and generation history that can be established
from the repository. Unknown origin is called out explicitly instead of being
inferred from visual similarity.

## Sender app icons

| Asset | Role | Provenance | Status |
|---|---|---|---|
| `sender-app/src/assets/wdt-mark.svg` | First-party WDT mark used by the sender UI | Source SVG added with the UI revamp in commit `641a8b8` | Source is in the repository |
| `sender-app/src-tauri/icons/32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.icns`, `icon.ico` | Desktop bundle icons referenced by `sender-app/src-tauri/tauri.conf.json` | Icon files were added or replaced in the same UI revamp commit as `wdt-mark.svg` | Likely related source is known, but generator, version, and exact command were not recorded; deterministic provenance remains incomplete |
| Other files under `sender-app/src-tauri/icons/` | Platform-size variants not referenced by the current desktop bundle configuration | Present in the repository; no generation record found | Not part of the current desktop bundle icon list; origin should be recorded before another platform ships them |
| `receiver-app/app/src/main/res/drawable/ic_wdt_mark.xml` | Android TV in-app mark | Repository-owned Android VectorDrawable source | Vector source, not a raster export |

The Tauri configuration currently references the five desktop icon files in
the second row. The UI revamp commit also updated a larger set of platform
variants, but it does not document the export tool or its version. Do not
describe those raster exports as reproducibly generated until that command is
captured or the icons are regenerated from the checked-in SVG.

## Excluded starter assets

`sender-app/src/assets/tauri.svg`, `typescript.svg`, and `vite.svg` are starter
artwork. They are not referenced by the sender UI and are not configured as
bundle icons.
