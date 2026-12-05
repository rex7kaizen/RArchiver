//! Arayüz denetleyicisi: Slint ekranını `rarchiver-core` gezgin durumuna bağlar.
//! Android'e özgü her şey `Platform` arkasında; bu dosya masaüstünde de test edilebilir.

use crate::{MainWindow, MenuEntry, RowData, Theme, WaypointRow};
use rarchiver_core::archive::{self, ArchiveFormat, CompressOptions, Encryption};
use rarchiver_core::browser::{Action, Browser, ClipMode, Clipboard, Item, ItemKind, LongPress, Location, Tap};
use rarchiver_core::fsops::{self, Conflict};
use rarchiver_core::listing::SortKey;
use rarchiver_core::search::{self, SearchHit, SearchQuery};
use rarchiver_core::{default_waypoints, format_date, format_size, storage_usage, Ctx, Error, FileClass, Settings, ViewMode, Waypoint};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel, Weak};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub trait Platform {
    /// "Tüm dosyalara erişim" verildi mi?
    fn has_access(&self) -> bool;
    fn open_access_settings(&self);
    fn data_dir(&self) -> Option<PathBuf>;
    /// "Keep the screen from turning off"
    fn set_keep_screen_on(&self, on: bool);
}

#[derive(Clone)]
enum Op {
    Paste { clip: Clipboard, dest: PathBuf, policy: Conflict },
    Extract { archive: PathBuf, dest: PathBuf, entries: Vec<String>, base: String, password: Option<String>, policy: Conflict },
    Test { archive: PathBuf, password: Option<String> },
    OpenArchive { file: PathBuf, password: Option<String> },
}

enum Pending {
    None,
    NewFolder,
    NewFile,
    Rename(PathBuf),
    Delete(Vec<PathBuf>),
    Password(Op),
    Conflict(Op),
    Compress,
    Message,
    AddWaypoint,
    RemoveWaypoint(PathBuf),
    VolumeSize,
}

enum MenuAct {
    Act(Action, Option<usize>),
    CycleTheme,
    ToggleTime,
    MultiSelect,
    SelectAll,
    Invert,
    NewFolder,
    NewFile,
    Refresh,
    About,
    Noop,
}

enum Choice {
    Format(usize),
    Level(usize),
    Enc(usize),
    Volume(usize),
    Dest(Option<PathBuf>),
    WpIcon(u8),
    ArcReset,
}

enum JobOut {
    Done,
    Text(String, String),
}

struct Job {
    ctx: Ctx,
    slot: Arc<Mutex<Option<Result<JobOut, Error>>>>,
    retry: Option<Op>,
    done_toast: &'static str,
}

struct SearchJob {
    ctx: Ctx,
    hits: Arc<Mutex<Vec<SearchHit>>>,
    done: Arc<Mutex<bool>>,
    query: String,
    shown: usize,
}

struct ArcDlg {
    sources: Vec<PathBuf>,
    fmt: usize,
    level: usize,
    enc: usize,
    volume: usize,
    custom_volume_mb: u64,
    dest: Option<PathBuf>,
    delete: bool,
    separate: bool,
    name: String,
    password: String,
}

impl ArcDlg {
    fn fresh(sources: Vec<PathBuf>) -> Self {
        let name = archive::default_archive_name(&sources, ArchiveFormat::Zip);
        ArcDlg { sources, fmt: 1, level: 3, enc: 0, volume: 0, custom_volume_mb: 0, dest: None, delete: false, separate: false, name, password: String::new() }
    }
}

const LEVELS: [(&str, u32); 6] = [("No compression", 0), ("Fastest", 1), ("Fast", 3), ("Normal", 5), ("Maximum", 7), ("Ultra", 9)];
const VOLUMES: [(&str, u64); 6] = [("No", 0), ("1MB", 1), ("5MB", 5), ("10MB", 10), ("50MB", 50), ("100MB", 100)];
const THEME_NAMES: [&str; 3] = ["Dark Purple", "Light Lavender", "Classic"];
const WP_ICONS: [&str; 10] = ["Folder", "Storage", "Downloads", "Music", "Documents", "Camera", "Movies", "Pictures", "SD card", "Star"];

fn enc_options(f: ArchiveFormat) -> Vec<(&'static str, Encryption, bool)> {
    match f {
        ArchiveFormat::Zip => vec![
            ("Data (ZipCrypto)", Encryption::ZipCrypto, false),
            ("Data (AES-128)", Encryption::Aes128, false),
            ("Data (AES-192)", Encryption::Aes192, false),
            ("Data (AES-256)", Encryption::Aes256, false),
        ],
        ArchiveFormat::SevenZ => vec![("Data (AES-256)", Encryption::Aes256, false), ("Data and names (AES-256)", Encryption::Aes256, true)],
        _ => vec![],
    }
}

struct State {
    b: Browser,
    settings_path: Option<PathBuf>,
    search_mode: bool,
    chips: [bool; 7],
    menu: Vec<MenuAct>,
    choice: Vec<Choice>,
    wps: Vec<(Waypoint, bool)>,
    pending: Pending,
    job: Option<Job>,
    job_hidden: bool,
    search: Option<SearchJob>,
    search_empty: bool,
    arc: ArcDlg,
    archive_pick: bool,
    err_text: Option<String>,
    access: bool,
    tick: u32,
    last_back: Option<Instant>,
}

pub struct Controller {
    ui: Weak<MainWindow>,
    plat: Rc<dyn Platform>,
    st: RefCell<State>,
    timer: Timer,
    toast_timer: Timer,
}

fn action_label(a: Action, item_name: &str) -> String {
    match a {
        Action::View => "View".into(),
        Action::Open => "Open".into(),
        Action::Install => "Install".into(),
        Action::ExtractHere => "Extract here".into(),
        Action::ExtractToFolder => format!("Extract to ./{}/", archive_stem(item_name)),
        Action::ExtractTo => "Extract...".into(),
        Action::CompressZip => "Compress to *.zip".into(),
        Action::Compress7z => "Compress to *.7z".into(),
        Action::CompressDialog => "Compress...".into(),
        Action::Test => "Test".into(),
        Action::Copy => "Copy".into(),
        Action::Cut => "Cut".into(),
        Action::Delete => "Delete".into(),
        Action::Rename => "Rename".into(),
        Action::Info => "Information".into(),
        Action::AddFavorite => "Add to Favorites".into(),
        Action::RemoveFavorite => "Remove from Favorites".into(),
        Action::Share => "Share".into(),
        Action::OpenAsArchive => "Open as archive".into(),
    }
}

fn action_icon(a: Action) -> i32 {
    match a {
        Action::View | Action::OpenAsArchive => 8,
        Action::Open => 10,
        Action::Install => 13,
        Action::ExtractHere | Action::ExtractToFolder | Action::ExtractTo => 11,
        Action::CompressZip | Action::Compress7z | Action::CompressDialog => 1,
        Action::Test => 12,
        Action::Copy => 2,
        Action::Cut => 3,
        Action::Delete => 4,
        Action::Rename => 5,
        Action::Info => 6,
        Action::AddFavorite | Action::RemoveFavorite => 7,
        Action::Share => 9,
    }
}

fn glyph_for(name: &str) -> i32 {
    match name.to_lowercase().as_str() {
        "alarms" => 1,
        "android" => 2,
        "dcim" => 3,
        "documents" => 4,
        "download" | "downloads" => 5,
        "movies" => 6,
        "music" => 7,
        "pictures" => 8,
        "notifications" => 10,
        _ => 0,
    }
}

fn file_icon(name: &str, class: FileClass) -> i32 {
    if class == FileClass::Apk {
        return 0;
    }
    let l = name.to_lowercase();
    if l.ends_with(".rar") {
        return 2;
    }
    if l.ends_with(".jar") {
        return 11;
    }
    match archive::detect_by_name(name) {
        Some(ArchiveFormat::Zip) => 1,
        Some(ArchiveFormat::SevenZ) => 3,
        Some(ArchiveFormat::Tar) => 5,
        Some(ArchiveFormat::TarGz) | Some(ArchiveFormat::Gz) => 6,
        Some(ArchiveFormat::TarBz2) | Some(ArchiveFormat::Bz2) => 7,
        Some(ArchiveFormat::TarXz) | Some(ArchiveFormat::Xz) => 8,
        Some(ArchiveFormat::TarLz4) => 9,
        Some(ArchiveFormat::TarZst) => 10,
        None if class == FileClass::Archive => 1,
        None if class == FileClass::Text => 4,
        None => 0,
    }
}

fn item_info(it: &Item) -> String {
    if let Some(sub) = &it.subtitle {
        return sub.clone();
    }
    match it.kind {
        ItemKind::Up => String::new(),
        ItemKind::Folder => match it.children {
            Some(0) => "Empty".into(),
            Some(1) => "1 item".into(),
            Some(n) => format!("{n} items"),
            None => "—".into(),
        },
        ItemKind::File => format_size(it.size),
    }
}

fn letter_of(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect::<String>()).unwrap_or_else(|| "#".into())
}

fn row_of(it: &Item, dir_glyphs: bool) -> RowData {
    RowData {
        name: it.name.clone().into(),
        info: item_info(it).into(),
        date: it.modified.map(format_date).unwrap_or_default().into(),
        hidden: it.hidden,
        selected: it.selected,
        kind: match it.kind {
            ItemKind::File => 0,
            ItemKind::Folder => 1,
            ItemKind::Up => 2,
        },
        glyph: if dir_glyphs && it.kind == ItemKind::Folder { glyph_for(&it.name) } else { 0 },
        icon: if it.kind == ItemKind::File { file_icon(&it.name, it.class) } else { 0 },
        letter: letter_of(&it.name).into(),
    }
}

fn entry(label: &str, icon: i32, check: i32, trailing: bool) -> MenuEntry {
    MenuEntry { label: label.into(), icon, check, trailing }
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// Uzun yolu baştan kırp: "…ge/emulated/0/DCIM"
pub fn ellipsize_start(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let tail: String = s.chars().skip(n - (max - 1)).collect();
    format!("…{tail}")
}

fn archive_stem(name: &str) -> String {
    let l = name.to_lowercase();
    for ext in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.lz4", ".tar.zst", ".tar.zstd"] {
        if l.ends_with(ext) {
            return name[..name.len() - ext.len()].to_string();
        }
    }
    name.rsplit_once('.').map(|x| x.0.to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| format!("{name}_out"))
}

impl Controller {
    pub fn install(ui: &MainWindow, plat: Rc<dyn Platform>, start: PathBuf) -> Rc<Controller> {
        let settings_path = plat.data_dir().map(|d| d.join("settings.txt"));
        let settings = settings_path.as_ref().map(|p| Settings::load(p)).unwrap_or_default();
        ui.global::<Theme>().set_index(settings.theme as i32);
        let st = State {
            b: Browser::new(start, settings),
            settings_path,
            search_mode: false,
            chips: [false; 7],
            menu: Vec::new(),
            choice: Vec::new(),
            wps: Vec::new(),
            pending: Pending::None,
            job: None,
            job_hidden: false,
            search: None,
            search_empty: false,
            arc: ArcDlg::fresh(vec![]),
            archive_pick: false,
            err_text: None,
            access: true,
            tick: 0,
            last_back: None,
        };
        let ctl = Rc::new(Controller { ui: ui.as_weak(), plat, st: RefCell::new(st), timer: Timer::default(), toast_timer: Timer::default() });

        macro_rules! hook0 {
            ($on:ident, $m:ident) => {{
                let c = ctl.clone();
                ui.$on(move || c.$m());
            }};
        }
        macro_rules! hook1 {
            ($on:ident, $m:ident) => {{
                let c = ctl.clone();
                ui.$on(move |a| c.$m(a));
            }};
        }
        hook0!(on_back, back);
        hook0!(on_back_key, back_key);
        hook0!(on_location_tapped, wp_open);
        hook0!(on_search_open, search_open);
        hook0!(on_search_close, search_close);
        hook0!(on_search_submit, search_submit);
        hook1!(on_chip_toggled, chip_toggled);
        hook0!(on_view_open, view_open);
        hook0!(on_more_menu, more_menu);
        hook0!(on_select_all, select_all_toggle);
        hook0!(on_select_exit, select_exit);
        hook0!(on_fab_tapped, fab);
        hook0!(on_fab_folder, fab_folder);
        hook0!(on_fab_archive, fab_archive);
        hook0!(on_fab_file, fab_file);
        hook1!(on_row_tapped, row_tapped);
        hook1!(on_row_icon_tapped, row_icon_tapped);
        hook1!(on_row_long, row_long);
        hook0!(on_retry, retry);
        hook0!(on_request_permission, request_permission);
        hook1!(on_menu_picked, menu_picked);
        hook0!(on_overlay_ok, overlay_ok);
        hook0!(on_overlay_cancel, overlay_cancel);
        hook1!(on_overlay_extra, overlay_extra);
        hook0!(on_arc_pick_format, arc_pick_format);
        hook0!(on_arc_pick_level, arc_pick_level);
        hook0!(on_arc_pick_enc, arc_pick_enc);
        hook0!(on_arc_pick_volume, arc_pick_volume);
        hook0!(on_arc_pick_dest, arc_pick_dest);
        hook0!(on_arc_menu, arc_menu);
        hook0!(on_arc_toggle_delete, arc_toggle_delete);
        hook0!(on_arc_toggle_separate, arc_toggle_separate);
        hook0!(on_progress_hide, progress_hide);
        hook0!(on_keep_awake_toggled, keep_awake_toggled);
        hook1!(on_view_mode_set, view_mode_set);
        hook1!(on_sort_set, sort_set);
        hook0!(on_sort_desc_toggle, sort_desc_toggle);
        hook0!(on_hidden_toggle, hidden_toggle);
        hook1!(on_wp_picked, wp_picked);
        hook1!(on_wp_long, wp_long);
        hook0!(on_wp_add, wp_add);
        hook0!(on_wp_pick_icon, wp_pick_icon);
        hook1!(on_choice_picked, choice_picked);

        {
            let c = ctl.clone();
            ctl.timer.start(TimerMode::Repeated, Duration::from_millis(120), move || c.poll());
        }
        ctl.refresh();
        ctl
    }

    // ---------- yardımcılar ----------

    fn ui(&self) -> Option<MainWindow> {
        self.ui.upgrade()
    }

    fn save_settings(&self) {
        let st = self.st.borrow();
        if let Some(p) = &st.settings_path {
            let _ = st.b.settings.save(p);
        }
    }

    /// Kısa bildirim (Android Toast gibi), 2,5 sn.
    pub fn toast(&self, text: &str) {
        if let Some(ui) = self.ui() {
            ui.set_toast_text(text.into());
            ui.set_toast_visible(true);
            let w = self.ui.clone();
            self.toast_timer.start(TimerMode::SingleShot, Duration::from_millis(2500), move || {
                if let Some(u) = w.upgrade() {
                    u.set_toast_visible(false);
                }
            });
        }
    }

    pub fn refresh(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.access = self.plat.has_access();
            st.err_text = None;
            if st.access {
                if let Err(e) = st.b.refresh() {
                    st.err_text = Some(e.to_string());
                }
            }
        }
        self.sync();
    }

    pub fn sync(&self) {
        let Some(ui) = self.ui() else { return };
        let st = self.st.borrow();
        let b = &st.b;
        let dir_glyphs = matches!(b.location, Location::Dir(_));
        ui.set_rows(model(b.items.iter().map(|i| row_of(i, dir_glyphs)).collect::<Vec<_>>()));
        let width_dp = ui.window().size().width as f32 / ui.window().scale_factor().max(0.5);
        let max_chars = (((width_dp - 231.0) / 8.3).floor() as usize).max(8);
        ui.set_folder_name(b.title().into());
        ui.set_sub_path(ellipsize_start(&b.subtitle(), max_chars).into());
        ui.set_view_mode(match b.settings.view {
            ViewMode::List => 0,
            ViewMode::Compact => 1,
            ViewMode::Grid => 2,
        });
        ui.set_show_time(b.settings.show_time);
        ui.set_sort_key(match b.settings.sort {
            SortKey::Name => 0,
            SortKey::Modified => 1,
            SortKey::Size => 2,
            SortKey::Type => 3,
        });
        ui.set_sort_desc(b.settings.descending);
        ui.set_show_hidden(b.settings.show_hidden);
        ui.set_select_mode(b.selection_active());
        ui.set_archive_pick(st.archive_pick);
        ui.set_paste_mode(b.is_paste_mode());
        if b.is_paste_mode() {
            ui.set_select_title(
                match b.clipboard.as_ref().map(|c| &c.mode) {
                    Some(ClipMode::Extract { .. }) => "Extract",
                    Some(ClipMode::Cut) => "Move",
                    _ => "Paste",
                }
                .into(),
            );
            ui.set_select_sub(ellipsize_start(&b.current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(), max_chars + 4).into());
        } else {
            ui.set_select_title(format!("{} / {}", b.selection_count(), b.selectable_count()).into());
            ui.set_select_sub(format_size(b.selection_size()).into());
        }
        ui.set_search_mode(st.search_mode);
        ui.set_searching(st.search.as_ref().map(|s| !*s.done.lock().unwrap()).unwrap_or(false) || st.job_hidden);
        ui.set_search_empty(st.search_empty);
        ui.set_chips(model(st.chips.to_vec()));
        let (state, text) = if !st.access {
            (3, "Allow \"All files access\" so RArchiver can show your files. The list refreshes automatically when you return.".to_string())
        } else if let Some(e) = &st.err_text {
            (2, e.clone())
        } else if b.items.iter().all(|i| i.kind == ItemKind::Up) && !matches!(b.location, Location::Search { .. }) {
            (1, String::new())
        } else {
            (0, String::new())
        };
        ui.set_state(state);
        ui.set_state_text(text.into());
        ui.global::<Theme>().set_index(b.settings.theme as i32);
    }

    // ---------- yer paylaşımı yardımcıları ----------

    fn set_overlay(&self, kind: i32) {
        if let Some(ui) = self.ui() {
            ui.set_overlay(kind);
            if kind == 0 {
                ui.invoke_focus_root();
            }
        }
    }

    fn open_menu(&self, title: &str, entries: Vec<(MenuEntry, MenuAct)>) {
        let (items, acts): (Vec<_>, Vec<_>) = entries.into_iter().unzip();
        self.st.borrow_mut().menu = acts;
        if let Some(ui) = self.ui() {
            ui.set_overlay_title(title.into());
            ui.set_menu_items(model(items));
            ui.set_overlay(1);
        }
    }

    fn message(&self, title: &str, text: &str) {
        self.st.borrow_mut().pending = Pending::Message;
        if let Some(ui) = self.ui() {
            ui.set_overlay_title(title.into());
            ui.set_overlay_message(text.into());
            ui.set_ok_label("OK".into());
            ui.set_show_cancel(false);
            ui.set_overlay(3);
        }
    }

    fn confirm(&self, title: &str, text: &str, ok: &str, pending: Pending) {
        self.st.borrow_mut().pending = pending;
        if let Some(ui) = self.ui() {
            ui.set_overlay_title(title.into());
            ui.set_overlay_message(text.into());
            ui.set_ok_label(ok.into());
            ui.set_show_cancel(true);
            ui.set_overlay(3);
        }
    }

    fn ask_text(&self, title: &str, label: &str, initial: &str, ok: &str, pending: Pending) {
        self.st.borrow_mut().pending = pending;
        if let Some(ui) = self.ui() {
            ui.set_overlay_title(title.into());
            ui.set_input_label(label.into());
            ui.set_input_hint("".into());
            ui.set_input_text(initial.into());
            ui.set_ok_label(ok.into());
            ui.set_overlay(2);
        }
    }

    fn close_overlay(&self) {
        self.st.borrow_mut().pending = Pending::None;
        self.set_overlay(0);
    }

    fn open_choice(&self, label: &str, items: Vec<(String, Choice)>) {
        let (labels, choices): (Vec<_>, Vec<_>) = items.into_iter().unzip();
        self.st.borrow_mut().choice = choices;
        if let Some(ui) = self.ui() {
            ui.set_choice_label(label.into());
            ui.set_choice_items(model(labels.iter().map(|l| entry(l, 0, -1, false)).collect::<Vec<_>>()));
            ui.set_overlay(9);
        }
    }

    // ---------- üst çubuk ----------

    fn back(&self) {
        let r = self.st.borrow_mut().b.go_up();
        if let Err(e) = r {
            self.st.borrow_mut().err_text = Some(e.to_string());
        }
        self.sync();
    }

    /// Android geri tuşu: üst katmanları kapat, bir üst klasöre çık; en üstte iki kez basınca çık.
    pub fn back_key(&self) {
        let overlay = self.ui().map(|u| u.get_overlay()).unwrap_or(0);
        if overlay != 0 {
            if overlay == 5 {
                self.progress_hide();
            } else {
                self.overlay_cancel();
            }
            return;
        }
        let (search_mode, sel, paste, pick) = {
            let st = self.st.borrow();
            (st.search_mode, st.b.selection_active(), st.b.is_paste_mode(), st.archive_pick)
        };
        if search_mode {
            self.search_close();
            return;
        }
        if (sel || pick) && !paste {
            self.select_exit();
            return;
        }
        let moved = matches!(self.st.borrow_mut().b.go_up(), Ok(true));
        if moved {
            self.st.borrow_mut().last_back = None;
            self.sync();
            return;
        }
        if paste {
            self.st.borrow_mut().b.cancel_paste();
            self.sync();
            return;
        }
        let now = Instant::now();
        let again = self.st.borrow().last_back.map(|t| now.duration_since(t) < Duration::from_millis(2000)).unwrap_or(false);
        if again {
            let _ = slint::quit_event_loop();
        } else {
            self.st.borrow_mut().last_back = Some(now);
            self.toast("Press back again to exit");
        }
    }

    fn search_open(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.search_mode = true;
            st.search_empty = false;
        }
        if let Some(ui) = self.ui() {
            ui.set_search_text("".into());
        }
        self.sync();
    }

    fn search_close(&self) {
        {
            let mut st = self.st.borrow_mut();
            if let Some(s) = st.search.take() {
                s.ctx.cancel.cancel();
            }
            st.search_mode = false;
            st.search_empty = false;
            if matches!(st.b.location, Location::Search { .. }) {
                let _ = st.b.go_up();
            }
        }
        self.sync();
    }

    fn chip_toggled(&self, i: i32) {
        if let Some(c) = self.st.borrow_mut().chips.get_mut(i as usize) {
            *c = !*c;
        }
        self.sync();
    }

    fn search_submit(&self) {
        let Some(ui) = self.ui() else { return };
        let text = ui.get_search_text().to_string();
        let mut st = self.st.borrow_mut();
        let classes: Vec<FileClass> = [FileClass::Folder, FileClass::Apk, FileClass::Archive, FileClass::Audio, FileClass::Document, FileClass::Image, FileClass::Video]
            .into_iter()
            .zip(st.chips)
            .filter(|(_, on)| *on)
            .map(|(c, _)| c)
            .collect();
        if text.trim().is_empty() && classes.is_empty() {
            return;
        }
        let origin = match &st.b.location {
            Location::Dir(p) => p.clone(),
            Location::Search { origin, .. } => origin.clone(),
            Location::Archive { file, .. } => file.parent().map(|p| p.to_path_buf()).unwrap_or(st.b.start.clone()),
        };
        if let Some(old) = st.search.take() {
            old.ctx.cancel.cancel();
        }
        let ctx = Ctx::new();
        let hits = Arc::new(Mutex::new(Vec::new()));
        let done = Arc::new(Mutex::new(false));
        {
            let (ctx, hits, done) = (ctx.clone(), hits.clone(), done.clone());
            let q = SearchQuery { pattern: text.trim().to_string(), classes, max_results: 3000 };
            std::thread::spawn(move || {
                let h2 = hits.clone();
                let _ = search::search(&origin, &q, &ctx, &mut |h| h2.lock().unwrap().push(h));
                *done.lock().unwrap() = true;
            });
        }
        let q = if text.trim().is_empty() { "*".to_string() } else { text.trim().to_string() };
        st.search = Some(SearchJob { ctx, hits, done, query: q.clone(), shown: usize::MAX });
        st.search_empty = false;
        st.b.show_search_results(&q, Vec::new());
        drop(st);
        self.sync();
    }

    // ---------- görünüm / sıralama paneli ----------

    fn view_open(&self) {
        self.sync();
        self.set_overlay(10);
    }

    fn view_mode_set(&self, m: i32) {
        self.st.borrow_mut().b.settings.view = match m {
            1 => ViewMode::Compact,
            2 => ViewMode::Grid,
            _ => ViewMode::List,
        };
        self.save_settings();
        self.sync();
    }

    fn sort_set(&self, k: i32) {
        let (desc, key) = {
            let s = &self.st.borrow().b.settings;
            (
                s.descending,
                match k {
                    1 => SortKey::Modified,
                    2 => SortKey::Size,
                    3 => SortKey::Type,
                    _ => SortKey::Name,
                },
            )
        };
        let _ = self.st.borrow_mut().b.set_sort(key, desc);
        self.save_settings();
        self.sync();
    }

    fn sort_desc_toggle(&self) {
        let (k, d) = {
            let s = &self.st.borrow().b.settings;
            (s.sort, s.descending)
        };
        let _ = self.st.borrow_mut().b.set_sort(k, !d);
        self.save_settings();
        self.sync();
    }

    fn hidden_toggle(&self) {
        let _ = self.st.borrow_mut().b.toggle_hidden();
        self.save_settings();
        self.sync();
    }

    // ---------- ⋮ menüsü ----------

    fn more_menu(&self) {
        let (time, theme, sel_active, in_archive) = {
            let st = self.st.borrow();
            (st.b.settings.show_time, st.b.settings.theme, st.b.selection_active(), st.b.in_archive())
        };
        if sel_active {
            let (acts, name) = {
                let st = self.st.borrow();
                let first = st.b.items.iter().position(|i| i.selected);
                (st.b.selection_menu(), first.and_then(|i| st.b.items.get(i)).map(|i| i.name.clone()).unwrap_or_default())
            };
            let e = acts.into_iter().map(|a| (entry(&action_label(a, &name), action_icon(a), -1, false), MenuAct::Act(a, None))).collect();
            self.open_menu("Selected items", e);
            return;
        }
        let c = |b: bool| if b { 1 } else { 0 };
        let mut e: Vec<(MenuEntry, MenuAct)> = vec![
            (entry("Multi-select", 0, -1, false), MenuAct::MultiSelect),
            (entry("Select all", 0, -1, false), MenuAct::SelectAll),
            (entry("Invert selection", 0, -1, false), MenuAct::Invert),
        ];
        if !in_archive {
            e.push((entry("New folder", 14, -1, false), MenuAct::NewFolder));
            e.push((entry("New file", 15, -1, false), MenuAct::NewFile));
        }
        e.push((entry("Show date", 0, c(time), false), MenuAct::ToggleTime));
        e.push((entry(&format!("Theme: {}", THEME_NAMES[theme.min(2) as usize]), 0, -1, false), MenuAct::CycleTheme));
        e.push((entry("Refresh", 0, -1, false), MenuAct::Refresh));
        e.push((entry("About", 6, -1, false), MenuAct::About));
        self.open_menu("Menu", e);
    }

    fn select_all_toggle(&self) {
        self.st.borrow_mut().b.select_all_toggle();
        self.sync();
    }

    fn select_exit(&self) {
        {
            let mut st = self.st.borrow_mut();
            if st.b.is_paste_mode() {
                st.b.cancel_paste();
            }
            st.b.select_none();
            st.archive_pick = false;
        }
        self.sync();
    }

    fn request_permission(&self) {
        self.plat.open_access_settings();
    }

    fn retry(&self) {
        self.refresh();
    }

    // ---------- waypoint'ler ----------

    fn build_waypoints(&self) -> Vec<(Waypoint, bool)> {
        let st = self.st.borrow();
        let mut v: Vec<(Waypoint, bool)> = default_waypoints(&st.b.start).into_iter().map(|w| (w, false)).collect();
        for w in &st.b.settings.waypoints {
            v.push((w.clone(), true));
        }
        v
    }

    fn wp_open(&self) {
        let wps = self.build_waypoints();
        let rows: Vec<WaypointRow> = wps
            .iter()
            .map(|(w, custom)| WaypointRow {
                name: w.name.as_str().into(),
                path: w.path.to_string_lossy().as_ref().into(),
                usage: if w.icon == 1 || w.icon == 8 {
                    storage_usage(&w.path).map(|(f, t)| format!("{:.2}GB/\n{:.2}GB", f as f64 / 1073741824.0, t as f64 / 1073741824.0)).unwrap_or_default()
                } else {
                    String::new()
                }
                .into(),
                icon: w.icon as i32,
                custom: *custom,
            })
            .collect();
        self.st.borrow_mut().wps = wps;
        if let Some(ui) = self.ui() {
            ui.set_waypoints(model(rows));
            ui.set_overlay(11);
        }
    }

    fn wp_picked(&self, i: i32) {
        let path = self.st.borrow().wps.get(i as usize).map(|(w, _)| w.path.clone());
        self.set_overlay(0);
        if let Some(p) = path {
            let r = self.st.borrow_mut().b.go_to(p);
            if let Err(e) = r {
                self.message("Cannot open", &e.to_string());
            }
        }
        self.sync();
    }

    fn wp_long(&self, i: i32) {
        let w = self.st.borrow().wps.get(i as usize).cloned();
        if let Some((w, true)) = w {
            self.confirm("Remove waypoint", &format!("Remove \"{}\" from waypoints?", w.name), "REMOVE", Pending::RemoveWaypoint(w.path));
        }
    }

    fn wp_add(&self) {
        let (name, path) = {
            let st = self.st.borrow();
            let p = st.b.current_dir().unwrap_or(st.b.start.clone());
            (p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Storage".into()), p.to_string_lossy().into_owned())
        };
        self.st.borrow_mut().pending = Pending::AddWaypoint;
        if let Some(ui) = self.ui() {
            ui.set_wp_name(name.into());
            ui.set_wp_path(path.into());
            if ui.get_wp_icon_name().is_empty() {
                ui.set_wp_icon_name(WP_ICONS[0].into());
            }
            ui.set_overlay(12);
        }
    }

    fn wp_pick_icon(&self) {
        let items = WP_ICONS.iter().enumerate().map(|(i, n)| (n.to_string(), Choice::WpIcon(i as u8))).collect();
        self.open_choice("Icon:", items);
    }

    // ---------- FAB ----------

    fn fab(&self) {
        let (paste, pick) = {
            let st = self.st.borrow();
            (st.b.is_paste_mode(), st.archive_pick)
        };
        if paste {
            self.paste();
        } else if pick {
            let sources = self.st.borrow().b.target_paths(None);
            if sources.is_empty() {
                self.toast("Select files to archive");
            } else {
                self.open_compress_dialog(sources);
            }
        }
    }

    fn require_dir(&self) -> bool {
        if self.st.borrow().b.current_dir().is_none() {
            self.message("Not available", "Go to a regular folder first.");
            return false;
        }
        true
    }

    fn fab_folder(&self) {
        if self.require_dir() {
            self.ask_text("New folder", "New folder name:", "New Folder", "OK", Pending::NewFolder);
        }
    }

    fn fab_file(&self) {
        if self.require_dir() {
            self.ask_text("New file", "New file name:", "New File.txt", "OK", Pending::NewFile);
        }
    }

    fn fab_archive(&self) {
        if !self.require_dir() {
            return;
        }
        {
            let mut st = self.st.borrow_mut();
            st.archive_pick = true;
            st.b.set_multi_select(true);
        }
        self.sync();
        self.toast("Select files to archive");
    }

    fn paste(&self) {
        let (clip, dest) = {
            let st = self.st.borrow();
            (st.b.clipboard.clone(), st.b.current_dir())
        };
        let (Some(clip), Some(dest)) = (clip, dest) else {
            self.message("Cannot paste", "Go to a regular folder first.");
            return;
        };
        let (conflicts, op): (Vec<String>, Op) = match &clip.mode {
            ClipMode::Copy | ClipMode::Cut => (fsops::find_conflicts(&clip.paths, &dest), Op::Paste { clip: clip.clone(), dest: dest.clone(), policy: Conflict::Skip }),
            ClipMode::Extract { archive, entries, base, password } => {
                let names = top_level_names(archive, password.as_deref(), entries, base);
                let c = names.into_iter().filter(|n| dest.join(n).exists()).collect();
                (c, Op::Extract { archive: archive.clone(), dest: dest.clone(), entries: entries.clone(), base: base.clone(), password: password.clone(), policy: Conflict::Skip })
            }
        };
        self.run_or_ask_conflict(conflicts, op);
    }

    fn run_or_ask_conflict(&self, conflicts: Vec<String>, op: Op) {
        if conflicts.is_empty() {
            self.start_op(op);
            return;
        }
        let shown: Vec<_> = conflicts.iter().take(3).cloned().collect();
        let more = if conflicts.len() > 3 { format!(" and {} more", conflicts.len() - 3) } else { String::new() };
        let msg = format!("Already exists in the destination: {}{}", shown.join(", "), more);
        self.st.borrow_mut().pending = Pending::Conflict(op);
        if let Some(ui) = self.ui() {
            ui.set_overlay_title("Conflict".into());
            ui.set_overlay_message(msg.into());
            ui.set_overlay(8);
        }
    }

    // ---------- satırlar ----------

    fn row_tapped(&self, i: i32) {
        let r = self.st.borrow_mut().b.tap(i as usize);
        match r {
            Ok(Tap::ShowMenu(idx)) => {
                self.sync();
                self.file_menu(idx, false);
                return;
            }
            Ok(_) => {}
            Err(Error::NeedPassword) | Err(Error::WrongPassword) => {}
            Err(e) => {
                self.sync();
                self.message("Cannot open", &e.to_string());
                return;
            }
        }
        self.sync();
    }

    fn row_icon_tapped(&self, i: i32) {
        self.st.borrow_mut().b.tap_icon(i as usize);
        self.sync();
    }

    fn row_long(&self, i: i32) {
        let r = self.st.borrow_mut().b.long_press(i as usize);
        self.sync();
        if let LongPress::ShowMenu(idx) = r {
            self.file_menu(idx, true);
        }
    }

    fn file_menu(&self, idx: usize, extra: bool) {
        let (acts, name) = {
            let st = self.st.borrow();
            (if extra { st.b.extra_menu(idx) } else { st.b.main_menu(idx) }, st.b.items.get(idx).map(|i| i.name.clone()).unwrap_or_default())
        };
        if acts.is_empty() {
            return;
        }
        let e = acts.into_iter().map(|a| (entry(&action_label(a, &name), action_icon(a), -1, a == Action::Open), MenuAct::Act(a, Some(idx)))).collect();
        self.open_menu(&name, e);
    }

    fn menu_picked(&self, i: i32) {
        let act = {
            let mut st = self.st.borrow_mut();
            let i = i as usize;
            if i >= st.menu.len() {
                return;
            }
            std::mem::replace(&mut st.menu[i], MenuAct::Noop)
        };
        self.set_overlay(0);
        match act {
            MenuAct::Noop => {}
            MenuAct::Act(a, idx) => self.do_action(a, idx),
            MenuAct::ToggleTime => {
                {
                    let mut st = self.st.borrow_mut();
                    st.b.settings.show_time = !st.b.settings.show_time;
                }
                self.save_settings();
                self.sync();
            }
            MenuAct::CycleTheme => {
                {
                    let mut st = self.st.borrow_mut();
                    st.b.settings.theme = (st.b.settings.theme + 1) % 3;
                }
                self.save_settings();
                self.sync();
            }
            MenuAct::MultiSelect => {
                self.st.borrow_mut().b.set_multi_select(true);
                self.sync();
            }
            MenuAct::SelectAll => {
                {
                    let mut st = self.st.borrow_mut();
                    st.b.multi_select = true;
                    st.b.select_all();
                }
                self.sync();
            }
            MenuAct::Invert => {
                self.st.borrow_mut().b.invert_selection();
                self.sync();
            }
            MenuAct::NewFolder => self.fab_folder(),
            MenuAct::NewFile => self.fab_file(),
            MenuAct::Refresh => self.refresh(),
            MenuAct::About => self.message("RArchiver", "Archive and file manager written in Rust.\nVersion 0.0.6 (M3)\nFormats: ZIP, 7z, TAR, TAR.GZ, TAR.BZ2, TAR.XZ, TAR.LZ4, TAR.ZSTD, GZ, BZ2, XZ"),
        }
    }

    fn do_action(&self, a: Action, idx: Option<usize>) {
        let (paths, inner, cur_dir, name, archive_file, base, password) = {
            let st = self.st.borrow();
            let name = idx.and_then(|i| st.b.items.get(i)).map(|i| i.name.clone()).unwrap_or_default();
            (st.b.target_paths(idx), st.b.target_inner_paths(idx), st.b.current_dir(), name, st.b.archive_file(), st.b.archive_inner(), st.b.archive_password())
        };
        match a {
            Action::View | Action::Open | Action::OpenAsArchive => {
                if let (Action::Open, Some(f)) = (a, idx.and_then(|i| self.st.borrow().b.items.get(i).cloned())) {
                    if f.class != FileClass::Archive && archive::detect_by_name(&f.name).is_none() {
                        self.message("Not available yet", "Opening files with other apps arrives in a later version (needs a FileProvider).");
                        return;
                    }
                }
                if let Some(p) = paths.first() {
                    self.start_op(Op::OpenArchive { file: p.clone(), password: None });
                }
            }
            Action::Install | Action::Share => self.message("Not available yet", "This feature arrives in a later version (needs a FileProvider)."),
            Action::ExtractHere | Action::ExtractToFolder => {
                let (archive, entries, base_, pw, dest) = if let Some(af) = archive_file {
                    let dest = af.parent().map(|p| p.to_path_buf()).unwrap_or_default();
                    (af, inner, base, password, dest)
                } else {
                    let Some(ar) = paths.first().cloned() else { return };
                    let Some(cur) = cur_dir else { return };
                    let dest = if a == Action::ExtractToFolder { cur.join(archive_stem(&ar.file_name().unwrap_or_default().to_string_lossy())) } else { cur };
                    (ar, Vec::new(), String::new(), None, dest)
                };
                let names = top_level_names(&archive, pw.as_deref(), &entries, &base_);
                let conflicts: Vec<String> = names.into_iter().filter(|n| dest.join(n).exists()).collect();
                let op = Op::Extract { archive, dest, entries, base: base_, password: pw, policy: Conflict::Skip };
                self.run_or_ask_conflict(conflicts, op);
            }
            Action::ExtractTo => {
                {
                    let mut st = self.st.borrow_mut();
                    if let Some(af) = archive_file {
                        st.b.begin_extract_to(af, inner, base, password);
                    } else if let Some(p) = paths.first().cloned() {
                        st.b.begin_extract_to(p, Vec::new(), String::new(), None);
                    }
                }
                self.sync();
            }
            Action::Test => {
                if let Some(p) = paths.first() {
                    self.start_op(Op::Test { archive: p.clone(), password: None });
                }
            }
            Action::Copy => {
                self.st.borrow_mut().b.begin_copy(idx);
                self.sync();
            }
            Action::Cut => {
                self.st.borrow_mut().b.begin_cut(idx);
                self.sync();
            }
            Action::Delete => {
                if paths.is_empty() {
                    return;
                }
                let msg = if paths.len() == 1 { format!("Delete \"{name}\"? This cannot be undone.") } else { format!("Delete {} items? This cannot be undone.", paths.len()) };
                self.confirm("Delete", &msg, "DELETE", Pending::Delete(paths));
            }
            Action::Rename => {
                if let Some(p) = paths.first() {
                    let n = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    self.ask_text("Rename", "New name:", &n, "OK", Pending::Rename(p.clone()));
                }
            }
            Action::Info => self.show_info(paths),
            Action::AddFavorite | Action::RemoveFavorite => {
                if let Some(p) = paths.first().cloned() {
                    {
                        let mut st = self.st.borrow_mut();
                        if a == Action::AddFavorite {
                            let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                            st.b.settings.add_waypoint(Waypoint::new(&n, 0, p));
                        } else {
                            st.b.settings.remove_waypoint(&p);
                        }
                    }
                    self.save_settings();
                    self.toast(if a == Action::AddFavorite { "Added to Favorites" } else { "Removed from Favorites" });
                }
                self.sync();
            }
            Action::CompressZip => self.quick_compress(paths, ArchiveFormat::Zip),
            Action::Compress7z => self.quick_compress(paths, ArchiveFormat::SevenZ),
            Action::CompressDialog => self.open_compress_dialog(paths),
        }
    }

    // ---------- sıkıştırma ----------

    fn quick_compress(&self, sources: Vec<PathBuf>, fmt: ArchiveFormat) {
        let Some(cur) = self.st.borrow().b.current_dir() else {
            self.message("Cannot compress", "Go to a regular folder first.");
            return;
        };
        if sources.is_empty() {
            return;
        }
        let out = fsops::unique_path(&cur, &archive::default_archive_name(&sources, fmt));
        let opts = CompressOptions { format: fmt, ..Default::default() };
        self.run_job("Compressing:", None, "Archive successfully created", move |ctx| {
            archive::compress(&sources, &out, &opts, ctx)?;
            Ok(JobOut::Done)
        });
    }

    fn open_compress_dialog(&self, sources: Vec<PathBuf>) {
        if sources.is_empty() || !self.require_dir() {
            return;
        }
        {
            let mut st = self.st.borrow_mut();
            st.arc = ArcDlg::fresh(sources);
            st.pending = Pending::Compress;
        }
        self.arc_show();
    }

    fn arc_show(&self) {
        let Some(ui) = self.ui() else { return };
        {
            let st = self.st.borrow();
            let a = &st.arc;
            let fmt = ArchiveFormat::ALL[a.fmt];
            let encs = enc_options(fmt);
            ui.set_input_text(a.name.as_str().into());
            ui.set_arc_password(a.password.as_str().into());
            ui.set_arc_format(fmt.label().into());
            ui.set_arc_level(LEVELS[a.level].0.into());
            ui.set_arc_enc_visible(!encs.is_empty());
            ui.set_arc_enc(encs.get(a.enc).map(|e| e.0).unwrap_or("").into());
            ui.set_arc_pw_visible(fmt.supports_password());
            ui.set_arc_volume(if a.volume == VOLUMES.len() { format!("{}MB", a.custom_volume_mb) } else { VOLUMES[a.volume].0.to_string() }.into());
            ui.set_arc_delete(a.delete);
            ui.set_arc_separate(a.separate);
            ui.set_arc_sep_ok(a.sources.len() > 1);
        }
        ui.set_overlay(6);
    }

    fn arc_capture(&self) {
        let Some(ui) = self.ui() else { return };
        let mut st = self.st.borrow_mut();
        st.arc.name = ui.get_input_text().to_string();
        st.arc.password = ui.get_arc_password().to_string();
    }

    fn arc_pick_format(&self) {
        self.arc_capture();
        let items = ArchiveFormat::ALL.iter().enumerate().map(|(i, f)| (f.label().to_string(), Choice::Format(i))).collect();
        self.open_choice("Archive format:", items);
    }

    fn arc_pick_level(&self) {
        self.arc_capture();
        let items = LEVELS.iter().enumerate().map(|(i, l)| (l.0.to_string(), Choice::Level(i))).collect();
        self.open_choice("Compression level:", items);
    }

    fn arc_pick_enc(&self) {
        self.arc_capture();
        let fmt = ArchiveFormat::ALL[self.st.borrow().arc.fmt];
        let items = enc_options(fmt).iter().enumerate().map(|(i, e)| (e.0.to_string(), Choice::Enc(i))).collect();
        self.open_choice("Encryption:", items);
    }

    fn arc_pick_volume(&self) {
        self.arc_capture();
        let mut items: Vec<(String, Choice)> = VOLUMES.iter().enumerate().map(|(i, v)| (v.0.to_string(), Choice::Volume(i))).collect();
        items.push(("Other size...".into(), Choice::Volume(VOLUMES.len())));
        self.open_choice("Split into volumes:", items);
    }

    fn arc_pick_dest(&self) {
        self.arc_capture();
        let wps = self.build_waypoints();
        let mut items: Vec<(String, Choice)> = vec![("Current folder".into(), Choice::Dest(None))];
        for (w, _) in wps {
            items.push((w.name.clone(), Choice::Dest(Some(w.path))));
        }
        self.open_choice("Save to:", items);
    }

    fn arc_menu(&self) {
        self.arc_capture();
        self.open_choice("Options:", vec![("Reset to defaults".into(), Choice::ArcReset)]);
    }

    fn arc_toggle_delete(&self) {
        let mut st = self.st.borrow_mut();
        st.arc.delete = !st.arc.delete;
        if let Some(ui) = self.ui() {
            ui.set_arc_delete(st.arc.delete);
        }
    }

    fn arc_toggle_separate(&self) {
        let mut st = self.st.borrow_mut();
        st.arc.separate = !st.arc.separate;
        if let Some(ui) = self.ui() {
            ui.set_arc_separate(st.arc.separate);
        }
    }

    fn choice_picked(&self, i: i32) {
        let ch = {
            let mut st = self.st.borrow_mut();
            let i = i as usize;
            if i >= st.choice.len() {
                return;
            }
            std::mem::replace(&mut st.choice[i], Choice::ArcReset)
        };
        match ch {
            Choice::Format(f) => {
                let mut st = self.st.borrow_mut();
                let old = ArchiveFormat::ALL[st.arc.fmt];
                st.arc.fmt = f;
                st.arc.enc = 0;
                let new = ArchiveFormat::ALL[f];
                let ext_old = format!(".{}", old.extension());
                if st.arc.name.to_lowercase().ends_with(&ext_old) {
                    let keep = st.arc.name.len() - ext_old.len();
                    st.arc.name = format!("{}.{}", &st.arc.name[..keep], new.extension());
                }
            }
            Choice::Level(l) => self.st.borrow_mut().arc.level = l,
            Choice::Enc(e) => self.st.borrow_mut().arc.enc = e,
            Choice::Volume(v) => {
                if v == VOLUMES.len() {
                    self.ask_text("Volume size", "Size in MB:", "20", "OK", Pending::VolumeSize);
                    return;
                }
                self.st.borrow_mut().arc.volume = v;
            }
            Choice::Dest(d) => {
                let mut st = self.st.borrow_mut();
                let fname = Path::new(&st.arc.name).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| st.arc.name.clone());
                st.arc.name = match &d {
                    Some(p) => p.join(fname).to_string_lossy().into_owned(),
                    None => fname,
                };
                st.arc.dest = d;
            }
            Choice::WpIcon(i) => {
                if let Some(ui) = self.ui() {
                    ui.set_wp_icon_name(WP_ICONS[i as usize].into());
                    ui.set_overlay(12);
                }
                self.st.borrow_mut().pending = Pending::AddWaypoint;
                return;
            }
            Choice::ArcReset => {
                let mut st = self.st.borrow_mut();
                let sources = std::mem::take(&mut st.arc.sources);
                st.arc = ArcDlg::fresh(sources);
            }
        }
        self.st.borrow_mut().pending = Pending::Compress;
        self.arc_show();
    }

    fn finish_compress_dialog(&self) {
        self.arc_capture();
        let (sources, fmt, level, enc, volume, dest, delete, separate, raw_name, pw, cur) = {
            let st = self.st.borrow();
            let a = &st.arc;
            (
                a.sources.clone(),
                ArchiveFormat::ALL[a.fmt],
                LEVELS[a.level].1,
                enc_options(ArchiveFormat::ALL[a.fmt]).get(a.enc).cloned(),
                if a.volume == VOLUMES.len() { a.custom_volume_mb } else { VOLUMES[a.volume].1 },
                a.dest.clone(),
                a.delete,
                a.separate,
                a.name.trim().to_string(),
                a.password.clone(),
                st.b.current_dir(),
            )
        };
        let Some(cur) = cur else { return };
        let p = PathBuf::from(&raw_name);
        let (dir, fname) = if raw_name.contains('/') {
            (p.parent().map(|x| x.to_path_buf()).unwrap_or(cur.clone()), p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
        } else {
            (dest.unwrap_or(cur), raw_name.clone())
        };
        if let Err(e) = fsops::validate_name(&fname) {
            self.message("Invalid name", &e.to_string());
            return;
        }
        let opts = CompressOptions {
            format: fmt,
            level,
            password: if fmt.supports_password() && !pw.is_empty() { Some(pw) } else { None },
            encrypt_names: enc.map(|e| e.2).unwrap_or(false),
            delete_sources: delete,
            encryption: enc.map(|e| e.1).unwrap_or_default(),
            volume_size: if volume > 0 { Some(volume * 1024 * 1024) } else { None },
        };
        self.close_overlay();
        {
            let mut st = self.st.borrow_mut();
            st.archive_pick = false;
            st.b.select_none();
        }
        if separate && sources.len() > 1 {
            self.run_job("Compressing:", None, "Archives successfully created", move |ctx| {
                archive::compress_separate(&sources, &dir, &opts, ctx)?;
                Ok(JobOut::Done)
            });
        } else {
            let out = dir.join(&fname);
            self.run_job("Compressing:", None, "Archive successfully created", move |ctx| {
                archive::compress(&sources, &out, &opts, ctx)?;
                Ok(JobOut::Done)
            });
        }
    }

    // ---------- bilgi ----------

    fn show_info(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.run_job("Information", None, "", move |ctx| {
            let d = fsops::info(&paths, ctx)?;
            let mut t = String::new();
            if let Some((name, path, is_dir, mtime)) = &d.single {
                t += &format!("Name: {name}\nPath: {path}\nType: {}\n", if *is_dir { "Folder" } else { "File" });
                if let Some(m) = mtime {
                    t += &format!("Modified: {}\n", format_date(*m));
                }
            } else {
                t += &format!("{} items selected\n", d.count);
            }
            t += &format!("Size: {} ({} bytes)\n", format_size(d.stats.bytes), d.stats.bytes);
            if d.single.as_ref().map(|s| s.2).unwrap_or(true) {
                t += &format!("Contains: {} files, {} folders", d.stats.files, d.stats.dirs.saturating_sub(if d.single.is_some() { 1 } else { 0 }));
            }
            Ok(JobOut::Text("Information".into(), t))
        });
    }

    // ---------- yer paylaşımı sonuçları ----------

    fn overlay_ok(&self) {
        let Some(ui) = self.ui() else { return };
        let input = ui.get_input_text().to_string();
        let pending = std::mem::replace(&mut self.st.borrow_mut().pending, Pending::None);
        match pending {
            Pending::None | Pending::Message => self.set_overlay(0),
            Pending::NewFolder | Pending::NewFile => {
                let Some(dir) = self.st.borrow().b.current_dir() else { return };
                let is_folder = matches!(pending, Pending::NewFolder);
                let r = if is_folder { fsops::create_dir(&dir, &input) } else { fsops::create_file(&dir, &input) };
                self.set_overlay(0);
                match r {
                    Ok(_) => {
                        self.refresh();
                        self.toast(if is_folder { "Folder created" } else { "File created" });
                    }
                    Err(e) => self.message("Cannot create", &e.to_string()),
                }
            }
            Pending::Rename(p) => {
                let r = fsops::rename(&p, &input);
                self.set_overlay(0);
                match r {
                    Ok(_) => self.refresh(),
                    Err(e) => self.message("Cannot rename", &e.to_string()),
                }
            }
            Pending::Delete(paths) => {
                self.set_overlay(0);
                self.run_job("Deleting:", None, "Deleted", move |ctx| {
                    fsops::delete(&paths, ctx)?;
                    Ok(JobOut::Done)
                });
            }
            Pending::Password(op) => {
                let pw = Some(input);
                let op = match op {
                    Op::Extract { archive, dest, entries, base, policy, .. } => Op::Extract { archive, dest, entries, base, password: pw, policy },
                    Op::Test { archive, .. } => Op::Test { archive, password: pw },
                    Op::OpenArchive { file, .. } => Op::OpenArchive { file, password: pw },
                    other => other,
                };
                ui.set_input_text("".into());
                self.set_overlay(0);
                self.start_op(op);
            }
            Pending::Compress => {
                self.st.borrow_mut().pending = Pending::Compress;
                self.finish_compress_dialog();
            }
            Pending::VolumeSize => {
                if let Ok(mb) = input.trim().parse::<u64>() {
                    if mb > 0 {
                        let mut st = self.st.borrow_mut();
                        st.arc.custom_volume_mb = mb;
                        st.arc.volume = VOLUMES.len();
                    }
                }
                self.st.borrow_mut().pending = Pending::Compress;
                self.arc_show();
            }
            Pending::AddWaypoint => {
                let name = ui.get_wp_name().to_string();
                let path = PathBuf::from(ui.get_wp_path().to_string());
                let icon = WP_ICONS.iter().position(|n| *n == ui.get_wp_icon_name().as_str()).unwrap_or(0) as u8;
                if name.trim().is_empty() || !path.is_dir() {
                    self.message("Cannot add", "Enter a name and an existing folder path.");
                } else {
                    self.st.borrow_mut().b.settings.add_waypoint(Waypoint::new(name.trim(), icon, path));
                    self.save_settings();
                    self.set_overlay(0);
                    self.toast("Waypoint added");
                }
            }
            Pending::RemoveWaypoint(p) => {
                self.st.borrow_mut().b.settings.remove_waypoint(&p);
                self.save_settings();
                self.set_overlay(0);
                self.wp_open();
            }
            Pending::Conflict(_) => {}
        }
        if self.ui().map(|u| u.get_overlay() == 0).unwrap_or(false) {
            self.sync();
        }
    }

    fn overlay_cancel(&self) {
        let Some(ui) = self.ui() else { return };
        match ui.get_overlay() {
            5 => {
                if let Some(j) = &self.st.borrow().job {
                    j.ctx.cancel.cancel();
                }
                ui.set_progress_current("Cancelling...".into());
            }
            9 => {
                if matches!(self.st.borrow().pending, Pending::AddWaypoint) {
                    ui.set_overlay(12);
                } else {
                    self.arc_show();
                }
            }
            2 if matches!(self.st.borrow().pending, Pending::VolumeSize) => {
                self.st.borrow_mut().pending = Pending::Compress;
                self.arc_show();
            }
            _ => {
                self.close_overlay();
                self.sync();
            }
        }
    }

    fn overlay_extra(&self, choice: i32) {
        let pending = std::mem::replace(&mut self.st.borrow_mut().pending, Pending::None);
        self.set_overlay(0);
        let Pending::Conflict(op) = pending else { return };
        let policy = match choice {
            0 => Conflict::Skip,
            1 => Conflict::Overwrite,
            _ => Conflict::KeepBoth,
        };
        let op = match op {
            Op::Paste { clip, dest, .. } => Op::Paste { clip, dest, policy },
            Op::Extract { archive, dest, entries, base, password, .. } => Op::Extract { archive, dest, entries, base, password, policy },
            other => other,
        };
        self.start_op(op);
    }

    fn progress_hide(&self) {
        self.st.borrow_mut().job_hidden = true;
        self.set_overlay(0);
        self.sync();
    }

    fn keep_awake_toggled(&self) {
        if let Some(ui) = self.ui() {
            let on = !ui.get_keep_awake();
            ui.set_keep_awake(on);
            self.plat.set_keep_screen_on(on);
        }
    }

    // ---------- işler ----------

    fn start_op(&self, op: Op) {
        let retry = Some(op.clone());
        match op {
            Op::OpenArchive { file, password } => {
                let r = self.st.borrow_mut().b.open_archive(&file, password);
                match r {
                    Ok(()) => self.sync(),
                    Err(e @ (Error::NeedPassword | Error::WrongPassword)) => self.ask_password(&e, Op::OpenArchive { file, password: None }),
                    Err(e) => {
                        self.sync();
                        self.message("Cannot open archive", &e.to_string());
                    }
                }
            }
            Op::Paste { clip, dest, policy } => {
                let (title, done) = match clip.mode {
                    ClipMode::Cut => ("Moving:", "Moved"),
                    _ => ("Copying:", "Copied"),
                };
                self.run_job(title, retry, done, move |ctx| {
                    match clip.mode {
                        ClipMode::Cut => fsops::move_(&clip.paths, &dest, policy, ctx)?,
                        _ => fsops::copy(&clip.paths, &dest, policy, ctx)?,
                    }
                    Ok(JobOut::Done)
                });
                self.st.borrow_mut().b.cancel_paste();
            }
            Op::Extract { archive, dest, entries, base, password, policy } => {
                let single = matches!(archive::detect(&archive), Some(ArchiveFormat::Gz | ArchiveFormat::Bz2 | ArchiveFormat::Xz));
                self.run_job("Extracting:", retry, if single { "Successfully decompressed" } else { "Archive successfully extracted" }, move |ctx| {
                    archive::extract(&archive, &dest, &entries, &base, password.as_deref(), policy, ctx)?;
                    Ok(JobOut::Done)
                });
                self.st.borrow_mut().b.cancel_paste();
            }
            Op::Test { archive, password } => {
                self.run_job("Testing:", retry, "", move |ctx| {
                    let r = archive::test(&archive, password.as_deref(), ctx)?;
                    let body = if r.errors.is_empty() { format!("{} items tested, no errors.", r.checked) } else { format!("{} items tested, {} errors:\n{}", r.checked, r.errors.len(), r.errors.join("\n")) };
                    Ok(JobOut::Text("Test result".into(), body))
                });
            }
        }
    }

    fn ask_password(&self, why: &Error, op: Op) {
        self.st.borrow_mut().pending = Pending::Password(op);
        if let Some(ui) = self.ui() {
            ui.set_overlay_title("Password".into());
            ui.set_overlay_message(
                match why {
                    Error::WrongPassword => "Wrong password, try again.",
                    _ => "This archive is password protected.",
                }
                .into(),
            );
            ui.set_input_text("".into());
            ui.set_overlay(4);
        }
    }

    fn run_job(&self, title: &str, retry: Option<Op>, done_toast: &'static str, work: impl FnOnce(&Ctx) -> Result<JobOut, Error> + Send + 'static) {
        let ctx = Ctx::new();
        let slot: Arc<Mutex<Option<Result<JobOut, Error>>>> = Arc::new(Mutex::new(None));
        {
            let (ctx, slot) = (ctx.clone(), slot.clone());
            std::thread::spawn(move || {
                let r = work(&ctx);
                *slot.lock().unwrap() = Some(r);
            });
        }
        {
            let mut st = self.st.borrow_mut();
            st.job = Some(Job { ctx, slot, retry, done_toast });
            st.job_hidden = false;
            st.b.select_none();
            st.archive_pick = false;
        }
        if let Some(ui) = self.ui() {
            ui.set_overlay_title(title.into());
            ui.set_progress_value(0.0);
            ui.set_progress_current("".into());
            ui.set_progress_percent("0%".into());
            ui.set_overlay(5);
        }
        self.sync();
    }

    /// Her 120 ms: iş ilerlemesi, arama sonuçları ve izin kontrolü.
    fn poll(&self) {
        enum Next {
            None,
            Finished(Result<JobOut, Error>, Option<Op>, &'static str),
        }
        let mut next = Next::None;
        {
            let mut st = self.st.borrow_mut();
            st.tick = st.tick.wrapping_add(1);
            let hidden = st.job_hidden;
            if let Some(job) = &st.job {
                let snap = job.ctx.progress.snapshot();
                if let Some(ui) = self.ui() {
                    if ui.get_overlay() == 5 && !hidden && !job.ctx.cancel.is_cancelled() {
                        ui.set_progress_value(snap.fraction());
                        ui.set_progress_current(snap.current.as_str().into());
                        ui.set_progress_percent(format!("{}%", (snap.fraction() * 100.0).round() as u32).into());
                    }
                }
                let res = job.slot.lock().unwrap().take();
                if let Some(r) = res {
                    let (retry, toast) = (job.retry.clone(), job.done_toast);
                    st.job = None;
                    st.job_hidden = false;
                    next = Next::Finished(r, retry, toast);
                }
            }
        }
        if let Next::Finished(r, retry, toast) = next {
            self.finish_job(r, retry, toast);
        }

        let upd = {
            let mut st = self.st.borrow_mut();
            let mut upd = None;
            if let Some(s) = &mut st.search {
                let done = *s.done.lock().unwrap();
                let hits = s.hits.lock().unwrap();
                if hits.len() != s.shown || done {
                    s.shown = hits.len();
                    upd = Some((s.query.clone(), hits.clone(), done));
                }
            }
            upd
        };
        if let Some((q, hits, done)) = upd {
            {
                let mut st = self.st.borrow_mut();
                let empty = hits.is_empty();
                st.b.show_search_results(&q, hits);
                if done {
                    st.search = None;
                    st.search_empty = empty;
                }
            }
            self.sync();
        }

        let need = {
            let st = self.st.borrow();
            !st.access && st.tick % 8 == 0
        };
        if need && self.plat.has_access() {
            self.refresh();
        }
    }

    fn finish_job(&self, r: Result<JobOut, Error>, retry: Option<Op>, done_toast: &'static str) {
        if let Some(ui) = self.ui() {
            if ui.get_keep_awake() {
                ui.set_keep_awake(false);
                self.plat.set_keep_screen_on(false);
            }
        }
        match r {
            Ok(JobOut::Done) => {
                self.set_overlay(0);
                self.refresh();
                if !done_toast.is_empty() {
                    self.toast(done_toast);
                }
            }
            Ok(JobOut::Text(title, body)) => {
                self.refresh();
                self.st.borrow_mut().pending = Pending::Message;
                if let Some(ui) = self.ui() {
                    ui.set_overlay_title(title.as_str().into());
                    ui.set_overlay_message(body.as_str().into());
                    ui.set_overlay(7);
                }
            }
            Err(Error::Cancelled) => {
                self.set_overlay(0);
                self.refresh();
            }
            Err(e @ (Error::NeedPassword | Error::WrongPassword)) if retry.is_some() => {
                self.refresh();
                self.ask_password(&e, retry.unwrap());
            }
            Err(e) => {
                self.refresh();
                self.message("Error", &e.to_string());
            }
        }
    }
}

/// Çıkarılacak öğelerin hedefteki üst düzey adları (çakışma denetimi için).
fn top_level_names(archive_file: &Path, password: Option<&str>, entries: &[String], base: &str) -> Vec<String> {
    let Ok(list) = archive::list(archive_file, password) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for e in list {
        let selected = entries.is_empty() || entries.iter().any(|s| e.path == *s || e.path.starts_with(&format!("{s}/")));
        if !selected {
            continue;
        }
        let rel = if base.is_empty() { Some(e.path.as_str()) } else { e.path.strip_prefix(&format!("{base}/")) };
        if let Some(rel) = rel {
            let first = rel.split('/').next().unwrap_or("").to_string();
            if !first.is_empty() && !out.contains(&first) {
                out.push(first);
            }
        }
    }
    out
}
