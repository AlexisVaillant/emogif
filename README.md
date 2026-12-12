# Emogif

**GIFs as fast as emojis.** Hold a mouse button and a wheel of emotions appears. Point at an emotion, then at a GIF, and release: the GIF is pasted where you are typing (Discord, Teams, Slack, your browser...).

Your GIFs, in your own folders. No online GIF library, no account, no third-party service.

- Lightweight Windows app written in Rust: a single `.exe` of about 5 MB, sample GIFs included.
- Animated GIFs stay animated: they are pasted as files.
- Fully customizable: each emotion has a name, an icon (an emoji or your own image) and a folder of GIFs, anywhere on your PC.

> The interface is available in English and French. By default it follows your Windows language: change it in [Settings](#settings).

### New in 0.2.0

- A [Settings](#settings) window: each emotion's icon (an emoji or your own image), name and GIF folder, their order on the wheel, and every option.
- 8 sample emotions with 3 animated emoji each, ready to use in a new library.
- English and French interface.
- **Check for updates** in the [icon's menu](#the-icons-menu).
- A new tray icon, and fixes: clipboard restored only after the paste, the wheel survives graphics driver resets, malformed GIFs no longer stop Emogif, a log file.

All changes: [release notes](../../releases/tag/v0.2.0).

## Installation

1. Download `emogif.exe` from the [latest release](../../releases/latest).
2. Put it anywhere, for example in `%LOCALAPPDATA%\Programs\Emogif\`, and run it.
3. The Emogif icon (a smiling face in a disc) appears next to the clock. If you want Emogif to start with Windows, tick **Start with Windows** in its menu or in [Settings](#settings).

On first launch, Emogif creates your library in `%USERPROFILE%\Emogif`, with 8 sample emotions of 3 animated emoji each, ready to use. Add your own GIFs next to them, or replace them.

**Updating:** click **Check for updates** in the icon's menu. Emogif compares its version with the latest release on GitHub and offers to open the download page. Quit Emogif, then replace `emogif.exe` with the new one. Emogif never checks on its own.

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

**Outside a text field**, the center of the wheel turns orange: the GIF is **copied** instead of pasted ("GIF copied — Ctrl+V to paste"). You can change this in [Settings](#settings).

## The icon's menu

Right-click the Emogif icon next to the clock. Its first line reminds you which button or shortcut to hold.

| Item | Effect |
|---|---|
| **Open the GIF folder** | opens the library folder in File Explorer |
| **Add the copied GIF (…) to ▸** | adds the GIF you copied to an emotion: see [Your library](#your-library) |
| **Settings…** | opens the [Settings](#settings) window |
| **Start with Windows** | starts Emogif when you sign in to Windows |
| **Check for updates** | compares Emogif's version with the latest release on GitHub |
| **Quit Emogif** | closes Emogif: the wheel no longer opens |

## Your library

```
%USERPROFILE%\Emogif\
  emogif.toml
  Love\
     heart-eyes.gif
     heart-face.gif
     red-heart.gif
  Hype\
  OK\
  ...
```

- **Each emotion has its folder of GIFs**, in the library or anywhere else on your PC. Its name, its icon and its place on the wheel are set in [Settings](#settings).
- **Up to 8 emotions** are shown.
- **Add or remove GIFs** whenever you want: the wheel rereads the folders every time it opens.
- **Add a GIF from your browser**: right-click the GIF, then "Copy image" or "Copy image address". Then, in the Emogif icon's menu: **Add the copied GIF (…) to ▸ 😍 Love**. Emogif downloads the file and checks that it really is a GIF (WebP and MP4 are rejected). This also works with a file copied in File Explorer.

## Settings

**Settings…** in the icon's menu opens a window with:

- **the emotions**, one row each, in wheel order: 1 at the top, then clockwise. For each one:
  - an **icon**: type an emoji (**Win + .** opens the Windows emoji panel), or pick an image with **…** (PNG, ICO, JPG, BMP or GIF);
  - a **name**, shown under the icon;
  - its **GIF folder**, picked with **…**. Leave it empty and Emogif creates one, named after the emotion, in the library folder;
  - **↑ ↓** to move it around the wheel, **×** to remove it (its folder and GIFs are kept).
- **the shortcut** to hold, what happens **outside a text field**, the **language**, the **library folder** and **Start with Windows**.

**Save** applies everything right away, without restarting; **Cancel** closes the window without changing anything. The wheel keeps working while the window is open.

The last lines of the window show Emogif's version, its license and its credits.

## Configuration

The settings are stored in `%USERPROFILE%\Emogif\emogif.toml`. The Settings window writes it, but you can also edit it by hand: Emogif applies the changes without restarting.

```toml
# Button or shortcut to HOLD to open the wheel.
# "Mouse5", "Mouse4", "MiddleClick", "Ctrl+Shift+G", "Alt+Q", "F13"...
trigger = "Mouse5"

# Outside a text field:
#   "copy"        the wheel opens, the GIF is copied (Ctrl+V to paste it)
#   "passthrough" the wheel does not open, the button keeps its normal role
#   "paste"       no detection, always paste
outside_text = "copy"

# Interface language: "auto" (same as Windows), "en" (English), "fr" (French)
language = "auto"

# Folder where new emotions get their folder (default: the library itself).
# library = 'D:\GIFs'

# Emotions of the wheel, in order: the first one at the top, then clockwise.
[[emotion]]
name = "Laugh"
icon = "😂"                     # an emoji, or the path of an image
folder = "Laugh"                # relative to the library, or a full path

[[emotion]]
name = "Cats"
icon = 'D:\Pictures\cat.png'
folder = 'D:\GIFs\Cats'
```

Libraries made by earlier versions named their emotions through their folders (`1_😂 Laugh`). Emogif lists them in `emogif.toml` once, on its first launch, and leaves the folders as they are.

## What Emogif does on your PC

Emogif does things that antivirus software keeps an eye on. Here they are, and why:

| Action | Why |
|---|---|
| Intercepts the chosen mouse button or shortcut (low-level hook) | to open the wheel; other keys and clicks pass through without being read or recorded |
| Simulates Ctrl+V | to paste the GIF |
| Uses the clipboard | to hold the GIF while pasting, then **restore** your previous content |
| Queries Windows accessibility (UI Automation) | to know whether the cursor is in a text field |
| Downloads a file | only when you click "Add the copied GIF", from the URL you copied |
| Connects to GitHub (`api.github.com`) | only when you click "Check for updates", to read the number of the latest version |
| Writes to `HKCU\...\Run` | only if you tick "Start with Windows" |

- **No administrator rights**, no telemetry, no network connection other than the GIF downloads and update checks you ask for.
- Emogif's data stays in `%USERPROFILE%\Emogif`: `emogif.toml`, `.emogif\recent.toml` (the list of recently used GIFs), `.emogif\emogif.log`, and your GIFs, unless you put an emotion's folder elsewhere.
- **The log** (`.emogif\emogif.log`, 1 MB at most, the previous one is kept as `emogif.old.log`) records Emogif's own activity to help diagnose problems: GIFs chosen, text field detection, errors. It never records what you type. If Emogif hits an error it cannot recover from, it says so in a message box and writes the details there.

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
- [Rust](https://rustup.rs) 1.88 or later;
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
| `--snapshot wheel.bmp --hover 2 --gif 1` | render the wheel to a BMP image without showing it; add `--page 1` for another page of GIFs, `--scale 1.5` for a larger image, `--copy-mode` for the orange "outside a text field" center, `--toast` for the "GIF copied" message instead |
| `--export-icon emogif.ico` | write the app icon (`--white` for its white disc variant) |

Emogif writes its log to `%USERPROFILE%\Emogif\.emogif\emogif.log`, and also to the terminal when started from one.

Layout of `emogif/src`:

| File | Role |
|---|---|
| `hook.rs` | trigger interception |
| `overlay.rs` | wheel window and logic |
| `render.rs` | Direct2D drawing |
| `wheel.rs` | geometry |
| `paste.rs` | clipboard and pasting |
| `focus.rs` | text field detection |
| `media.rs`, `decoder.rs` | GIF and image decoding |
| `library.rs` | emotions and their GIFs |
| `settings.rs` | Settings window |
| `importer.rs` | adding GIFs from the clipboard |
| `recent.rs` | last GIF used for each emotion |
| `tray.rs` | tray icon and menu |
| `startup.rs` | start with Windows |
| `update.rs` | "Check for updates" |
| `config.rs` | configuration |
| `lang.rs` | interface language |
| `logging.rs` | log file and fatal errors |

`emogif/assets` holds the app icon and the sample GIFs, built into the exe.

## License

The code is under the [MIT](LICENSE) license.

The sample GIFs are animated emoji from [Noto Emoji Animation](https://googlefonts.github.io/noto-emoji-animation/) by Google, under the [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) license, resized: see [their credits](emogif/assets/samples/CREDITS.md).
