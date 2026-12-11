# Emogif

**GIFs as fast as emojis.** Hold a mouse button and a wheel of emotions appears. Point at an emotion, then at a GIF, and release: the GIF is pasted where you are typing (Discord, Teams, Slack, your browser...).

Your GIFs, in your own folders. No online GIF library, no account, no third-party service.

- Lightweight Windows app written in Rust (a single `.exe` of about 700 KB).
- Animated GIFs stay animated: they are pasted as files.
- Fully customizable: one folder = one emotion, and you put whatever GIFs you like in it.

> The app's interface (tray menu, notifications, sample folders) is currently in French. French labels are quoted below with their meaning.

## Installation

1. Download `emogif.exe` from the [latest release](../../releases/latest).
2. Put it anywhere, for example in `%LOCALAPPDATA%\Programs\Emogif\`, and run it.
3. A 😂 icon appears next to the clock. If you want Emogif to start with Windows, tick **Lancer au démarrage de Windows** ("Start with Windows") in its menu.

On first launch, Emogif creates your library in `%USERPROFILE%\Emogif`, with 8 sample emotions.

> Windows may show "Windows protected your PC" for a recent app: this is the SmartScreen warning, which fades over time. See [Verifying a download](#verifying-a-download).

## Usage

| Gesture | Effect |
|---|---|
| Hold **Mouse5** (the "forward" side button) | opens the wheel around the mouse |
| Point at an emotion | its ring of GIFs appears |
| Keep moving outwards, point at a GIF | it grows and plays |
| **Release** on a GIF | pastes that GIF |
| Release on an emotion | pastes the last GIF you used for that emotion |
| Move back to the center | pick another emotion |
| Mouse wheel | next page of GIFs (8 per page) |
| Short press on the button | the wheel stays open: pick with a click |
| Right click, Esc, click in the center | cancel |
| Keys 1 to 8 | GIF n of the hovered emotion, otherwise emotion n |

An emotion's first GIF sits on its axis: a straight outward gesture selects it. The next ones alternate right and left.

**Outside a text field**, the center of the wheel turns orange: the GIF is **copied** instead of pasted (notification "GIF copié — Ctrl+V pour coller": "GIF copied — Ctrl+V to paste"). See `outside_text` below.

## Your library

```
%USERPROFILE%\Emogif\
  emogif.toml
  1_😂 Rire\
     laughing-cat.gif
     rofl.gif
  2_😍 Amour\
  3_🔥 Hype\
  ...
```

- **One folder = one emotion.** Its name is `[number_]emoji label`. The number is optional and not displayed; it sets the order around the wheel: 1 at the top, then clockwise. Rename the sample folders as you like.
- **Up to 8 emotions** are shown.
- **Add or remove GIFs** whenever you want: the wheel rereads the folders every time it opens.
- **Add a GIF from your browser**: right-click the GIF, then "Copy image" or "Copy image address". Then, in the Emogif icon's menu: **Ajouter le GIF copié dans ▸ 😂 Rire** ("Add the copied GIF to ▸ ..."). Emogif downloads the file and checks that it really is a GIF (WebP and MP4 are rejected). This also works with a file copied in File Explorer.

## Configuration

`%USERPROFILE%\Emogif\emogif.toml`, also reachable from the **Modifier la configuration** ("Edit configuration") menu item. Changes are applied without restarting.

```toml
# Button or shortcut to HOLD to open the wheel.
# "Mouse5", "Mouse4", "MiddleClick", "Ctrl+Shift+G", "Alt+Q", "F13"...
trigger = "Mouse5"

# Outside a text field:
#   "copy"        the wheel opens, the GIF is copied (Ctrl+V to paste it)
#   "passthrough" the wheel does not open, the button keeps its normal role
#   "paste"       no detection, always paste
outside_text = "copy"
```

## What Emogif does on your PC

Emogif does things that antivirus software keeps an eye on. Here they are, and why:

| Action | Why |
|---|---|
| Intercepts the chosen mouse button or shortcut (low-level hook) | to open the wheel; other keys and clicks pass through without being read or recorded |
| Simulates Ctrl+V | to paste the GIF |
| Uses the clipboard | to hold the GIF while pasting, then **restore** your previous content |
| Queries Windows accessibility (UI Automation) | to know whether the cursor is in a text field |
| Downloads a file | only when you click "Ajouter le GIF copié" ("Add the copied GIF"), from the URL you copied |
| Writes to `HKCU\...\Run` | only if you tick "Lancer au démarrage de Windows" ("Start with Windows") |

- **No administrator rights**, no telemetry, no network connection other than the GIF downloads you ask for.
- Emogif's data stays in `%USERPROFILE%\Emogif`: your GIFs, `emogif.toml`, and `.emogif\recent.toml`, the list of recently used GIFs.

**Limitation:** Windows does not allow simulating keystrokes into an app running as administrator. In that case, press Ctrl+V yourself.

## Verifying a download

Releases are built by GitHub Actions from this repository ([workflow](.github/workflows/release.yml)), with a build provenance attestation. With the [GitHub CLI](https://cli.github.com/):

```powershell
gh attestation verify emogif.exe --repo AlexisVaillant/emogif
```

SHA-256 checksums are in each release's `SHA256SUMS.txt`:

```powershell
Get-FileHash emogif.exe -Algorithm SHA256
```

## Building from source

Requirements:
- [Rust](https://rustup.rs);
- Visual Studio Build Tools, with the "Desktop development with C++" workload.

```powershell
cd emogif
cargo build --release
.\target\release\emogif.exe
```

Development options:

| Option | Effect |
|---|---|
| `--library <folder>` | use another library |
| `--probe 20` | print every second, for 20 s, whether the cursor is in a text field |
| `--snapshot wheel.bmp --hover 2 --gif 1` | render the wheel to an image without showing it |

When started from a terminal, Emogif writes its log there.

Layout of `emogif/src`:

| File | Role |
|---|---|
| `hook.rs` | trigger interception |
| `overlay.rs` | wheel window and logic |
| `render.rs` | Direct2D drawing |
| `wheel.rs` | geometry |
| `paste.rs` | clipboard and pasting |
| `focus.rs` | text field detection |
| `media.rs`, `decoder.rs` | GIF decoding |
| `library.rs` | folder reading |
| `importer.rs` | adding GIFs from the clipboard |
| `tray.rs` | tray icon and menu |
| `startup.rs` | start with Windows |
| `config.rs` | configuration |

## License

[MIT](LICENSE)
