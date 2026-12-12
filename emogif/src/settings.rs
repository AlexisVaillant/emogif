//! Settings window: the emotions of the wheel (icon, name, folder), the
//! shortcut, what happens outside text fields, the language, the library
//! folder and the start with Windows. Saving writes emogif.toml.
//!
//! A standard Windows dialog, built in memory from a template rather than
//! from a resource file, so that its texts follow the interface language.
//! Its layout is in dialog units, which follow the font and the display
//! scale. It is modeless: the wheel keeps working while it is open, and the
//! main message loop hands it its keyboard messages (`is_dialog_message`).

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, WPARAM},
        Graphics::{
            Direct2D::{
                Common::{D2D_RECT_F, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT},
                D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_RENDER_TARGET_PROPERTIES,
                D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1CreateFactory, ID2D1Bitmap,
                ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
            },
            DirectWrite::{
                DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::{COLOR_BTNFACE, COLOR_WINDOWTEXT, GetSysColor, InvalidateRect, SYS_COLOR_INDEX},
        },
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Controls::{
                BST_CHECKED, BST_UNCHECKED, CheckDlgButton, DRAWITEMSTRUCT, EM_SCROLLCARET, EM_SETSEL, ICC_LINK_CLASS,
                ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, IsDlgButtonChecked, NM_CLICK,
                NM_RETURN, NMHDR,
            },
            Shell::{
                Common::COMDLG_FILTERSPEC, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog,
                IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH, ShellExecuteW,
            },
            WindowsAndMessaging::{
                CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CreateDialogIndirectParamW, DLGTEMPLATE, DestroyWindow,
                GetDlgItem, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, ICON_BIG, ICON_SMALL, IDYES,
                IMAGE_ICON, IsDialogMessageW, LR_SHARED, LoadImageW, MB_ICONQUESTION, MB_ICONWARNING, MB_OK, MB_YESNO,
                MSG, MessageBoxW, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SW_RESTORE, SW_SHOW, SW_SHOWNORMAL,
                SendDlgItemMessageW, SendMessageW, SetDlgItemTextW, SetForegroundWindow, ShowWindow, WM_COMMAND,
                WM_DESTROY, WM_DRAWITEM, WM_INITDIALOG, WM_NEXTDLGCTL, WM_NOTIFY, WM_SETICON,
            },
        },
    },
    core::{HSTRING, PCWSTR, Result, w},
};

use crate::{
    config::{self, Config, EmotionEntry, OutsideText},
    lang::{self, Language, tr},
    library::{self, Icon},
    media, render, startup,
};

/// One row per emotion of the wheel.
const ROWS: usize = library::MAX_EMOTIONS;

// Control identifiers. Row r, column c: ROW_BASE + r * ROW_STRIDE + c.
const ROW_BASE: u16 = 1000;
const ROW_STRIDE: u16 = 16;
const COL_NUMBER: u16 = 0;
const COL_PREVIEW: u16 = 1;
const COL_ICON: u16 = 2;
const COL_IMAGE: u16 = 3;
const COL_NAME: u16 = 4;
const COL_FOLDER: u16 = 5;
const COL_BROWSE: u16 = 6;
const COL_UP: u16 = 7;
const COL_DOWN: u16 = 8;
const COL_CLEAR: u16 = 9;
const ID_OK: u16 = 1;
const ID_CANCEL: u16 = 2;
const ID_TRIGGER: u16 = 200;
const ID_OUTSIDE: u16 = 201;
const ID_LANGUAGE: u16 = 202;
const ID_LIBRARY: u16 = 203;
const ID_LIBRARY_BROWSE: u16 = 204;
const ID_STARTUP: u16 = 205;
const ID_CREDITS: u16 = 206;
const ID_EMOJI_CREDITS: u16 = 207;
/// Labels, never addressed.
const ID_STATIC: u32 = u32::MAX;

// Notifications (WM_COMMAND).
const BN_CLICKED: u32 = 0;
const EN_CHANGE: u32 = 0x0300;

// Styles (winuser.h, commctrl.h).
const WS_POPUP: u32 = 0x8000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_BORDER: u32 = 0x0080_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_MINIMIZEBOX: u32 = 0x0002_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_EX_APPWINDOW: u32 = 0x0004_0000;
const DS_SETFONT: u32 = 0x40;
const DS_MODALFRAME: u32 = 0x80;
const DS_CENTER: u32 = 0x800;
const SS_RIGHT: u32 = 0x2;
const SS_OWNERDRAW: u32 = 0xD;
const SS_NOPREFIX: u32 = 0x80;
const SS_CENTERIMAGE: u32 = 0x200;
const BS_DEFPUSHBUTTON: u32 = 0x1;
const BS_AUTOCHECKBOX: u32 = 0x3;
const BS_GROUPBOX: u32 = 0x7;
const ES_AUTOHSCROLL: u32 = 0x80;
const CBS_DROPDOWN: u32 = 0x2;
const CBS_DROPDOWNLIST: u32 = 0x3;
const CBS_AUTOHSCROLL: u32 = 0x40;

/// Suggestions of the shortcut list; any other shortcut can be typed.
const TRIGGERS: &[&str] = &[
    "Mouse5",
    "Mouse4",
    "MiddleClick",
    "Ctrl+Shift+G",
    "Ctrl+Shift+Space",
    "Alt+Q",
    "F13",
];
const OUTSIDE: [OutsideText; 3] = [OutsideText::Copy, OutsideText::Passthrough, OutsideText::Paste];
const LANGUAGES: [Language; 3] = [Language::Auto, Language::En, Language::Fr];
const LICENSE_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/LICENSE");
/// Source of the sample GIFs (CC BY 4.0: credited on the last line).
const NOTO_URL: &str = "https://googlefonts.github.io/noto-emoji-animation/";

thread_local! {
    /// The open window (0: none).
    static DIALOG: Cell<isize> = const { Cell::new(0) };
    static ROOT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static ON_SAVED: Cell<Option<fn()>> = const { Cell::new(None) };
    static PREVIEW: RefCell<Option<Preview>> = const { RefCell::new(None) };
}

fn cell(row: usize, col: u16) -> u16 {
    ROW_BASE + row as u16 * ROW_STRIDE + col
}

/// `(row, column)` of a control of the emotion grid.
fn split_cell(id: u16) -> Option<(usize, u16)> {
    (ROW_BASE..ROW_BASE + ROWS as u16 * ROW_STRIDE)
        .contains(&id)
        .then(|| (((id - ROW_BASE) / ROW_STRIDE) as usize, (id - ROW_BASE) % ROW_STRIDE))
}

/// Opens the window, or brings it to the front if it is already open.
/// `on_saved` is called once emogif.toml has been written.
pub fn open(root: &Path, on_saved: fn()) {
    let open = DIALOG.get();
    if open != 0 {
        let hwnd = HWND(open as *mut c_void);
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    ROOT.replace(root.to_path_buf());
    ON_SAVED.set(Some(on_saved));
    let cfg = config::load(root);
    unsafe {
        // SysLink needs version 6 of the common controls (see the manifest
        // in build.rs); without it, the credits are plain text.
        let link = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_LINK_CLASS,
        })
        .as_bool();
        let template = layout(link);
        let created = GetModuleHandleW(None).and_then(|module| {
            CreateDialogIndirectParamW(
                Some(HINSTANCE(module.0)),
                template.as_ptr() as *const DLGTEMPLATE,
                None,
                Some(dialog_proc),
                LPARAM(0),
            )
        });
        match created {
            Ok(hwnd) => {
                DIALOG.set(hwnd.0 as isize);
                fill(hwnd, &cfg, root);
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
            }
            Err(e) => {
                log::error!("Settings window not created: {e}");
                warn(
                    None,
                    &tr(
                        format!("The Settings window could not open: {}", e.message()),
                        format!("La fenêtre Paramètres n'a pas pu s'ouvrir : {}", e.message()),
                    ),
                );
            }
        }
    }
}

/// Lets the window handle its keys (Tab, Enter, Esc); `true` if it did.
pub fn is_dialog_message(msg: &MSG) -> bool {
    let open = DIALOG.get();
    open != 0 && unsafe { IsDialogMessageW(HWND(open as *mut c_void), msg) }.as_bool()
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            set_icons(hwnd);
            1 // focus on the first field
        }
        WM_COMMAND => {
            on_command(hwnd, (wp.0 & 0xFFFF) as u16, ((wp.0 >> 16) & 0xFFFF) as u32);
            1
        }
        WM_DRAWITEM => {
            // SAFETY: WM_DRAWITEM carries a DRAWITEMSTRUCT, valid during the call.
            let item = unsafe { &*(lp.0 as *const DRAWITEMSTRUCT) };
            match split_cell(item.CtlID as u16) {
                Some((row, COL_PREVIEW)) => {
                    draw_preview(hwnd, row, item);
                    1
                }
                _ => 0,
            }
        }
        WM_NOTIFY => {
            // SAFETY: WM_NOTIFY carries an NMHDR, valid during the call.
            let header = unsafe { &*(lp.0 as *const NMHDR) };
            if !matches!(header.code, NM_CLICK | NM_RETURN) {
                return 0;
            }
            match header.idFrom as u16 {
                ID_CREDITS => open_url(LICENSE_URL),
                ID_EMOJI_CREDITS => open_url(NOTO_URL),
                _ => return 0,
            }
            1
        }
        WM_DESTROY => {
            DIALOG.set(0);
            PREVIEW.take();
            0
        }
        _ => 0,
    }
}

fn on_command(hwnd: HWND, id: u16, code: u32) {
    match id {
        ID_OK => {
            if save(hwnd) {
                close(hwnd);
            }
        }
        ID_CANCEL => close(hwnd),
        ID_LIBRARY_BROWSE if code == BN_CLICKED => {
            let start = PathBuf::from(text(hwnd, ID_LIBRARY).trim());
            if let Some(dir) = pick(hwnd, true, Some(&start)) {
                set_path(hwnd, ID_LIBRARY, &dir);
            }
        }
        _ => {
            if let Some((row, col)) = split_cell(id) {
                on_row(hwnd, row, col, code);
            }
        }
    }
}

fn on_row(hwnd: HWND, row: usize, col: u16, code: u32) {
    match (col, code) {
        (COL_ICON, EN_CHANGE) => unsafe {
            if let Ok(preview) = GetDlgItem(Some(hwnd), cell(row, COL_PREVIEW) as i32) {
                let _ = InvalidateRect(Some(preview), None, false);
            }
        },
        (COL_IMAGE, BN_CLICKED) => {
            let root = ROOT.with_borrow(Clone::clone);
            let start = match Icon::parse(&text(hwnd, cell(row, COL_ICON)), &root) {
                Icon::Image(path) => path.parent().map(Path::to_path_buf),
                _ => None,
            };
            if let Some(image) = pick(hwnd, false, start.as_deref()) {
                set_path(hwnd, cell(row, COL_ICON), &image);
            }
        }
        (COL_BROWSE, BN_CLICKED) => {
            let current = PathBuf::from(text(hwnd, cell(row, COL_FOLDER)).trim());
            let start = if current.is_dir() {
                current
            } else {
                PathBuf::from(text(hwnd, ID_LIBRARY).trim())
            };
            if let Some(dir) = pick(hwnd, true, Some(&start)) {
                set_path(hwnd, cell(row, COL_FOLDER), &dir);
                // A folder named the old way ("1_😂 Laugh") also gives the
                // name and the icon, when they are still empty.
                let (name, icon) = library::describe_folder(&dir.file_name().unwrap_or_default().to_string_lossy());
                if text(hwnd, cell(row, COL_NAME)).trim().is_empty() {
                    set_text(hwnd, cell(row, COL_NAME), &name);
                }
                if text(hwnd, cell(row, COL_ICON)).trim().is_empty() {
                    set_text(hwnd, cell(row, COL_ICON), &icon);
                }
            }
        }
        (COL_UP, BN_CLICKED) if row > 0 => swap_rows(hwnd, row, row - 1),
        (COL_DOWN, BN_CLICKED) if row + 1 < ROWS => swap_rows(hwnd, row, row + 1),
        (COL_CLEAR, BN_CLICKED) => {
            for col in [COL_ICON, COL_NAME, COL_FOLDER] {
                set_text(hwnd, cell(row, col), "");
            }
        }
        _ => {}
    }
}

fn swap_rows(hwnd: HWND, a: usize, b: usize) {
    for col in [COL_ICON, COL_NAME, COL_FOLDER] {
        let (ta, tb) = (text(hwnd, cell(a, col)), text(hwnd, cell(b, col)));
        set_text(hwnd, cell(a, col), &tb);
        set_text(hwnd, cell(b, col), &ta);
    }
}

fn close(hwnd: HWND) {
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

// ---- Values ----------------------------------------------------------------

fn fill(hwnd: HWND, cfg: &Config, root: &Path) {
    for (row, e) in cfg.emotions.iter().take(ROWS).enumerate() {
        match Icon::parse(&e.icon, root) {
            Icon::Image(_) => set_path(hwnd, cell(row, COL_ICON), Path::new(&e.icon)),
            _ => set_text(hwnd, cell(row, COL_ICON), &e.icon),
        }
        set_text(hwnd, cell(row, COL_NAME), &e.name);
        set_path(hwnd, cell(row, COL_FOLDER), &e.folder);
    }
    for t in TRIGGERS {
        add_choice(hwnd, ID_TRIGGER, t);
    }
    set_text(hwnd, ID_TRIGGER, &cfg.trigger_text);
    for choice in [
        tr(
            "Copy the GIF (paste it with Ctrl+V)",
            "Copier le GIF (à coller avec Ctrl+V)",
        ),
        tr(
            "Don't open the wheel (the button keeps its usual role)",
            "Ne pas ouvrir la roue (le bouton garde son rôle habituel)",
        ),
        tr("Paste anyway", "Coller quand même"),
    ] {
        add_choice(hwnd, ID_OUTSIDE, choice);
    }
    select(hwnd, ID_OUTSIDE, OUTSIDE.iter().position(|o| *o == cfg.outside_text));
    for choice in [tr("Same as Windows", "Comme Windows"), "English", "Français"] {
        add_choice(hwnd, ID_LANGUAGE, choice);
    }
    select(hwnd, ID_LANGUAGE, LANGUAGES.iter().position(|l| *l == cfg.language));
    set_path(hwnd, ID_LIBRARY, &cfg.library_dir(root));
    let checked = if startup::is_enabled() {
        BST_CHECKED
    } else {
        BST_UNCHECKED
    };
    unsafe {
        let _ = CheckDlgButton(hwnd, ID_STARTUP as i32, checked);
    }
}

/// Checks the values, then writes emogif.toml; `false` if something must
/// be corrected first (the user has been told what).
fn save(hwnd: HWND) -> bool {
    let root = ROOT.with_borrow(Clone::clone);
    let trigger_text = text(hwnd, ID_TRIGGER).trim().to_string();
    let trigger = match config::parse_trigger(&trigger_text) {
        Ok(trigger) => trigger,
        Err(e) => {
            warn(
                Some(hwnd),
                &tr(
                    format!(
                        "Shortcut \"{trigger_text}\": {e}.\n\nExamples: Mouse5, Mouse4, MiddleClick, Ctrl+Shift+G, F13."
                    ),
                    format!(
                        "Raccourci « {trigger_text} » : {e}.\n\nExemples : Mouse5, Mouse4, MiddleClick, Ctrl+Shift+G, F13."
                    ),
                ),
            );
            focus(hwnd, ID_TRIGGER);
            return false;
        }
    };
    let library_text = text(hwnd, ID_LIBRARY).trim().to_string();
    let library_dir = if library_text.is_empty() {
        root.clone()
    } else {
        config::absolute(&root, Path::new(&library_text))
    };

    let mut emotions = Vec::new();
    let mut missing = Vec::new();
    if !library_dir.is_dir() {
        missing.push(library_dir.clone());
    }
    for row in 0..ROWS {
        let icon = text(hwnd, cell(row, COL_ICON)).trim().to_string();
        let mut name = text(hwnd, cell(row, COL_NAME)).trim().to_string();
        let folder_text = text(hwnd, cell(row, COL_FOLDER)).trim().to_string();
        if icon.is_empty() && name.is_empty() && folder_text.is_empty() {
            continue;
        }
        let folder = if !folder_text.is_empty() {
            config::absolute(&root, Path::new(&folder_text))
        } else if !name.is_empty() {
            library_dir.join(folder_name(&name))
        } else {
            warn(
                Some(hwnd),
                &tr(
                    format!("Emotion {}: give it a name or a folder.", row + 1),
                    format!("Émotion {} : donne-lui un nom ou un dossier.", row + 1),
                ),
            );
            focus(hwnd, cell(row, COL_NAME));
            return false;
        };
        if let Icon::Image(image) = Icon::parse(&icon, &root)
            && !image.is_file()
        {
            warn(
                Some(hwnd),
                &tr(
                    format!("Emotion {}: image not found:\n{}", row + 1, image.display()),
                    format!("Émotion {} : image introuvable :\n{}", row + 1, image.display()),
                ),
            );
            focus(hwnd, cell(row, COL_ICON));
            return false;
        }
        if name.is_empty() && icon.is_empty() {
            name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        }
        if !folder.is_dir() && !missing.contains(&folder) {
            missing.push(folder.clone());
        }
        emotions.push(EmotionEntry { name, icon, folder });
    }

    if !missing.is_empty() {
        let list: Vec<String> = missing.iter().map(|p| format!("    {}", p.display())).collect();
        let list = list.join("\n");
        if !ask(
            hwnd,
            &tr(
                format!("These folders do not exist yet:\n\n{list}\n\nCreate them?"),
                format!("Ces dossiers n'existent pas encore :\n\n{list}\n\nLes créer ?"),
            ),
        ) {
            return false;
        }
        for dir in &missing {
            if let Err(e) = fs::create_dir_all(dir) {
                warn(
                    Some(hwnd),
                    &tr(
                        format!("Could not create {}: {e}", dir.display()),
                        format!("Impossible de créer {} : {e}", dir.display()),
                    ),
                );
                return false;
            }
        }
    }

    let language = LANGUAGES[selected(hwnd, ID_LANGUAGE).unwrap_or(0)];
    let cfg = Config {
        trigger,
        trigger_text,
        outside_text: OUTSIDE[selected(hwnd, ID_OUTSIDE).unwrap_or(0)],
        language,
        library: (library_dir != root).then_some(library_dir),
        emotions,
    };
    // The comments of emogif.toml are written in the chosen language.
    let previous = config::load(&root).language;
    lang::set(language);
    if let Err(e) = config::save(&root, &cfg) {
        lang::set(previous);
        warn(
            Some(hwnd),
            &tr(
                format!("Could not save the settings: {e}"),
                format!("Impossible d'enregistrer les paramètres : {e}"),
            ),
        );
        return false;
    }
    log::info!("Settings saved: {} emotions", cfg.emotions.len());

    let start = unsafe { IsDlgButtonChecked(hwnd, ID_STARTUP as i32) } == BST_CHECKED.0;
    if start != startup::is_enabled()
        && let Err(e) = startup::set(start)
    {
        warn(
            Some(hwnd),
            &tr(
                format!("Settings saved, but \"Start with Windows\" could not change: {e}"),
                format!("Paramètres enregistrés, mais « Lancer avec Windows » n'a pas pu changer : {e}"),
            ),
        );
    }
    if let Some(on_saved) = ON_SAVED.get() {
        on_saved();
    }
    true
}

/// A folder name for an emotion name: the characters Windows refuses in
/// file names are replaced, and so are its reserved names (CON, NUL...).
fn folder_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_end_matches(['.', ' ']).to_string();
    let upper = name.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    let reserved = matches!(stem, "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if name.is_empty() {
        "Emotion".into()
    } else if reserved {
        format!("{name}_")
    } else {
        name
    }
}

// ---- Controls --------------------------------------------------------------

fn text(hwnd: HWND, id: u16) -> String {
    unsafe {
        let Ok(control) = GetDlgItem(Some(hwnd), id as i32) else {
            return String::new();
        };
        let mut buf = vec![0u16; GetWindowTextLengthW(control).max(0) as usize + 1];
        let n = GetWindowTextW(control, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..n])
    }
}

fn set_text(hwnd: HWND, id: u16, value: &str) {
    unsafe {
        let _ = SetDlgItemTextW(hwnd, id as i32, &HSTRING::from(value));
    }
}

/// A path, scrolled to its end: the folder name is the part that tells
/// folders apart.
fn set_path(hwnd: HWND, id: u16, path: &Path) {
    let text = path.display().to_string();
    set_text(hwnd, id, &text);
    let end = text.encode_utf16().count();
    unsafe {
        SendDlgItemMessageW(hwnd, id as i32, EM_SETSEL, WPARAM(end), LPARAM(end as isize));
        SendDlgItemMessageW(hwnd, id as i32, EM_SCROLLCARET, WPARAM(0), LPARAM(0));
    }
}

fn add_choice(hwnd: HWND, id: u16, choice: &str) {
    let choice = HSTRING::from(choice);
    unsafe {
        SendDlgItemMessageW(
            hwnd,
            id as i32,
            CB_ADDSTRING,
            WPARAM(0),
            LPARAM(choice.as_ptr() as isize),
        );
    }
}

fn select(hwnd: HWND, id: u16, index: Option<usize>) {
    unsafe {
        SendDlgItemMessageW(hwnd, id as i32, CB_SETCURSEL, WPARAM(index.unwrap_or(0)), LPARAM(0));
    }
}

fn selected(hwnd: HWND, id: u16) -> Option<usize> {
    let index = unsafe { SendDlgItemMessageW(hwnd, id as i32, CB_GETCURSEL, WPARAM(0), LPARAM(0)) }.0;
    usize::try_from(index).ok()
}

/// Moves the keyboard focus to a field, the dialog way (default button
/// included).
fn focus(hwnd: HWND, id: u16) {
    unsafe {
        if let Ok(control) = GetDlgItem(Some(hwnd), id as i32) {
            SendMessageW(hwnd, WM_NEXTDLGCTL, Some(WPARAM(control.0 as usize)), Some(LPARAM(1)));
        }
    }
}

fn warn(owner: Option<HWND>, message: &str) {
    unsafe {
        MessageBoxW(owner, &HSTRING::from(message), w!("Emogif"), MB_OK | MB_ICONWARNING);
    }
}

fn ask(owner: HWND, question: &str) -> bool {
    unsafe {
        MessageBoxW(
            Some(owner),
            &HSTRING::from(question),
            w!("Emogif"),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES
    }
}

fn open_url(url: &str) {
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// The window and taskbar icon: the one of emogif.exe (resource 1).
fn set_icons(hwnd: HWND) {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        for (kind, cx, cy) in [(ICON_BIG, SM_CXICON, SM_CYICON), (ICON_SMALL, SM_CXSMICON, SM_CYSMICON)] {
            if let Ok(icon) = LoadImageW(
                Some(HINSTANCE(module.0)),
                PCWSTR(std::ptr::without_provenance(1)), // MAKEINTRESOURCE(1)
                IMAGE_ICON,
                GetSystemMetrics(cx),
                GetSystemMetrics(cy),
                LR_SHARED,
            ) {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(kind as usize)),
                    Some(LPARAM(icon.0 as isize)),
                );
            }
        }
    }
}

/// Windows' folder or image picker; `None` if cancelled.
fn pick(owner: HWND, folder: bool, start: Option<&Path>) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let kind = if folder { FOS_PICKFOLDERS } else { FOS_FILEMUSTEXIST };
        dialog
            .SetOptions(dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM | kind)
            .ok()?;
        if !folder {
            let name = HSTRING::from(tr("Images", "Images"));
            let spec = HSTRING::from(
                library::IMAGE_EXTENSIONS
                    .iter()
                    .map(|e| format!("*.{e}"))
                    .collect::<Vec<_>>()
                    .join(";"),
            );
            let types = [COMDLG_FILTERSPEC {
                pszName: PCWSTR(name.as_ptr()),
                pszSpec: PCWSTR(spec.as_ptr()),
            }];
            dialog.SetFileTypes(&types).ok()?;
        }
        if let Some(dir) = start.filter(|d| d.is_dir())
            && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(dir.as_os_str()), None)
        {
            let _ = dialog.SetFolder(&item);
        }
        dialog.Show(Some(owner)).ok()?;
        let name = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const c_void));
        path.map(PathBuf::from)
    }
}

// ---- Icon previews ---------------------------------------------------------

/// Draws the icons as the wheel does: emojis in color, images to scale.
struct Preview {
    rt: ID2D1DCRenderTarget,
    dw: IDWriteFactory,
    brush: ID2D1SolidColorBrush,
    images: HashMap<PathBuf, Option<ID2D1Bitmap>>,
}

fn sys_color(index: SYS_COLOR_INDEX) -> D2D1_COLOR_F {
    let c = unsafe { GetSysColor(index) };
    let part = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F {
        r: part(0),
        g: part(8),
        b: part(16),
        a: 1.0,
    }
}

impl Preview {
    fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let rt = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 0.0,
                dpiY: 0.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            })?;
            // One unit = one pixel of the control.
            rt.SetDpi(96.0, 96.0);
            let brush = rt.CreateSolidColorBrush(&sys_color(COLOR_WINDOWTEXT), None)?;
            Ok(Preview {
                rt,
                dw: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                brush,
                images: HashMap::new(),
            })
        }
    }

    fn draw(&mut self, item: &DRAWITEMSTRUCT, icon: &Icon) -> Result<()> {
        let rc = item.rcItem;
        let area = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: (rc.right - rc.left) as f32,
            bottom: (rc.bottom - rc.top) as f32,
        };
        unsafe {
            self.rt.BindDC(item.hDC, &rc)?;
            self.rt.BeginDraw();
            self.rt.Clear(Some(&sys_color(COLOR_BTNFACE)));
            let text = match icon {
                Icon::None => None,
                Icon::Emoji(emoji) => Some(emoji.as_str()),
                Icon::Image(path) => {
                    let rt = &self.rt;
                    let bitmap = self.images.entry(path.clone()).or_insert_with(|| {
                        media::load_image(path, 64)
                            .ok()
                            .and_then(|f| render::create_bitmap(rt, &f).ok())
                    });
                    match bitmap {
                        Some(b) => {
                            render::draw_picture(rt, b, area);
                            None
                        }
                        None => Some("?"), // unreadable image
                    }
                }
            };
            if let Some(text) = text {
                let format = self.dw.CreateTextFormat(
                    w!("Segoe UI Emoji"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    area.bottom * 0.68,
                    w!("en-us"),
                )?;
                format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let utf16: Vec<u16> = text.encode_utf16().collect();
                self.rt.DrawText(
                    &utf16,
                    &format,
                    &area,
                    &self.brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            self.rt.EndDraw(None, None)
        }
    }
}

fn draw_preview(hwnd: HWND, row: usize, item: &DRAWITEMSTRUCT) {
    let root = ROOT.with_borrow(Clone::clone);
    let icon = Icon::parse(&text(hwnd, cell(row, COL_ICON)), &root);
    let drawn = PREVIEW.with_borrow_mut(|slot| {
        let preview = match slot {
            Some(preview) => preview,
            None => slot.insert(Preview::new()?),
        };
        preview.draw(item, &icon)
    });
    if let Err(e) = drawn {
        log::warn!("Icon preview not drawn: {e}");
    }
}

// ---- Layout ----------------------------------------------------------------

/// The window, in dialog units (about 1.75 × 1.9 pixels at 100 %).
fn layout(link: bool) -> Vec<u32> {
    const W: i16 = 404;
    const H: i16 = 325;
    let mut t = Template::new(
        tr("Emogif settings", "Paramètres d'Emogif"),
        WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | DS_SETFONT | DS_MODALFRAME | DS_CENTER,
        WS_EX_APPWINDOW,
        (W, H),
    );
    let label = SS_NOPREFIX | SS_CENTERIMAGE;
    let edit = WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL;
    let button = WS_TABSTOP;

    // Emotions.
    t.item(
        Class::Button,
        tr("Emotions", "Émotions"),
        ID_STATIC,
        BS_GROUPBOX,
        (7, 5, 390, 180),
    );
    t.item(
        Class::Static,
        tr(
            "1 = top of the wheel, then clockwise. Icon: an emoji (Win + .) or an image (…).",
            "1 = en haut de la roue, puis dans le sens horaire. Icône : un emoji (Win + .) ou une image (…).",
        ),
        ID_STATIC,
        SS_NOPREFIX,
        (15, 17, 376, 9),
    );
    t.item(
        Class::Static,
        tr(
            "An emotion without a folder gets a new one in the library folder.",
            "Une émotion sans dossier en reçoit un nouveau dans le dossier bibliothèque.",
        ),
        ID_STATIC,
        SS_NOPREFIX,
        (15, 27, 376, 9),
    );
    t.item(
        Class::Static,
        tr("Icon", "Icône"),
        ID_STATIC,
        SS_NOPREFIX,
        (26, 40, 70, 9),
    );
    t.item(
        Class::Static,
        tr("Name", "Nom"),
        ID_STATIC,
        SS_NOPREFIX,
        (115, 40, 80, 9),
    );
    t.item(
        Class::Static,
        tr("GIF folder", "Dossier des GIFs"),
        ID_STATIC,
        SS_NOPREFIX,
        (199, 40, 140, 9),
    );
    for row in 0..ROWS {
        let y = 51 + 16 * row as i16;
        let id = |col| cell(row, col) as u32;
        t.item(
            Class::Static,
            &(row + 1).to_string(),
            id(COL_NUMBER),
            SS_RIGHT | label,
            (11, y, 11, 14),
        );
        t.item(Class::Static, "", id(COL_PREVIEW), SS_OWNERDRAW, (26, y, 16, 14));
        t.item(Class::Edit, "", id(COL_ICON), edit, (45, y, 50, 14));
        t.item(Class::Button, "…", id(COL_IMAGE), button, (97, y, 14, 14));
        t.item(Class::Edit, "", id(COL_NAME), edit, (115, y, 80, 14));
        t.item(Class::Edit, "", id(COL_FOLDER), edit, (199, y, 140, 14));
        t.item(Class::Button, "…", id(COL_BROWSE), button, (341, y, 14, 14));
        t.item(Class::Button, "↑", id(COL_UP), 0, (359, y, 11, 14));
        t.item(Class::Button, "↓", id(COL_DOWN), 0, (371, y, 11, 14));
        t.item(Class::Button, "×", id(COL_CLEAR), 0, (383, y, 11, 14));
    }

    // General.
    t.item(
        Class::Button,
        tr("General", "Général"),
        ID_STATIC,
        BS_GROUPBOX,
        (7, 191, 390, 84),
    );
    t.item(
        Class::Static,
        tr("Shortcut", "Raccourci"),
        ID_STATIC,
        label,
        (15, 204, 86, 12),
    );
    t.item(
        Class::ComboBox,
        "",
        ID_TRIGGER as u32,
        CBS_DROPDOWN | CBS_AUTOHSCROLL | WS_VSCROLL | WS_TABSTOP,
        (104, 204, 100, 120),
    );
    t.item(
        Class::Static,
        tr("Language", "Langue"),
        ID_STATIC,
        label,
        (214, 204, 40, 12),
    );
    t.item(
        Class::ComboBox,
        "",
        ID_LANGUAGE as u32,
        CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP,
        (256, 204, 134, 80),
    );
    t.item(
        Class::Static,
        tr("Outside a text field", "Hors d'un champ texte"),
        ID_STATIC,
        label,
        (15, 222, 86, 12),
    );
    t.item(
        Class::ComboBox,
        "",
        ID_OUTSIDE as u32,
        CBS_DROPDOWNLIST | WS_VSCROLL | WS_TABSTOP,
        (104, 222, 286, 80),
    );
    t.item(
        Class::Static,
        tr("Library folder", "Dossier bibliothèque"),
        ID_STATIC,
        label,
        (15, 240, 86, 12),
    );
    t.item(Class::Edit, "", ID_LIBRARY as u32, edit, (104, 240, 268, 14));
    t.item(Class::Button, "…", ID_LIBRARY_BROWSE as u32, button, (376, 240, 14, 14));
    t.item(
        Class::Button,
        tr("Start with Windows", "Lancer au démarrage de Windows"),
        ID_STARTUP as u32,
        BS_AUTOCHECKBOX | WS_TABSTOP,
        (15, 258, 250, 12),
    );

    t.item(
        Class::Button,
        tr("Save", "Enregistrer"),
        ID_OK as u32,
        BS_DEFPUSHBUTTON | WS_TABSTOP,
        (293, 281, 50, 14),
    );
    t.item(
        Class::Button,
        tr("Cancel", "Annuler"),
        ID_CANCEL as u32,
        WS_TABSTOP,
        (347, 281, 50, 14),
    );

    // Credits, on the last lines.
    let anchor = |text: &str| {
        if link {
            format!("<a>{text}</a>")
        } else {
            text.to_string()
        }
    };
    let credits = format!(
        "Emogif v{}  ·  {}  ·  Designed by Alexis Vaillant  ·  Coded by Claude Opus 5.5",
        env!("CARGO_PKG_VERSION"),
        anchor(tr("MIT License", "Licence MIT")),
    );
    let emoji_credits = format!(
        "{} {} {}",
        tr("Sample GIFs:", "GIFs d'exemple :"),
        anchor("Noto Emoji Animation"),
        tr("by Google, CC BY 4.0", "de Google, CC BY 4.0"),
    );
    let (class, style) = if link {
        (Class::Named("SysLink"), WS_TABSTOP)
    } else {
        (Class::Static, SS_NOPREFIX)
    };
    t.item(class, &credits, ID_CREDITS as u32, style, (7, 300, 390, 10));
    t.item(class, &emoji_credits, ID_EMOJI_CREDITS as u32, style, (7, 311, 390, 10));
    t.finish()
}

/// Predefined window classes of dialog templates.
#[derive(Clone, Copy)]
enum Class {
    Button,
    Edit,
    Static,
    ComboBox,
    Named(&'static str),
}

/// An in-memory dialog template (DLGTEMPLATEEX): what a .rc file compiles
/// to. Every item starts on a 4-byte boundary.
struct Template {
    words: Vec<u16>,
    items: u16,
}

impl Template {
    /// Index of the item count in the header.
    const COUNT_AT: usize = 8;

    fn new(title: &str, style: u32, ex_style: u32, (cx, cy): (i16, i16)) -> Self {
        let mut t = Template {
            words: vec![1, 0xFFFF], // version 1: the extended format
            items: 0,
        };
        t.dword(0); // help ID
        t.dword(ex_style);
        t.dword(style);
        t.words.push(0); // item count, set by `finish`
        t.words.extend([0, 0, cx as u16, cy as u16]);
        t.words.extend([0, 0]); // no menu, the dialog class
        t.string(title);
        // DS_SETFONT: 9 points, normal weight, not italic, default charset.
        t.words.extend([9, 400, 0x0100]);
        t.string("Segoe UI");
        t
    }

    fn dword(&mut self, v: u32) {
        self.words.extend([v as u16, (v >> 16) as u16]);
    }

    fn string(&mut self, s: &str) {
        self.words.extend(s.encode_utf16());
        self.words.push(0);
    }

    fn item(&mut self, class: Class, text: &str, id: u32, style: u32, (x, y, cx, cy): (i16, i16, i16, i16)) {
        if self.words.len() % 2 == 1 {
            self.words.push(0);
        }
        self.dword(0); // help ID
        self.dword(0); // extended style
        self.dword(WS_CHILD | WS_VISIBLE | style);
        self.words.extend([x as u16, y as u16, cx as u16, cy as u16]);
        self.dword(id);
        let atom = match class {
            Class::Button => 0x80,
            Class::Edit => 0x81,
            Class::Static => 0x82,
            Class::ComboBox => 0x85,
            Class::Named(name) => {
                self.string(name);
                0
            }
        };
        if atom != 0 {
            self.words.extend([0xFFFF, atom]);
        }
        self.string(text);
        self.words.push(0); // no creation data
        self.items += 1;
    }

    /// The template, in 32-bit words: CreateDialogIndirect needs a 4-byte
    /// aligned address.
    fn finish(mut self) -> Vec<u32> {
        self.words[Self::COUNT_AT] = self.items;
        if self.words.len() % 2 == 1 {
            self.words.push(0);
        }
        self.words
            .chunks(2)
            .map(|pair| pair[0] as u32 | (pair[1] as u32) << 16)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_ids_round_trip() {
        for row in 0..ROWS {
            for col in [COL_NUMBER, COL_PREVIEW, COL_ICON, COL_NAME, COL_FOLDER, COL_CLEAR] {
                assert_eq!(split_cell(cell(row, col)), Some((row, col)));
            }
        }
        assert_eq!(split_cell(ID_TRIGGER), None);
        assert_eq!(split_cell(ROW_BASE + ROWS as u16 * ROW_STRIDE), None);
    }

    #[test]
    fn makes_folder_names() {
        assert_eq!(folder_name("Laugh"), "Laugh");
        assert_eq!(folder_name(" Why? / How*  "), "Why_ _ How_");
        assert_eq!(folder_name("..."), "Emotion");
        assert_eq!(folder_name("Con"), "Con_");
        assert_eq!(folder_name("com1"), "com1_");
        assert_eq!(folder_name("Console"), "Console");
    }

    #[test]
    fn template_items_are_aligned() {
        let mut t = Template::new("T", 0, 0, (10, 10));
        let mut starts = Vec::new();
        for text in ["a", "ab", "abc"] {
            if t.words.len() % 2 == 1 {
                starts.push(t.words.len() + 1);
            } else {
                starts.push(t.words.len());
            }
            t.item(Class::Static, text, 1, 0, (0, 0, 1, 1));
        }
        assert!(starts.iter().all(|s| s % 2 == 0));
        let words = t.finish();
        assert_eq!(words[4] & 0xFFFF, 3, "item count");
    }

    /// Creates the real window, hidden, in both languages: Windows rejects a
    /// malformed template.
    #[test]
    #[ignore = "creates a window"]
    fn creates_the_window() {
        for language in [Language::En, Language::Fr] {
            lang::set(language);
            for link in [false, true] {
                let template = layout(link);
                let hwnd = unsafe {
                    let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                        dwICC: ICC_STANDARD_CLASSES | ICC_LINK_CLASS,
                    });
                    CreateDialogIndirectParamW(
                        None,
                        template.as_ptr() as *const DLGTEMPLATE,
                        None,
                        Some(dialog_proc),
                        LPARAM(0),
                    )
                }
                .unwrap();
                assert!(unsafe { GetDlgItem(Some(hwnd), cell(ROWS - 1, COL_CLEAR) as i32) }.is_ok());
                assert!(unsafe { GetDlgItem(Some(hwnd), ID_CANCEL as i32) }.is_ok());
                close(hwnd);
            }
        }
    }

    /// Fills the real window (hidden), edits it like a user, saves, and reads
    /// emogif.toml back.
    #[test]
    #[ignore = "creates a window"]
    fn saves_the_edited_values() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static SAVED: AtomicBool = AtomicBool::new(false);

        let root = std::env::temp_dir().join(format!("emogif-test-{}-settings", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        // Every folder exists: saving asks nothing (a question would wait
        // for a click).
        for dir in ["A", "B", "C", "C/New one"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        lang::set(Language::En);
        let entry = |name: &str, icon: &str| EmotionEntry {
            name: name.into(),
            icon: icon.into(),
            folder: root.join(name),
        };
        let mut cfg = config::load(&root);
        cfg.emotions = vec![entry("A", "😂"), entry("B", "")];
        config::save(&root, &cfg).unwrap();

        ROOT.replace(root.clone());
        ON_SAVED.set(Some(|| SAVED.store(true, Ordering::SeqCst)));
        let template = layout(false);
        let hwnd = unsafe {
            CreateDialogIndirectParamW(
                None,
                template.as_ptr() as *const DLGTEMPLATE,
                None,
                Some(dialog_proc),
                LPARAM(0),
            )
        }
        .unwrap();
        fill(hwnd, &config::load(&root), &root);
        swap_rows(hwnd, 0, 1);
        set_text(hwnd, cell(2, COL_FOLDER), &root.join("C").display().to_string());
        set_text(hwnd, cell(3, COL_NAME), "New one");
        set_text(hwnd, ID_TRIGGER, "Ctrl+Shift+G");
        select(hwnd, ID_LANGUAGE, Some(2));
        select(hwnd, ID_OUTSIDE, Some(1));
        set_text(hwnd, ID_LIBRARY, &root.join("C").display().to_string());
        assert!(save(hwnd));
        close(hwnd);
        assert!(SAVED.load(Ordering::SeqCst));

        let back = config::load(&root);
        assert_eq!(back.trigger_text, "Ctrl+Shift+G");
        assert_eq!(back.language, Language::Fr);
        assert_eq!(back.outside_text, OutsideText::Passthrough);
        assert_eq!(back.library, Some(root.join("C")));
        let rows: Vec<(&str, &str, PathBuf)> = back
            .emotions
            .iter()
            .map(|e| (e.name.as_str(), e.icon.as_str(), e.folder.clone()))
            .collect();
        assert_eq!(
            rows,
            [
                ("B", "", root.join("B")),
                ("A", "😂", root.join("A")),
                ("C", "", root.join("C")),
                // No folder: a new one, in the library folder.
                ("New one", "", root.join("C").join("New one")),
            ]
        );
        lang::set(Language::En);
        let _ = fs::remove_dir_all(&root);
    }
}
