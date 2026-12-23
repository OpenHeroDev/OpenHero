# Scaleform and ActionScript host interface specification

This document specifies the host runtime contracts that SWTOR's Scaleform GFx / ActionScript 2 user interface movies expect from an engine implementation such as OpenHero. The machine-readable version of this specification lives in `docs/scaleform-interface-spec.json`.

## Runtime environment and font assets

The shipped HUD movies target Scaleform GFx 4.1.19 compatibility and execute ActionScript 2 bytecode.

- The host registers `gfxfontlib.swf` as the default font library name and loads SWTOR's font archive from `/gfx/fonts/swtor_fonts.gfx`.
- When a text field requests an unavailable device font, the host falls back to `SWTOREuro`.
- External image lookups support `.dds`, `.pvr`, and `.tga` textures.
- Space combat overlays load `/gfx/gfx_production/bwaui_space_overlay.gfx` and `/gfx/gfx_production/bwaui_space_overlay_foreground.gfx`.

## Image protocol and render targets

ActionScript loads dynamic icons, portraits, and live map textures through the `img://` protocol.

- The URL grammar is `img://<path>[:<width>,<height>]`.
- When the optional `:<width>,<height>` suffix is omitted, the default image size is 52 by 52 pixels.
- Path keys are normalized by replacing backslashes with forward slashes and converting ASCII lowercase letters (`a` through `z`) to uppercase (`A` through `Z`).
- Three built-in render targets use fixed default dimensions when the URL does not override them: `rtt_worldmap` defaults to 1024 by 1024 pixels, `rtt_smallmap` defaults to 256 by 256 pixels, and `rtt_minimap` defaults to 256 by 256 pixels. All three use BGRA8 pixel format.
- Any other path starting with `rtt_` resolves as a dynamic engine render target rather than a static archive texture.

## Text localization

Text fields may contain `loc:` localization keys that the host translates before display.

- The host scans text field strings for the `loc:` prefix and parses the numeric string identifier.
- When no string table name is provided in the key, the host looks up the identifier in the `"scaleform"` string table.
- If the requested string table is not yet loaded in memory, the host loads the table on demand and substitutes the localized string into the text field.

## ExternalInterface and fscommand contracts

ActionScript communicates with the host engine through `ExternalInterface.call` and `fscommand`.

- `ExternalInterface.call` dispatches dynamically by method name (such as `cmd*` commands and `gets*` queries). The host marshals `boolean`, `id`, `number`, `string`, and array arguments, and it returns `integer`, `float`, `id`, `boolean`, or `string` scalar values (plus arrays where expected by ActionScript).
- `fscommand("setLanguage", arg)` updates the active localization language.
- `fscommand("setVarAndCache", arg)` splits its argument string on `;;` into a variable path, a type tag, and a value. When the type tag is `"number"`, the host parses the value as a floating-point number. The host then writes the variable onto the movie and caches it.
- Any other `fscommand` is passed to the host's general command handler.

## Host functions registered on `_root`

Every standard UI movie expects 13 host-provided functions on `_root`. Once all 13 functions are bound, the host invokes `_root.onCustomFunctionsReady()` so ActionScript can finish initialization. The nameplate movie additionally expects `_root.setNameplatesScreenScale` on its `_root`.

| ActionScript path | Parameters | Return type | Behavior |
| --- | --- | --- | --- |
| `_root.getTimerExt` | None | `Number` | Returns high-resolution elapsed time since movie initialization. |
| `_root.updateIconsRound` | None (the container is `this`) | `Boolean` | Projects and gutters circular minimap icons using the container and icon properties listed below. |
| `_root.localizeStringWithTokens` | `tableName: String`, `locIndex: Integer`, `...tokens: String` | `String` | Looks up a localized string and expands grammar-aware token placeholders. |
| `_root.verifyEmailFormat` | `email: String` | `Boolean` | Validates the input string against the regular expression `.+@.+\..+`. |
| `_root.decodeHyperlink` | `encoded: String` | `String` | Decodes a chat or UI hyperlink payload. |
| `_root.decodeHyperlinkAux` | `encoded: String` | `String` | Decodes auxiliary hyperlink metadata. |
| `_root.decodeHyperlinkFormat` | `encoded: String` | `String` | Decodes formatted hyperlink display text. |
| `_root.profileExist` | `profileName: String` | `Boolean` | Returns whether a named GUI profile exists. |
| `_root.enumerateProfiles` | None | `Array<String>` | Returns all shipped and user-saved GUI profile names. |
| `_root.setGUIOption` | `bucket: String`, `option: String`, `value: Boolean\|Number\|String` | `void` | Updates a single option in the active GUI profile and notifies ActionScript via `onGUIOptionChanged`. |
| `_root.saveGUIProfile` | `profileName: String` | `Boolean` | Saves the active GUI profile XML to the user profile directory. |
| `_root.loadGUIProfile` | `profileName: String` | `Boolean` | Loads a named GUI profile XML and applies its options. |
| `_root.deleteGUIProfile` | `profileName: String` | `Boolean` | Deletes a named user GUI profile XML file. |
| `_root.setNameplatesScreenScale` | `scale: Number` | `void` | Updates the screen-space scale factor for floating nameplates (nameplate movie only). |

### Contract for `_root.updateIconsRound`

`MapContainer.setupCustomFunctions` copies `_root.updateIconsRound` onto `MapContainer.prototype`. `MapContainer.updateIcons` then calls it as a method with no arguments, so the container is `this`. `updateIcons` runs every tick through `OnTickCallBackManager` until the call returns exactly `true`. The movie's own stand-in on the prototype returns `true`. A host should return `true` once it has placed the icons. OpenHero returns `false` while the container has no bounds yet, so the tick keeps running until `setBounds` arrives.

The minimap container takes its world rectangle only from `setBounds`. The `Map` window calls it from the invoke `setMinimapBounds(minX, maxX, minZ, maxZ)`, passing the values on as `setBounds(minX, minZ, maxX, maxZ)`. The invoke `onSetMiniMapBounds(minX, minZ, maxX, maxZ)` only stores the rectangle on `MapDataProvider`, and the container reads that copy once, when it loads. The container's `m_maxNumberOfIconsToGutter` starts at 0 and follows the GUI option `GUI_MiniMapGutterIconLimit`.

When the host's function runs, it interacts with the following ActionScript properties and callbacks.

- **Container properties read.** `m_distanceSortedMapIconIDList`, `m_questIconIDMap`, `m_mapIconIDMap`, `m_centerPoint`, `m_scaledWidth`, `m_scaledHeight`, `m_xRange`, `m_yRange`, `m_minX`, `m_minY`, `m_clipRadiusSquared`, `m_maxNumberOfIconsToGutter`, and `m_edgeRadius`.
- **Per-icon properties read or written.** `m_isFiltered`, `m_worldPositionX`, `m_worldPositionY`, `m_isOnScreen`, `m_position`, `m_movieClip`, `m_arrowIfOffScreen`, `m_isInGutter`, `m_shouldRotate`, and `m_rotation`.
- **Per-icon callbacks invoked.** `onReturnToScreen`, `onLeaveScreen`, `onEnterGutter`, and `onLeaveGutter`.

### Character list values

`createCharacterButtons` reads 17 values for each character, one after another in a single list. They are the name, the number, whether the character is in the Republic, the planet, the origin story's icon, the level, the "Level n Style" line, refundable, boosted, needs a new name, origin server, active, character type, preferred difficulty, pending, season character, and the origin's name. Only the search box uses the last one. A missing value shifts every character after the first.

## GUI profile XML storage

Interface layouts are stored as XML files in both the shipped archives and the user's local settings folder.

- User-saved profiles live as `.xml` files under `\settings\GUIProfiles\`.
- Shipped profiles live under `/gfx/profiles/` and are listed in `/gfx/profiles/defaultProfiles.xml` using a `<GUIProfiles>` root element with `<Profile Filename="..." DisplayName="..."/>` children.
- Profile version migration rules live in `/gfx/profiles/gui_profile_versions.xml` using a `<GUIProfileVersions>` root element with `<Version>` children carrying `Type`, `RequiredChangeValue`, and `Value` attributes.
- Individual profile files use a `<GUIProfile Version="...">` root element, with option elements carrying `Type` and `Value` attributes.
- Option updates broadcast to ActionScript through `onGUIOptionChanged`.

## Floating nameplates and 3D UI quads

- **Floating nameplates.** The nameplate system reads six distance and scale configuration settings: `NameplateMinimumDistance`, `NameplateMaximumDistance`, `NameplateMinimumScale`, `NameplateMaximumScale`, `NameplateScaleModifier`, and `NameplateDepth`. It drives the nameplate movie through `createNameplate`, `destroyNameplate`, `clear`, and `getMovieClip`.
- **World-space 3D UI quads.** In-world Flash quads expose eight scene node properties: `gfxMovieName` (string), `cameraFacing` (bool), `cameraOriented` (bool), `quadDiffuseColor` (color), `quadScale` (float), `edgeAA` (bool), `strokeStyle` (enum/string), and `curvePixelError` (float).
