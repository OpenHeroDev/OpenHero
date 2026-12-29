# User Interface and Flash Runtime Contract

This specification defines the observable ActionScript, URL protocol, localization, GUI profile, nameplate, and 3D UI quad contracts required to host Star Wars: The Old Republic interface movies in OpenHero. Its machine-readable companion lives in `ui-interface-spec.json`.

## Flash Runtime and Font Loading

The HUD and menu movies target Scaleform GFx 4.1.19 compatibility with ActionScript 2 (while ActionScript 3 support is optional for future movies). Multithreaded movie loading is controlled by `UseScaleformMTLoader`.

- The default font library symbol name is `gfxfontlib.swf`.
- The shipped font archive is loaded from `/gfx/fonts/swtor_fonts.gfx`.
- The fallback font name is `SWTOREuro`.
- When a movie finishes loading, the host notifies game scripts via `_SF_GFx_onLoaded` and tracks drag state through `_isDragging`.
- Once all 13 standard `_root` native functions are bound on a movie, the host invokes `_root.onCustomFunctionsReady()`.

## Image Protocol and Render Targets

ActionScript movies load archive textures and live render targets through the `img://` URL protocol.

1. Strip the 6-byte `img://` prefix when present.
2. Initialize default dimensions to 52 by 52 pixels.
3. Parse optional explicit dimensions using the grammar `img://<path>[:<width>,<height>]`. When both `:` and `,` are present, parse `<width>` and `<height>` as integers and truncate the path at `:`.
4. Normalize the path by replacing backslashes (`\`) with forward slashes (`/`) and converting ASCII lowercase letters (`a` through `z`) to uppercase (`A` through `Z`). Hash the normalized path with a 32-bit FNV-1a variant (initial value `0x811c9dc5`, prime `0x01000193`, multiplying before XORing each sign-extended byte).
5. Match the hash against the three built-in render targets below. If a built-in target matches and no explicit `:width,height` was provided, adopt its default dimensions.

| Render Target Name | Default Width | Default Height | Pixel Format |
| --- | --- | --- | --- |
| `rtt_worldmap` | `1024` | `1024` | `B8G8R8A8` |
| `rtt_smallmap` | `256` | `256` | `B8G8R8A8` |
| `rtt_minimap` | `256` | `256` | `B8G8R8A8` |

6. Any other path beginning with `rtt_` resolves against the host's dynamic render target map by path hash. All remaining paths load standard `.dds`, `.pvr`, or `.tga` textures from the archive repository.

## Text Translation and Localization

Text fields containing the `loc:` prefix are translated by the host before display.

- The translator parses the numeric string identifier following `loc:`.
- When no table name is given, the lookup defaults to the `"scaleform"` string table.
- If the requested table is not loaded yet, the host invokes `_SF_GFx_loadScaleformStringTable` to load it on demand.
- Dynamic strings with grammar tokens are formatted through `_root.localizeStringWithTokens(tableName, locIndex, ...tokens)`.

## ExternalInterface and FSCommand Protocols

### ExternalInterface Marshaling
`ExternalInterface.call(methodName, ...)` dispatches dynamically to the script handler registered for the calling movie rather than relying on a fixed hardcoded command list.

- The host verifies that the ActionScript argument count matches the target handler's parameter count.
- Supported argument types are `boolean`, `id`, `number`, `string`, and `array`.
- Supported scalar return types are `integer`, `float`, `id`, `boolean`, and `string`. Returned arrays convert into `id` lists.

### FSCommand Handling
Two `fscommand` verbs are handled directly by the host before falling back to game scripts.

- `setLanguage` compares its argument case-insensitively against the active `Language` setting and updates the active language state.
- `setVarAndCache` splits its argument on `;;` into `<var_path>;;<type_tag>;;<value>`. When `<type_tag>` equals `"number"`, it parses `<value>` as a floating-point number, sets the variable on the movie, and stores it in the movie's variable cache.
- Any other `fscommand` forwards to game scripts through `_SF_GFx_OnFsCommand`.

## Native Root ActionScript Functions

The host binds 13 native functions onto `_root` for every standard movie (followed by calling `_root.onCustomFunctionsReady()`), plus 1 additional function exclusively on the nameplate movie.

| ActionScript Path | Scope | Arguments | Behavior |
| --- | --- | --- | --- |
| `_root.getTimerExt` | All movies | None | Returns high-resolution elapsed time since movie creation as a number. |
| `_root.updateIconsRound` | All movies | None (called as a `MapContainer` method, the container is `this`) | Updates circular minimap icon positions, visibility, rotation, and edge guttering, and returns `true` when done. |
| `_root.localizeStringWithTokens` | All movies | `tableName`, `locIndex`, `...tokens` | Resolves a localized string and applies variadic token formatting. |
| `_root.verifyEmailFormat` | All movies | `email: String` | Validates an email address against `.+@.+\..+`. |
| `_root.decodeHyperlink` | All movies | `payload: String` | Decodes a chat or UI hyperlink payload. |
| `_root.decodeHyperlinkAux` | All movies | `payload: String` | Decodes auxiliary hyperlink metadata. |
| `_root.decodeHyperlinkFormat` | All movies | `payload: String` | Decodes formatted hyperlink display text. |
| `_root.profileExist` | All movies | `profileName: String` | Returns whether a named GUI profile exists. |
| `_root.enumerateProfiles` | All movies | None | Returns an array of shipped and user-saved GUI profile names. |
| `_root.setGUIOption` | All movies | `bucket`, `optionName`, `value` | Updates one option in the active GUI profile and triggers `onGUIOptionChanged`. |
| `_root.saveGUIProfile` | All movies | `profileName: String` | Saves the active GUI profile XML to `\settings\GUIProfiles\`. |
| `_root.loadGUIProfile` | All movies | `profileName: String` | Loads and applies a named GUI profile XML. |
| `_root.deleteGUIProfile` | All movies | `profileName: String` | Deletes a named user GUI profile XML. |
| `_root.setNameplatesScreenScale` | Nameplate movie only | `scale: Number` | Updates the global screen-space scale factor for floating nameplates. |

### Minimap Contract for updateIconsRound

`MapContainer.setupCustomFunctions` copies `_root.updateIconsRound` onto `MapContainer.prototype`. `MapContainer.updateIcons` calls `this.updateIconsRound()` with no arguments, and keeps calling every tick until the call returns exactly `true`. The function expects the following ActionScript object properties and callbacks on the container, which is `this`.

- **Properties read on `mapContainer`.** `m_distanceSortedMapIconIDList`, `m_questIconIDMap`, `m_mapIconIDMap`, `m_centerPoint`, `m_scaledWidth`, `m_scaledHeight`, `m_xRange`, `m_yRange`, `m_minX`, `m_minY`, `m_clipRadiusSquared`, `m_maxNumberOfIconsToGutter`, and `m_edgeRadius`.
- **Properties read or written on each icon object.** `m_isFiltered`, `m_worldPositionX`, `m_worldPositionY`, `m_isOnScreen`, `m_position`, `m_movieClip`, `m_arrowIfOffScreen`, `m_isInGutter`, `m_shouldRotate`, and `m_rotation`.
- **Callbacks invoked on each icon object.** `onReturnToScreen`, `onLeaveScreen`, `onEnterGutter`, and `onLeaveGutter`.
- **Projection and gutter algorithm.** Precompute `scaleX = (1.0 / m_xRange) * m_scaledWidth` and `scaleY = (1.0 / m_yRange) * m_scaledHeight`. For each unfiltered icon in `m_distanceSortedMapIconIDList`, compute `px = (m_worldPositionX - m_minX) * scaleX`, `py = (m_worldPositionY - m_minY) * scaleY`, `dx = px - m_centerPoint.x`, `dy = py - m_centerPoint.y`, and `distSq = dx * dx + dy * dy`. When `distSq <= m_clipRadiusSquared`, place the icon at `(px, py)` and mark `m_isOnScreen = true`. When `distSq > m_clipRadiusSquared`, mark `m_isOnScreen = false`; if `m_arrowIfOffScreen` is true and the gutter count is below `m_maxNumberOfIconsToGutter`, normalize `(dx, dy)` by `sqrt(distSq)`, place the icon on the rim at `m_centerPoint + (dx / dist, dy / dist) * m_edgeRadius`, and if `m_shouldRotate` is true set `m_rotation = atan2(dy, dx) * (180 / pi) + 90.0`.
- **Hyperlink decoding.** `_root.decodeHyperlink`, `_root.decodeHyperlinkAux`, and `_root.decodeHyperlinkFormat` validate a single string argument and delegate directly to gameplay scripts rather than parsing binary framing in the host runtime. Base64 encoding and decoding helpers use the standard RFC 4648 alphabet.

## GUI Profile Storage and XML Schema

- User profiles are saved as `.xml` files under `\settings\GUIProfiles\`.
- Shipped profiles live under `/gfx/profiles/` and are listed in `/gfx/profiles/defaultProfiles.xml`, using a `<GUIProfiles>` root element containing `<Profile Filename="..." DisplayName="..."/>` children.
- Version migration rules live in `/gfx/profiles/gui_profile_versions.xml`, using a `<GUIProfileVersions>` root element containing `<Version>` children with `Type`, `RequiredChangeValue`, and `Value` attributes.
- Individual profile files use a `<GUIProfile Version="...">` root element, with option elements carrying `Type` and `Value` attributes.
- Changing any option notifies ActionScript through `onGUIOptionChanged`.

## Floating Nameplates, 3D UI Quads, and Space Overlays

- **Floating nameplates.** Scaling and depth behavior are configured by `NameplateMinimumDistance`, `NameplateMaximumDistance`, `NameplateMinimumScale`, `NameplateMaximumScale`, `NameplateScaleModifier`, and `NameplateDepth`. The host calls `createNameplate`, `destroyNameplate`, `clear`, and `getMovieClip` on the nameplate movie and signals readiness through `OnNameplateLoaded`.
- **3D in-world UI quads.** In-world Flash quad nodes expose eight properties: `gfxMovieName` (string), `cameraFacing` (bool), `cameraOriented` (bool), `quadDiffuseColor` (color), `quadScale` (float), `edgeAA` (bool), `strokeStyle` (enum), and `curvePixelError` (float).
- **Space combat overlays.** Space combat HUD layers load `/gfx/gfx_production/bwaui_space_overlay.gfx` and `/gfx/gfx_production/bwaui_space_overlay_foreground.gfx`.
