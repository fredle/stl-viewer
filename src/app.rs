//! The window: a toolbar, the 3D view and the info column. Loading,
//! snapshots and conversions run on worker threads; the view itself is
//! drawn by `viewport` with OpenGL.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Layout, Pos2, Rect, RichText, Sense, Stroke, pos2, vec2};

use crate::camera::{Camera, PRESETS, ViewPreset};
use crate::export::{EXPORT_FORMATS, ExportFormat};
use crate::formats::{self, Format, LoadError};
use crate::repair::Repaired;
use crate::i18n::{Lang, Strings, fill};
use crate::license;
use crate::math::{self, Vec3};
use crate::mesh::{self, Axis, Check, Mat3, Mesh, Shading, Stats};
use crate::scene::{DISPLAY_MODES, DisplayMode, Look, Placement};
use crate::shots::Shots;
use crate::theme::{self, Icon, Palette};
use crate::viewport::{self, GpuData};

const WIDTH: f32 = 1200.0;
const HEIGHT: f32 = 780.0;
/// How many scenes screenshot mode captures (see `show_scene`).
const SHOT_SCENES: usize = 4;
/// Faces folding more than this get a hard edge in smooth shading.
const CREASE_DEGREES: f32 = 35.0;
/// Width of saved snapshots, in pixels.
const SNAPSHOT_WIDTH: u32 = 1920;
/// The app's Microsoft Store ID, for the "Rate it on the Store" line (src/rate.rs).
const STORE_ID: &str = "XP9LKWNB4DM35P";

/// The app's own icon for the title bar and taskbar, drawn by
/// `assets/make-icon.ps1`. Without it the window shows egui's logo.
fn window_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../assets/icon-64.rgba").to_vec(),
        width: 64,
        height: 64,
    }
}

pub fn run(args: Vec<String>) -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("3D Viewer - STL, 3MF & OBJ")
        .with_inner_size([WIDTH, HEIGHT])
        .with_min_inner_size([900.0, 620.0])
        .with_drag_and_drop(true)
        .with_icon(window_icon());
    let options = eframe::NativeOptions {
        viewport,
        depth_buffer: 24,
        multisampling: 4,
        ..Default::default()
    };
    eframe::run_native(
        "3D Viewer - STL, 3MF & OBJ",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(&args, &cc.egui_ctx)))),
    )
}

// ------------------------------------------------------------ plain logic

/// Index of the file `step` places from `current` in `names`, wrapping
/// round. Names are compared without case, as Explorer sorts them.
pub fn sibling_index(names: &[String], current: &str, step: i32) -> Option<usize> {
    let i = names.iter().position(|n| n.eq_ignore_ascii_case(current))? as i32;
    let n = names.len() as i32;
    if n < 2 {
        return None;
    }
    Some((i + step).rem_euclid(n) as usize)
}

/// The model file next to `path` in its folder, `step` places on.
fn sibling(path: &Path, step: i32) -> Option<PathBuf> {
    let dir = path.parent()?;
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_file() && Format::from_path(&e.path()).is_some())
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    let current = path.file_name()?.to_str()?;
    sibling_index(&names, current, step).map(|i| dir.join(&names[i]))
}

/// A length in millimetres for display, in mm or inches.
pub fn length_text(mm: f64, inches: bool) -> String {
    if inches {
        format!("{:.3} in", mm / 25.4)
    } else if mm.abs() >= 1000.0 {
        format!("{:.0} mm", mm)
    } else if mm.abs() >= 100.0 {
        format!("{:.1} mm", mm)
    } else {
        format!("{:.2} mm", mm)
    }
}

/// Volume from cubic millimetres: cm³ (millilitres) or cubic inches.
pub fn volume_text(mm3: f64, inches: bool) -> String {
    if inches {
        format!("{:.2} in³", mm3 / 16_387.064)
    } else {
        format!("{:.2} cm³", mm3 / 1000.0)
    }
}

/// Area from square millimetres: cm² or square inches.
pub fn area_text(mm2: f64, inches: bool) -> String {
    if inches {
        format!("{:.2} in²", mm2 / 645.16)
    } else {
        format!("{:.2} cm²", mm2 / 100.0)
    }
}

/// 1234567 as "1,234,567".
pub fn count_text(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn size_text(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.0} KB", b as f64 / 1024.0),
        b => format!("{b} B"),
    }
}

/// What the print check says, in a few words.
pub fn check_summary(c: &Check, t: &Strings) -> (String, bool) {
    if c.is_clean() {
        return (t.check_ok.to_owned(), true);
    }
    if c.inside_out {
        return (t.check_inside_out.to_owned(), false);
    }
    let text = match (c.open_edges > 0, c.flipped_faces > 0) {
        (true, true) => t.check_holes_flipped,
        (true, false) => t.check_holes,
        (false, true) => t.check_flipped,
        (false, false) => t.check_nonmanifold,
    };
    (text.to_owned(), false)
}

/// A load failure in the user's language.
fn load_error_text(t: &Strings, e: &LoadError) -> String {
    match e {
        LoadError::Io(e) => fill(t.err_read, &[("e", e)]),
        LoadError::Unsupported => t.err_unsupported.to_owned(),
        LoadError::Invalid(why) => fill(t.err_damaged, &[("e", why)]),
        LoadError::Empty => t.err_empty.to_owned(),
        LoadError::TooBig => t.err_too_big.to_owned(),
    }
}

fn mode_label(t: &Strings, mode: DisplayMode) -> &'static str {
    match mode {
        DisplayMode::Solid => t.mode_solid,
        DisplayMode::Edges => t.mode_edges,
        DisplayMode::Wireframe => t.mode_wire,
        DisplayMode::SeeThrough => t.mode_xray,
    }
}

fn preset_label(t: &Strings, preset: ViewPreset) -> &'static str {
    match preset {
        ViewPreset::Front => t.view_front,
        ViewPreset::Back => t.view_back,
        ViewPreset::Left => t.view_left,
        ViewPreset::Right => t.view_right,
        ViewPreset::Top => t.view_top,
        ViewPreset::Bottom => t.view_bottom,
        ViewPreset::Iso => "3D",
    }
}

/// Everything the loader thread hands over, ready to show.
struct Prepared {
    mesh: Arc<Mesh>,
    stats: Stats,
    shading: Arc<Shading>,
    gpu: GpuData,
}

fn prepare(mesh: Mesh) -> Prepared {
    let stats = mesh::stats(&mesh);
    let shading = mesh::shading(&mesh, CREASE_DEGREES);
    let gpu = GpuData::build(&mesh, &shading);
    Prepared { mesh: Arc::new(mesh), stats, shading: Arc::new(shading), gpu }
}

enum LoadMsg {
    Ready(Box<Prepared>, Duration),
    Checked(Check),
    Failed(LoadError),
}

struct Loading {
    name: String,
    path: PathBuf,
    progress: Arc<AtomicU32>,
    rx: mpsc::Receiver<LoadMsg>,
}

struct Model {
    name: String,
    path: Option<PathBuf>,
    format: &'static str,
    file_size: u64,
    mesh: Arc<Mesh>,
    stats: Stats,
    shading: Arc<Shading>,
    check: Option<Check>,
    orientation: Mat3,
    load_time: Duration,
}

impl Model {
    fn placement(&self) -> Placement {
        Placement::new(&self.stats, self.orientation)
    }
}

/// The repaired copy of the shown model, once asked for.
enum Repair {
    Running(Arc<AtomicU32>, mpsc::Receiver<Repaired>),
    Done(Arc<Repaired>),
}

#[derive(Clone)]
enum Notice {
    Done(String),
    Failed(String),
}

pub struct App {
    settings: crate::settings::Settings,
    version: String,
    shots: Option<Shots>,
    feedback: crate::feedback::Feedback,
    /// The "Rate it on the Store" line (src/rate.rs).
    rate: crate::rate::RatePrompt,
    /// "More from Highbough" (src/more_apps.rs).
    more: crate::more_apps::MoreApps,
    lang: Lang,
    t: &'static Strings,
    renderer: viewport::Shared,
    model: Option<Model>,
    loading: Option<Loading>,
    /// Still waiting for the print check of the shown model.
    check_rx: Option<mpsc::Receiver<LoadMsg>>,
    load_error: Option<String>,
    camera: Camera,
    preset: Option<ViewPreset>,
    fit_pending: bool,
    measuring: bool,
    /// Picked points in world coordinates.
    points: Vec<Vec3>,
    section_axis: Option<usize>,
    section_t: f32,
    show_problems: bool,
    repair: Option<Repair>,
    notice: Option<(Notice, f64)>,
    task: Option<(String, mpsc::Receiver<Result<String, String>>)>,
    licensed_to: Option<String>,
    view_rect: Rect,
}

impl App {
    fn new(args: &[String], ctx: &egui::Context) -> Self {
        theme::apply(ctx);
        // For checking both looks without changing Windows' setting.
        if let Some(theme) = crate::shots::theme_from_args(args) {
            ctx.set_theme(theme);
        }
        let shots = Shots::from_args(args);
        let settings = crate::settings::load();
        let lang = settings.language.unwrap_or_else(Lang::system);
        theme::install_fonts(ctx, &[lang, Lang::system()]);
        let licensed_to = license::verify(&settings.license_key);
        let mut app = Self {
            settings,
            version: crate::update::current_version(),
            shots,
            feedback: {
                let mut f = crate::feedback::Feedback::default();
                f.set_texts(lang.feedback_texts());
                f
            },
            lang,
            rate: Default::default(),
            more: {
                let mut m = crate::more_apps::MoreApps::new("stl-viewer");
                m.set_lang(lang.code());
                m
            },
            t: lang.strings(),
            renderer: Arc::new(Mutex::new(viewport::Renderer::default())),
            model: None,
            loading: None,
            check_rx: None,
            load_error: None,
            camera: Camera::default(),
            preset: Some(ViewPreset::Iso),
            fit_pending: false,
            measuring: false,
            points: Vec::new(),
            section_axis: None,
            section_t: 0.5,
            show_problems: true,
            repair: None,
            notice: None,
            task: None,
            licensed_to,
            view_rect: Rect::NOTHING,
        };
        if app.shots.is_some() {
            // Screenshots show the app as a new user first sees it.
            ctx.set_pixels_per_point(1.0);
            app.settings = crate::settings::Settings::default();
            app.version = env!("CARGO_PKG_VERSION").to_owned();
            app.licensed_to = None;
        } else if let Some(path) = args.iter().find(|a| !a.starts_with("--") && !a.is_empty()) {
            // Opened from Explorer ("Open with") or the command line.
            app.open(PathBuf::from(path), ctx);
        }
        app
    }

    fn set_language(&mut self, lang: Lang, ctx: &egui::Context) {
        self.feedback.set_texts(lang.feedback_texts());
        self.more.set_lang(lang.code());
        self.lang = lang;
        self.t = lang.strings();
        theme::install_fonts(ctx, &[lang, Lang::system()]);
        self.settings.language = Some(lang);
        self.save();
        if let Some(m) = &self.model {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{} - 3D Viewer", m.name)));
        }
    }

    /// Saves settings, except in screenshot mode.
    fn save(&self) {
        if self.shots.is_none() {
            crate::settings::save(&self.settings);
        }
    }

    // -------------------------------------------------------- loading

    fn open(&mut self, path: PathBuf, ctx: &egui::Context) {
        if Format::from_path(&path).is_none() {
            self.rate.bad_moment();
            self.notice = Some((Notice::Failed(self.t.err_unsupported.to_owned()), ctx.input(|i| i.time)));
            return;
        }
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        let progress = Arc::new(AtomicU32::new(0));
        let (tx, rx) = mpsc::channel();
        let (p, file, ctx2) = (progress.clone(), path.clone(), ctx.clone());
        std::thread::spawn(move || {
            let started = Instant::now();
            let report = |f: f32| p.store((f.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
            match formats::load(&file, &|f| report(f * 0.75)) {
                Ok(mesh) => {
                    report(0.8);
                    let prepared = prepare(mesh);
                    let (mesh, volume) = (prepared.mesh.clone(), prepared.stats.volume);
                    let _ = tx.send(LoadMsg::Ready(Box::new(prepared), started.elapsed()));
                    ctx2.request_repaint();
                    let _ = tx.send(LoadMsg::Checked(mesh::check(&mesh, volume)));
                }
                Err(e) => {
                    let _ = tx.send(LoadMsg::Failed(e));
                }
            }
            ctx2.request_repaint();
        });
        self.loading = Some(Loading { name, path, progress, rx });
        self.load_error = None;
    }

    /// Shows a freshly loaded model.
    fn show_model(&mut self, ctx: &egui::Context, prepared: Prepared, name: String, path: Option<PathBuf>, load_time: Duration) {
        let format = path.as_deref().and_then(Format::from_path).map_or("STL", Format::label);
        let file_size = path.as_deref().and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
        let orientation = mesh::default_orientation(prepared.mesh.y_up);
        if let Ok(mut r) = self.renderer.lock() {
            r.set_mesh(prepared.gpu);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{name} - 3D Viewer")));
        self.model = Some(Model {
            name,
            path,
            format,
            file_size,
            mesh: prepared.mesh,
            stats: prepared.stats,
            shading: prepared.shading,
            check: None,
            orientation,
            load_time,
        });
        self.points.clear();
        self.measuring = false;
        self.repair = None;
        self.section_axis = None;
        self.camera.set_preset(ViewPreset::Iso);
        self.preset = Some(ViewPreset::Iso);
        self.fit_pending = true;
        self.load_error = None;
    }

    fn set_check(&mut self, check: Check) {
        if let Some(m) = self.model.as_mut() {
            if let Ok(mut r) = self.renderer.lock() {
                r.set_problems(&m.mesh, &check);
            }
            self.show_problems = !check.is_clean();
            m.check = Some(check);
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(loading) = &self.loading {
            match loading.rx.try_recv() {
                Ok(LoadMsg::Ready(prepared, elapsed)) => {
                    let Some(loading) = self.loading.take() else { return };
                    let path = loading.path.clone();
                    self.settings.add_recent(&path.display().to_string());
                    self.save();
                    self.show_model(ctx, *prepared, loading.name, Some(path), elapsed);
                    self.check_rx = Some(loading.rx);
                    // A model loaded and on screen is the viewer's good moment.
                    if self.rate.good_moment(&mut self.settings.rate, &self.version, STORE_ID) {
                        self.save();
                    }
                }
                Ok(LoadMsg::Failed(e)) => {
                    self.loading = None;
                    self.rate.bad_moment();
                    let e = load_error_text(self.t, &e);
                    if self.model.is_some() {
                        self.notice = Some((Notice::Failed(e), ctx.input(|i| i.time)));
                    } else {
                        self.load_error = Some(e);
                    }
                }
                Ok(LoadMsg::Checked(_)) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.loading = None,
                Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
            }
        }
        if let Some(rx) = &self.check_rx {
            match rx.try_recv() {
                Ok(LoadMsg::Checked(c)) => {
                    self.check_rx = None;
                    self.set_check(c);
                }
                Ok(_) | Err(mpsc::TryRecvError::Disconnected) => self.check_rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(Repair::Running(_, rx)) = &self.repair {
            match rx.try_recv() {
                Ok(done) => self.repair = Some(Repair::Done(Arc::new(done))),
                Err(mpsc::TryRecvError::Disconnected) => self.repair = None,
                Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(50)),
            }
        }
        if let Some((_, rx)) = &self.task
            && let Ok(result) = rx.try_recv()
        {
            let now = ctx.input(|i| i.time);
            match &result {
                Ok(_) => {
                    // An export or picture saved cleanly is a good moment too.
                    if self.rate.good_moment(&mut self.settings.rate, &self.version, STORE_ID) {
                        self.save();
                    }
                }
                Err(_) => self.rate.bad_moment(),
            }
            self.notice = Some((
                match result {
                    Ok(s) => Notice::Done(s),
                    Err(e) => Notice::Failed(e),
                },
                now,
            ));
            self.task = None;
        }
    }

    fn pick_file(&mut self, ctx: &egui::Context) {
        if self.shots.is_some() {
            return;
        }
        let mut dialog = rfd::FileDialog::new()
            .set_title(self.t.dlg_open)
            .add_filter(self.t.dlg_models, formats::EXTENSIONS);
        if let Some(dir) = self.model.as_ref().and_then(|m| m.path.as_ref()).and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.open(path, ctx);
        }
    }

    fn step_file(&mut self, step: i32, ctx: &egui::Context) {
        if let Some(next) = self.model.as_ref().and_then(|m| m.path.as_deref()).and_then(|p| sibling(p, step)) {
            self.open(next, ctx);
        }
    }

    // -------------------------------------------------------- the look

    fn dark_backdrop(&self, ctx: &egui::Context) -> bool {
        self.settings.dark_backdrop.unwrap_or(ctx.theme() == egui::Theme::Dark)
    }

    fn model_color(&self) -> [f32; 3] {
        let [r, g, b] = theme::MODEL_COLORS[self.settings.model_color.min(theme::MODEL_COLORS.len() - 1)].1;
        [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
    }

    fn look(&self, ctx: &egui::Context) -> Look {
        let model = self.model.as_ref();
        let section = match (self.section_axis, model) {
            (Some(axis), Some(m)) => {
                let (lo, hi) = m.placement().range(axis);
                Some((axis, lo + (hi - lo) * self.section_t))
            }
            _ => None,
        };
        let dark = self.dark_backdrop(ctx);
        let bd = theme::backdrop(dark);
        Look {
            mode: self.settings.display_mode,
            smooth: self.settings.smooth,
            model_color: self.model_color(),
            file_colors: self.settings.file_colors && model.is_some_and(|m| m.mesh.has_own_colors()),
            section,
            problems: self.show_problems && model.and_then(|m| m.check.as_ref()).is_some_and(|c| !c.is_clean()),
            backdrop: [bd.r() as f32 / 255.0, bd.g() as f32 / 255.0, bd.b() as f32 / 255.0],
        }
    }

    // -------------------------------------------------------- actions

    fn save_snapshot(&mut self, ctx: &egui::Context) {
        let Some(m) = &self.model else { return };
        if self.shots.is_some() {
            return;
        }
        let stem = Path::new(&m.name).file_stem().map_or("model".into(), |s| s.to_string_lossy().into_owned());
        let Some(path) = rfd::FileDialog::new()
            .set_title(self.t.dlg_save_picture)
            .add_filter(self.t.dlg_png, &["png"])
            .set_file_name(format!("{stem}.png"))
            .save_file()
        else {
            return;
        };
        let aspect = (self.view_rect.width() / self.view_rect.height().max(1.0)).clamp(0.5, 3.0);
        let (width, height) = (SNAPSHOT_WIDTH, (SNAPSHOT_WIDTH as f32 / aspect).round() as u32);
        let (mesh, shading, check) = (m.mesh.clone(), m.shading.clone(), m.check.clone());
        let (placement, camera, look) = (m.placement(), self.camera, self.look(ctx));
        let transparent = self.settings.snapshot_transparent;
        let t = self.t;
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let rgba = crate::snapshot::render(&crate::snapshot::Snapshot {
                mesh: &mesh,
                shading: Some(&shading),
                check: check.as_ref(),
                placement,
                camera,
                look,
                width,
                height,
                transparent,
            });
            let result = crate::snapshot::png(width, height, rgba)
                .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()))
                .map(|_| fill(t.saved, &[("name", &path.file_name().unwrap_or_default().to_string_lossy())]))
                .map_err(|e| fill(t.picture_failed, &[("e", &e)]));
            let _ = tx.send(result);
            ctx2.request_repaint();
        });
        self.task = Some((self.t.saving_picture.to_owned(), rx));
    }

    fn conversions_left(&self) -> Option<u32> {
        let used = license::used_today(self.settings.conversions_day, self.settings.conversions_used, license::today());
        license::conversions_left(used, self.licensed_to.is_some())
    }

    fn convert(&mut self, format: ExportFormat, ctx: &egui::Context) {
        let Some(m) = &self.model else { return };
        if self.shots.is_some() || self.conversions_left() == Some(0) {
            return;
        }
        let stem = Path::new(&m.name).file_stem().map_or("model".into(), |s| s.to_string_lossy().into_owned());
        let mut dialog = rfd::FileDialog::new()
            .set_title(fill(self.t.dlg_save_as, &[("fmt", format.label())]))
            .add_filter(format.label(), &[format.extension()])
            .set_file_name(format!("{stem}.{}", format.extension()));
        if let Some(dir) = m.path.as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else { return };
        if m.path.as_deref().is_some_and(|p| crate::export::same_file(p, &path)) {
            self.notice = Some((Notice::Failed(self.t.choose_other.to_owned()), ctx.input(|i| i.time)));
            return;
        }
        let (mesh, orientation) = (m.mesh.clone(), m.orientation);
        let t = self.t;
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let result = crate::export::export(&mesh, &orientation, format, &path)
                .map(|_| fill(t.saved, &[("name", &path.file_name().unwrap_or_default().to_string_lossy())]))
                .map_err(|e| fill(t.file_failed, &[("fmt", format.label()), ("e", &e.to_string())]));
            let _ = tx.send(result);
            ctx2.request_repaint();
        });
        let today = license::today();
        let used = license::used_today(self.settings.conversions_day, self.settings.conversions_used, today);
        self.settings.conversions_day = today;
        self.settings.conversions_used = used + 1;
        self.save();
        self.task = Some((fill(self.t.saving_fmt, &[("fmt", format.label())]), rx));
    }

    /// Repairs a copy of the model on a worker thread.
    fn start_repair(&mut self, ctx: &egui::Context) {
        let Some(m) = &self.model else { return };
        let mesh = m.mesh.clone();
        let progress = Arc::new(AtomicU32::new(0));
        let (tx, rx) = mpsc::channel();
        let (p, ctx2) = (progress.clone(), ctx.clone());
        std::thread::spawn(move || {
            let report = |f: f32| p.store((f.clamp(0.0, 1.0) * 100.0) as u32, Ordering::Relaxed);
            let _ = tx.send(crate::repair::repair(&mesh, &report));
            ctx2.request_repaint();
        });
        self.repair = Some(Repair::Running(progress, rx));
    }

    /// Writes the repaired copy to a new file, never over the one opened.
    /// Free: it does not count as a conversion.
    fn save_repaired(&mut self, format: ExportFormat, ctx: &egui::Context) {
        let (Some(m), Some(Repair::Done(fixed))) = (&self.model, &self.repair) else { return };
        if self.shots.is_some() {
            return;
        }
        let stem = Path::new(&m.name).file_stem().map_or("model".into(), |s| s.to_string_lossy().into_owned());
        let mut dialog = rfd::FileDialog::new()
            .set_title(fill(self.t.dlg_save_as, &[("fmt", format.label())]))
            .add_filter(format.label(), &[format.extension()])
            .set_file_name(format!("{stem}-repaired.{}", format.extension()));
        if let Some(dir) = m.path.as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else { return };
        if m.path.as_deref().is_some_and(|p| crate::export::same_file(p, &path)) {
            self.notice = Some((Notice::Failed(self.t.choose_other.to_owned()), ctx.input(|i| i.time)));
            return;
        }
        let (fixed, orientation, t) = (fixed.clone(), m.orientation, self.t);
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let result = crate::export::export(&fixed.mesh, &orientation, format, &path)
                .map(|_| fill(t.saved, &[("name", &path.file_name().unwrap_or_default().to_string_lossy())]))
                .map_err(|e| fill(t.file_failed, &[("fmt", format.label()), ("e", &e.to_string())]));
            let _ = tx.send(result);
            ctx2.request_repaint();
        });
        self.task = Some((fill(self.t.saving_fmt, &[("fmt", format.label())]), rx));
    }

    /// The repair button, its progress, or what it did.
    fn repair_controls(&mut self, ui: &mut egui::Ui, triangles: usize) {
        let p = theme::palette(ui.ctx());
        let t = self.t;
        let ctx = ui.ctx().clone();
        ui.add_space(4.0);
        match &self.repair {
            None => {
                if ui.add(theme::secondary_button(p, t.repair)).clicked() {
                    self.start_repair(&ctx);
                }
            }
            Some(Repair::Running(progress, _)) => {
                let text = format!("{}  {}%", t.repairing, progress.load(Ordering::Relaxed));
                theme::pill(ui, &text, p.accent_text, p.accent_soft);
            }
            Some(Repair::Done(r)) => {
                let r = r.clone();
                // A model that is wholly inside out has every face the wrong way.
                let flipped = |c: &Check| if c.inside_out { triangles } else { c.flipped_faces };
                let (a, b) = (&r.before, &r.after);
                let change = |x: usize, y: usize| format!("{}  →  {}", count_text(x), count_text(y));
                theme::stat_row(ui, "", &format!("{}  →  {}", t.repair_before, t.repair_after), p);
                theme::stat_row(ui, t.open_edges, &change(a.open_edges, b.open_edges), p);
                theme::stat_row(ui, t.flipped_faces, &change(flipped(a), flipped(b)), p);
                if a.non_manifold_edges > 0 || b.non_manifold_edges > 0 {
                    theme::stat_row(ui, t.check_nonmanifold, &change(a.non_manifold_edges, b.non_manifold_edges), p);
                }
                for (label, n) in [(t.holes_filled, r.holes_filled), (t.faces_turned, r.turned), (t.tris_removed, r.removed)] {
                    if n > 0 {
                        theme::stat_row(ui, label, &count_text(n), p);
                    }
                }
                ui.add_space(4.0);
                let (text, color) = if r.complete() { (t.repair_ok, p.success) } else { (t.repair_partial, p.warn) };
                ui.label(RichText::new(text).font(theme::body()).color(color));
                if r.mesh.triangle_count() > 0 {
                    ui.add_enabled_ui(self.task.is_none(), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for f in [ExportFormat::Stl, ExportFormat::ThreeMf] {
                                if ui.add(theme::secondary_button(p, fill(t.dlg_save_as, &[("fmt", f.label())]))).clicked() {
                                    self.save_repaired(f, &ctx);
                                }
                            }
                        });
                    });
                    ui.label(RichText::new(t.repair_kept).font(theme::small()).color(p.muted));
                }
            }
        }
    }

    fn rotate(&mut self, axis: Axis) {
        if let Some(m) = self.model.as_mut() {
            m.orientation = mesh::mat3_mul(&mesh::rotation90(axis), &m.orientation);
            self.points.clear();
            self.fit_pending = true;
        }
    }

    fn set_preset(&mut self, preset: ViewPreset) {
        self.camera.set_preset(preset);
        self.preset = Some(preset);
        self.fit_pending = true;
    }

    /// The nearest point of the model under a viewport position, in world
    /// coordinates, skipping what the cross-section cuts away.
    fn pick(&self, pos: Pos2, rect: Rect, look: &Look) -> Option<Vec3> {
        let m = self.model.as_ref()?;
        let aspect = rect.width() / rect.height().max(1.0);
        let nx = (pos.x - rect.left()) / rect.width() * 2.0 - 1.0;
        let ny = 1.0 - (pos.y - rect.top()) / rect.height() * 2.0;
        let (origin, dir) = self.camera.ray(nx, ny, aspect);
        let placement = m.placement();
        let o = placement.to_model(origin);
        let d = mesh::mat3_apply(&mesh::mat3_transpose(&placement.orientation), dir);
        let mut best: Option<f32> = None;
        for t in 0..m.mesh.triangle_count() {
            let [a, b, c] = m.mesh.triangle(t);
            if let Some(hit) = math::ray_triangle(o, d, a, b, c)
                && best.is_none_or(|bb| hit < bb)
            {
                let world = math::add(origin, math::scale(dir, hit));
                let kept = look.section.is_none_or(|(axis, value)| (world[axis] - value) * self.camera.section_side(axis) <= 0.0);
                if kept {
                    best = Some(hit);
                }
            }
        }
        best.map(|t| math::add(origin, math::scale(dir, t)))
    }

    /// Puts the app into made-up state number `scene` (0-based) for a Store
    /// screenshot. Fill the window with believable content; start nothing
    /// real.
    fn show_scene(&mut self, scene: usize, ctx: &egui::Context) {
        self.settings = crate::settings::Settings::default();
        self.notice = None;
        let (mesh, name) = match scene {
            0 => (crate::demo::gear(), "spur-gear-24t.stl"),
            1 => (crate::demo::bracket(), "shelf-bracket.3mf"),
            2 => (crate::demo::damaged(&crate::demo::vase()), "twisted-vase-v2.stl"),
            _ => (crate::demo::vase(), "twisted-vase-v3.stl"),
        };
        let prepared = prepare(mesh);
        let check = mesh::check(&prepared.mesh, prepared.stats.volume);
        let millis = [420, 180, 610, 640][scene.min(3)];
        self.show_model(ctx, prepared, name.to_owned(), None, Duration::from_millis(millis));
        if let Some(m) = self.model.as_mut() {
            m.file_size = [2_457_684, 412_330, 5_183_484, 5_183_484][scene.min(3)];
            m.format = if name.ends_with("3mf") { "3MF" } else { "STL" };
        }
        self.set_check(check);
        if scene == 2 && let Some(m) = &self.model {
            self.repair = Some(Repair::Done(Arc::new(crate::repair::repair(&m.mesh, &|_| {}))));
        }
        match scene {
            1 => {
                self.settings.model_color = 2;
                self.camera.yaw = -1.05;
                self.camera.pitch = 0.42;
                self.preset = None;
                let p = self.model.as_ref().map(Model::placement);
                if let Some(p) = p {
                    self.points = vec![p.to_world([0.0, 0.0, 3.0]), p.to_world([60.0, 0.0, 3.0])];
                    self.measuring = true;
                }
            }
            2 => {
                self.settings.model_color = 4;
                self.camera.yaw = -0.35;
                self.camera.pitch = 0.30;
                self.preset = None;
            }
            3 => {
                self.settings.model_color = 3;
                self.settings.dark_backdrop = Some(true);
                self.section_axis = Some(1);
                self.section_t = 0.5;
                self.camera.yaw = -1.25;
                self.camera.pitch = 0.42;
                self.preset = None;
            }
            _ => {}
        }
    }

    // -------------------------------------------------------- toolbar

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let t = self.t;
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if ui
                .add(theme::primary_button(p, t.open_model, true, 140.0))
                .on_hover_text("Ctrl+O")
                .clicked()
            {
                self.pick_file(&ctx);
            }
            let recent = theme::icon_text_button(ui, Icon::Clock, t.recent, p);
            egui::Popup::menu(&recent).width(360.0).show(|ui| {
                if self.settings.recent.is_empty() {
                    ui.label(RichText::new(t.recent_empty).color(p.muted));
                }
                let mut chosen = None;
                for path in &self.settings.recent {
                    let pb = Path::new(path);
                    let file = pb.file_name().map_or(path.clone(), |n| n.to_string_lossy().into_owned());
                    let dir = pb.parent().map(|d| d.display().to_string()).unwrap_or_default();
                    let text = RichText::new(format!("{file}   {dir}")).color(p.text);
                    if ui.add(egui::Button::new(text).frame(false).truncate()).clicked() {
                        chosen = Some(pb.to_path_buf());
                    }
                }
                if let Some(path) = chosen {
                    self.open(path, &ctx);
                }
            });

            let has_path = self.model.as_ref().is_some_and(|m| m.path.is_some());
            ui.add_space(4.0);
            ui.add_enabled_ui(has_path, |ui| {
                if theme::square_icon_button(ui, Icon::ChevronLeft, false, p)
                    .on_hover_text(t.prev_model)
                    .clicked()
                {
                    self.step_file(-1, &ctx);
                }
                if theme::square_icon_button(ui, Icon::ChevronRight, false, p)
                    .on_hover_text(t.next_model)
                    .clicked()
                {
                    self.step_file(1, &ctx);
                }
            });

            if let Some(m) = &self.model {
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(2.0);
                    ui.label(RichText::new(&m.name).family(theme::semibold()).size(15.0).color(p.text));
                    let mut detail = m.format.to_owned();
                    if m.file_size > 0 {
                        detail.push_str(&format!("  ·  {}", size_text(m.file_size)));
                    }
                    detail.push_str("  ·  ");
                    detail.push_str(&fill(t.opened_in, &[("n", &format!("{:.1}", m.load_time.as_secs_f32().max(0.1)))]));
                    ui.label(RichText::new(detail).font(theme::small()).color(p.muted));
                });
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let enabled = self.model.is_some() && self.task.is_none();
                ui.add_enabled_ui(enabled, |ui| {
                    let convert = theme::icon_text_button(ui, Icon::Export, t.convert, p);
                    egui::Popup::menu(&convert).width(220.0).show(|ui| {
                        theme::section_label(ui, t.save_copy_as, p);
                        let left = self.conversions_left();
                        if let Some(n) = left {
                            let text = fill(t.free_left, &[("n", &n.to_string()), ("total", &license::FREE_CONVERSIONS_PER_DAY.to_string())]);
                            ui.label(RichText::new(text).font(theme::small()).color(p.muted));
                        }
                        ui.add_enabled_ui(left != Some(0), |ui| {
                            for f in EXPORT_FORMATS {
                                let label = match f {
                                    ExportFormat::Stl => t.fmt_stl,
                                    ExportFormat::ThreeMf => t.fmt_3mf,
                                    ExportFormat::Obj => t.fmt_obj,
                                    ExportFormat::Ply => "PLY",
                                };
                                if ui.add(egui::Button::new(RichText::new(label).color(p.text)).frame(false)).clicked() {
                                    self.convert(f, &ctx);
                                }
                            }
                        });
                    });
                    let snap = theme::icon_text_button(ui, Icon::Camera, t.save_image, p);
                    egui::Popup::menu(&snap)
                        .width(240.0)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            theme::section_label(ui, t.picture_of_view, p);
                            let mut transparent = self.settings.snapshot_transparent;
                            if theme::checkbox(ui, &mut transparent, t.transparent_bg).changed() {
                                self.settings.snapshot_transparent = transparent;
                                self.save();
                            }
                            ui.add_space(4.0);
                            if ui.add(theme::secondary_button(p, t.save_png)).clicked() {
                                egui::Popup::close_all(&ctx);
                                self.save_snapshot(&ctx);
                            }
                        });
                });
                if let Some((label, _)) = &self.task {
                    ui.add_space(8.0);
                    theme::pill(ui, label, p.accent_text, p.accent_soft);
                } else if let Some((notice, at)) = &self.notice {
                    let age = ctx.input(|i| i.time) - at;
                    if age < 8.0 {
                        ui.add_space(8.0);
                        match notice {
                            Notice::Done(s) => theme::pill(ui, s, p.success, p.success_soft),
                            Notice::Failed(s) => theme::pill(ui, s, p.error, p.error_soft),
                        };
                        ctx.request_repaint_after(Duration::from_millis(500));
                    }
                }
            });
        });
    }

    // -------------------------------------------------------- info column

    fn side(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let t = self.t;
        let Some(m) = &self.model else { return };
        let inches = self.settings.inches;
        let unit = m.mesh.unit_mm as f64;
        let size = m.stats.size_oriented(&m.orientation);
        let (stats, check) = (m.stats, m.check.clone());
        let has_colors = m.mesh.has_own_colors();

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            theme::card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    theme::section_label(ui, t.size, p);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.set_max_width(96.0);
                        if let Some(i) = theme::segmented(ui, egui::Id::new("units"), &["mm", "in"], inches as usize, p) {
                            self.settings.inches = i == 1;
                            self.save();
                        }
                    });
                });
                ui.add_space(4.0);
                for (label, v) in [(t.width, size[0]), (t.depth, size[1]), (t.height, size[2])] {
                    theme::stat_row(ui, label, &length_text(v as f64 * unit, inches), p);
                }
                theme::stat_row(ui, t.volume, &volume_text(stats.volume.abs() * unit.powi(3), inches), p);
                theme::stat_row(ui, t.surface_area, &area_text(stats.area * unit.powi(2), inches), p);
            });
            ui.add_space(theme::CARD_GAP - 4.0);

            theme::card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    theme::section_label(ui, t.print_check, p);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| match &check {
                        Some(c) => {
                            let (text, ok) = check_summary(c, t);
                            if ok {
                                theme::pill(ui, &text, p.success, p.success_soft);
                            } else {
                                theme::pill(ui, &text, p.warn, p.warn_soft);
                            }
                        }
                        None => {
                            theme::pill(ui, t.checking, p.muted, p.track);
                        }
                    });
                });
                ui.add_space(4.0);
                theme::stat_row(ui, t.triangles, &count_text(stats.triangles), p);
                if let Some(c) = &check {
                    theme::stat_row(ui, t.open_edges, &count_text(c.open_edges), p);
                    theme::stat_row(ui, t.flipped_faces, &count_text(c.flipped_faces), p);
                    theme::stat_row(ui, t.separate_parts, &count_text(c.shells), p);
                    if !c.is_clean() {
                        let mut show = self.show_problems;
                        if theme::checkbox(ui, &mut show, t.highlight_problems).changed() {
                            self.show_problems = show;
                        }
                        self.repair_controls(ui, stats.triangles);
                    }
                }
            });
            ui.add_space(theme::CARD_GAP - 4.0);

            theme::card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::section_label(ui, t.display, p);
                let labels: Vec<&str> = DISPLAY_MODES.iter().map(|m| mode_label(t, *m)).collect();
                let current = DISPLAY_MODES.iter().position(|m| *m == self.settings.display_mode).unwrap_or(0);
                if let Some(i) = theme::segmented(ui, egui::Id::new("mode"), &labels, current, p) {
                    self.settings.display_mode = DISPLAY_MODES[i];
                    self.save();
                }
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if has_colors
                        && theme::file_colors_swatch(ui, self.settings.file_colors, p)
                            .on_hover_text(t.file_colors_tip)
                            .clicked()
                    {
                        self.settings.file_colors = true;
                        self.save();
                    }
                    let color_names = [t.col_orange, t.col_grey, t.col_blue, t.col_green, t.col_ivory, t.col_charcoal];
                    for (i, (_, [r, g, b])) in theme::MODEL_COLORS.iter().enumerate() {
                        let on = self.settings.model_color == i && !(has_colors && self.settings.file_colors);
                        if theme::swatch(ui, Color32::from_rgb(*r, *g, *b), on, p).on_hover_text(color_names[i]).clicked() {
                            self.settings.model_color = i;
                            self.settings.file_colors = false;
                            self.save();
                        }
                    }
                });
                egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), egui::Id::new("more-options"), false)
                    .show_header(ui, |ui| {
                        ui.label(RichText::new(t.more_options).font(theme::small()).color(p.accent_text));
                    })
                    .body_unindented(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t.shading).font(theme::small()).color(p.muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.set_max_width(150.0);
                                if let Some(i) = theme::segmented(ui, egui::Id::new("shade"), &[t.smooth, t.flat], (!self.settings.smooth) as usize, p) {
                                    self.settings.smooth = i == 0;
                                    self.save();
                                }
                            });
                        });
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(t.backdrop).font(theme::small()).color(p.muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.set_max_width(150.0);
                                let dark = self.dark_backdrop(ui.ctx());
                                if let Some(i) = theme::segmented(ui, egui::Id::new("backdrop"), &[t.light, t.dark], dark as usize, p) {
                                    self.settings.dark_backdrop = Some(i == 1);
                                    self.save();
                                }
                            });
                        });
                        let mut grid = self.settings.show_grid;
                        if theme::checkbox(ui, &mut grid, t.ground_grid).changed() {
                            self.settings.show_grid = grid;
                            self.save();
                        }
                    });
            });
            ui.add_space(theme::CARD_GAP - 4.0);

            theme::card(p).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::section_label(ui, t.measure_and_cut, p);
                ui.horizontal(|ui| {
                    if theme::square_icon_button(ui, Icon::Ruler, self.measuring, p)
                        .on_hover_text(t.measure_tip)
                        .clicked()
                    {
                        self.measuring = !self.measuring;
                        self.points.clear();
                    }
                    let text = match (self.measuring, self.points.len()) {
                        (false, _) => t.measure.to_owned(),
                        (true, 0) => t.click_first.to_owned(),
                        (true, 1) => t.click_second.to_owned(),
                        (true, _) => {
                            let d = math::length(math::sub(self.points[1], self.points[0])) as f64 * unit;
                            length_text(d, inches)
                        }
                    };
                    let color = if self.points.len() == 2 { p.text } else { p.muted };
                    ui.label(RichText::new(text).font(theme::body()).color(color));
                });
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(theme::CONTROL_HEIGHT, theme::CONTROL_HEIGHT), Sense::hover());
                    theme::paint_icon(ui.painter(), rect.center(), Icon::Section, if self.section_axis.is_some() { p.accent_text } else { p.muted });
                    let current = self.section_axis.map_or(0, |a| a + 1);
                    if let Some(i) = theme::segmented(ui, egui::Id::new("section"), &[t.no_cut, "X", "Y", "Z"], current, p) {
                        self.section_axis = if i == 0 { None } else { Some(i - 1) };
                    }
                });
                if let Some(axis) = self.section_axis {
                    let (lo, hi) = self.model.as_ref().map_or((0.0, 1.0), |m| m.placement().range(axis));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().slider_width = ui.available_width() - 80.0;
                        ui.add(egui::Slider::new(&mut self.section_t, 0.0..=1.0).show_value(false));
                        // From the model's low side along the axis.
                        let at = ((hi - lo) * self.section_t) as f64 * unit;
                        ui.label(RichText::new(length_text(at, inches)).font(theme::small()).color(p.muted));
                    });
                }
            });
        });
    }

    // -------------------------------------------------------- the 3D view

    fn view(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let t = self.t;
        let ctx = ui.ctx().clone();
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        self.view_rect = rect;
        let dark = self.dark_backdrop(&ctx);
        ui.painter().rect_filled(rect, theme::CARD_RADIUS, theme::backdrop(dark));
        let aspect = rect.width() / rect.height().max(1.0);

        // Files dragged over the window.
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());

        if let Some(m) = &self.model {
            let placement = m.placement();
            if self.fit_pending {
                let (x, y) = (placement.range(0), placement.range(1));
                self.camera.fit_box([x.0, y.0, 0.0], [x.1, y.1, placement.size[2]], aspect);
                self.fit_pending = false;
            }
            let look = self.look(&ctx);

            // Mouse and touchpad.
            if response.dragged_by(egui::PointerButton::Primary) && !ctx.input(|i| i.modifiers.shift) {
                let d = response.drag_delta();
                self.camera.orbit(d.x, d.y);
                self.preset = None;
            } else if response.dragged_by(egui::PointerButton::Secondary)
                || response.dragged_by(egui::PointerButton::Middle)
                || response.dragged_by(egui::PointerButton::Primary)
            {
                let d = response.drag_delta();
                self.camera.pan(d.x, d.y, rect.height());
            }
            if response.hovered() {
                let (scroll, zoom) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
                if scroll != 0.0 {
                    self.camera.zoom((-scroll * 0.0015).exp());
                }
                if zoom != 1.0 {
                    self.camera.zoom(1.0 / zoom);
                }
            }
            if response.double_clicked()
                && let Some(pos) = response.interact_pointer_pos()
                && let Some(hit) = self.pick(pos, rect, &look)
            {
                self.camera.set_pivot(hit);
            } else if self.measuring
                && response.clicked()
                && let Some(pos) = response.interact_pointer_pos()
                && let Some(hit) = self.pick(pos, rect, &look)
            {
                if self.points.len() >= 2 {
                    self.points.clear();
                }
                self.points.push(hit);
            }

            let frame = viewport::Frame {
                camera: self.camera,
                placement,
                look,
                show_grid: self.settings.show_grid && self.camera.pitch > 0.0,
                dark_backdrop: dark,
            };
            viewport::add_callback(ui, rect, &self.renderer, frame);
            if let Some(e) = self.renderer.lock().ok().and_then(|r| r.error().map(str::to_owned)) {
                let text = fill(t.gpu_error, &[("e", e.lines().next().unwrap_or(""))]);
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, theme::body(), p.error);
            }
            self.measure_overlay(ui, rect, aspect, &placement, dark);
            self.view_controls(ui, rect, p);
            self.axes(ui, rect);
        } else if let Some(err) = &self.load_error {
            let card = Rect::from_center_size(rect.center(), vec2(420.0, 140.0));
            ui.painter().rect(card, theme::CARD_RADIUS, p.surface, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
            theme::paint_icon(ui.painter(), card.left_top() + vec2(32.0, 36.0), Icon::Warning, p.error);
            ui.painter().text(card.left_top() + vec2(52.0, 36.0), egui::Align2::LEFT_CENTER, t.cant_open, theme::title(), p.text);
            let galley = ui.painter().layout(err.clone(), theme::body(), p.muted, card.width() - 48.0);
            ui.painter().galley(card.left_top() + vec2(24.0, 62.0), galley, p.muted);
        } else if self.loading.is_none() {
            self.empty_state(ui, rect, p, dark);
        }

        if let Some(loading) = &self.loading {
            let card = Rect::from_center_size(rect.center(), vec2(380.0, 96.0));
            ui.painter().rect(card, theme::CARD_RADIUS, p.surface, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
            let name = theme::truncated(ui.painter(), &fill(t.opening, &[("name", &loading.name)]), theme::body(), p.text, card.width() - 48.0);
            ui.painter().galley(card.left_top() + vec2(24.0, 22.0), name, p.text);
            let f = loading.progress.load(Ordering::Relaxed) as f32 / 1000.0;
            let bar = Rect::from_min_size(card.left_top() + vec2(24.0, 58.0), vec2(card.width() - 48.0, 8.0));
            theme::progress_track(ui.painter(), bar, Some(f), ctx.input(|i| i.time), p);
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        if hovering {
            ui.painter().rect_stroke(rect.shrink(2.0), theme::CARD_RADIUS, Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
        }
    }

    fn empty_state(&mut self, ui: &mut egui::Ui, rect: Rect, p: Palette, dark: bool) {
        let text = theme::backdrop_text(dark);
        let top = rect.center().y - 150.0;
        theme::paint_cube_motif(ui.painter(), pos2(rect.center().x, top + 50.0), 120.0, p);
        ui.painter().text(pos2(rect.center().x, top + 200.0), egui::Align2::CENTER_CENTER, self.t.empty_title, theme::title(), text);
        ui.painter().text(
            pos2(rect.center().x, top + 230.0),
            egui::Align2::CENTER_CENTER,
            self.t.empty_hint,
            theme::body(),
            text,
        );
        // Wrapped, so long translations stay inside a narrow window.
        let how = ui.painter().layout(self.t.open_by_double_click.to_owned(), theme::small(), text, (rect.width() - 32.0).max(100.0));
        let how_height = how.size().y;
        ui.painter().galley(pos2(rect.center().x - how.size().x / 2.0, top + 248.0), how, text);
        if !self.settings.recent.is_empty() {
            let list = Rect::from_min_size(pos2(rect.center().x - 200.0, top + 262.0 + how_height + 4.0), vec2(400.0, 200.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list).layout(Layout::top_down(Align::Center)));
            child.label(RichText::new(self.t.recent).family(theme::semibold()).size(theme::SMALL_SIZE).color(text));
            let mut chosen = None;
            for path in self.settings.recent.iter().take(5) {
                let name = Path::new(path).file_name().map_or(path.clone(), |n| n.to_string_lossy().into_owned());
                if child
                    .add(egui::Button::new(RichText::new(name).color(p.accent_text)).frame(false))
                    .on_hover_text(path)
                    .clicked()
                {
                    chosen = Some(PathBuf::from(path));
                }
            }
            if let Some(path) = chosen {
                let ctx = ui.ctx().clone();
                self.open(path, &ctx);
            }
        }
    }

    /// Screen position of a world point, if it is in front of the camera.
    fn project(&self, p: Vec3, rect: Rect, aspect: f32, radius: f32) -> Option<Pos2> {
        let vp = self.camera.view_projection(aspect, radius);
        let c = math::transform4(&vp, p);
        (c[3] > 1e-6).then(|| pos2(rect.left() + (c[0] / c[3] * 0.5 + 0.5) * rect.width(), rect.top() + (0.5 - c[1] / c[3] * 0.5) * rect.height()))
    }

    fn measure_overlay(&self, ui: &egui::Ui, rect: Rect, aspect: f32, placement: &Placement, dark: bool) {
        let p = theme::palette(ui.ctx());
        if !self.measuring || self.points.is_empty() {
            return;
        }
        let Some(m) = &self.model else { return };
        let painter = ui.painter_at(rect);
        let screen: Vec<Pos2> = self.points.iter().filter_map(|&w| self.project(w, rect, aspect, placement.radius())).collect();
        if screen.len() == 2 {
            painter.line_segment([screen[0], screen[1]], Stroke::new(2.0, p.accent));
        }
        for s in &screen {
            painter.circle(*s, theme::MEASURE_DOT, p.accent, Stroke::new(2.0, if dark { Color32::BLACK } else { Color32::WHITE }));
        }
        if screen.len() == 2 && self.points.len() == 2 {
            let unit = m.mesh.unit_mm as f64;
            let d = math::sub(self.points[1], self.points[0]);
            let inches = self.settings.inches;
            let text = length_text(math::length(d) as f64 * unit, inches);
            let mid = pos2((screen[0].x + screen[1].x) / 2.0, (screen[0].y + screen[1].y) / 2.0) - vec2(0.0, 22.0);
            let galley = painter.layout_no_wrap(text, egui::FontId::new(15.0, theme::semibold()), p.on_accent);
            let tag = Rect::from_center_size(mid, galley.size() + vec2(20.0, 10.0));
            painter.rect_filled(tag, theme::CONTROL_RADIUS, p.accent);
            painter.galley(tag.center() - galley.size() / 2.0, galley, p.on_accent);
            // Along each axis, under the tag.
            let axes = format!(
                "X {}   Y {}   Z {}",
                length_text(d[0].abs() as f64 * unit, inches),
                length_text(d[1].abs() as f64 * unit, inches),
                length_text(d[2].abs() as f64 * unit, inches)
            );
            let sub = painter.layout_no_wrap(axes, theme::small(), p.text);
            let sub_rect = Rect::from_center_size(tag.center_bottom() + vec2(0.0, 16.0), sub.size() + vec2(16.0, 6.0));
            painter.rect(sub_rect, theme::CONTROL_RADIUS, p.surface, Stroke::new(1.0, p.border), egui::StrokeKind::Inside);
            painter.galley(sub_rect.center() - sub.size() / 2.0, sub, p.text);
        }
    }

    /// The bar of view presets and the turn buttons over the 3D view.
    fn view_controls(&mut self, ui: &mut egui::Ui, rect: Rect, p: Palette) {
        let t = self.t;
        let bar = Rect::from_min_max(rect.left_bottom() + vec2(12.0, -52.0), rect.right_bottom() + vec2(-12.0, -12.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(Layout::left_to_right(Align::Center)));
        child.spacing_mut().item_spacing.x = 2.0;
        theme::overlay(p).show(&mut child, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for preset in PRESETS {
                    if theme::chip(ui, preset_label(t, preset), self.preset == Some(preset), p).clicked() {
                        self.set_preset(preset);
                    }
                }
                ui.add_space(4.0);
                if theme::icon_button(ui, Icon::Fit, p).on_hover_text(t.fit_tip).clicked() {
                    self.fit_pending = true;
                }
            });
        });
        egui::Area::new(egui::Id::new("turn"))
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .fixed_pos(rect.right_bottom() + vec2(-12.0, -12.0))
            .show(ui.ctx(), |ui| {
                theme::overlay(p).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let (r, _) = ui.allocate_exact_size(vec2(28.0, theme::CHIP_HEIGHT), Sense::hover());
                        theme::paint_icon(ui.painter(), r.center(), Icon::Rotate, p.muted);
                        for (axis, label) in [(Axis::X, "X"), (Axis::Y, "Y"), (Axis::Z, "Z")] {
                            if theme::chip(ui, label, false, p)
                                .on_hover_text(fill(t.turn_tip, &[("axis", label)]))
                                .clicked()
                            {
                                self.rotate(axis);
                            }
                        }
                    });
                });
            });
    }

    /// A small X/Y/Z gizmo in the top-left corner.
    fn axes(&self, ui: &egui::Ui, rect: Rect) {
        let (right, up) = (self.camera.right(), self.camera.up());
        let dirs = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|a: Vec3| vec2(math::dot(a, right), -math::dot(a, up)));
        let centre = rect.left_top() + vec2(56.0, 56.0);
        theme::paint_axes(&ui.painter_at(rect), centre, dirs);
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (open, left, right, fit, esc) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(egui::Key::O),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::F) && !i.modifiers.command,
                i.key_pressed(egui::Key::Escape),
            )
        });
        if open {
            self.pick_file(ctx);
        }
        if left {
            self.step_file(-1, ctx);
        }
        if right {
            self.step_file(1, ctx);
        }
        if fit {
            self.fit_pending = true;
        }
        if esc {
            self.measuring = false;
            self.points.clear();
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(path) = dropped {
            self.open(path, ctx);
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        let p = theme::palette(ui.ctx());
        let t = self.t;
        ui.horizontal(|ui| {
            let mut auto_update = self.settings.auto_update;
            let label = egui::RichText::new(t.auto_update).font(theme::small()).color(p.muted);
            if theme::checkbox(ui, &mut auto_update, label)
                .on_hover_text(t.auto_update_hint)
                .changed()
            {
                self.settings.auto_update = auto_update;
                self.save();
            }
            let busy = self.loading.is_some() || self.task.is_some();
            let code = self.lang.code();
            if self.rate.show(ui, &mut self.settings.rate, STORE_ID, Some(code), busy) {
                self.save();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("v{}", self.version))
                        .font(theme::small())
                        .color(p.muted),
                );
                ui.add_space(8.0);
                self.feedback.link(ui);
                ui.add_space(8.0);
                self.more.link(ui);
                let mut chosen = self.lang;
                egui::ComboBox::from_id_salt("language")
                    .selected_text(RichText::new(self.lang.name()).font(theme::small()))
                    .show_ui(ui, |ui| {
                        for lang in Lang::ALL {
                            ui.selectable_value(&mut chosen, lang, lang.name());
                        }
                    })
                    .response
                    .on_hover_text(t.language);
                if chosen != self.lang {
                    self.set_language(chosen, ui.ctx());
                }
                // Last, in what is left: cut with "..." (and shown on hover)
                // instead of running under the language box.
                if self.model.is_some() {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add_space(12.0);
                        ui.add(egui::Label::new(RichText::new(t.drag_hint).font(theme::small()).color(p.muted)).truncate());
                    });
                }
            });
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui_root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui_root.ctx().clone();
        if let Some(scene) = self.shots.as_mut().and_then(|shots| shots.drive(&ctx, SHOT_SCENES)) {
            self.show_scene(scene, &ctx);
        }
        self.poll(&ctx);
        self.keys(&ctx);
        let p = theme::palette(&ctx);
        egui::Panel::bottom("footer")
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::symmetric(16, 8)))
            .show(ui_root, |ui| self.footer(ui));
        egui::Panel::top("toolbar")
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 16, right: 16, top: 12, bottom: 0 }))
            .show(ui_root, |ui| self.toolbar(ui));
        if self.model.is_some() {
            egui::Panel::right("info")
                .resizable(false)
                .exact_size(theme::SIDE_WIDTH + 16.0)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 0, right: 16, top: 12, bottom: 8 }))
                .show(ui_root, |ui| self.side(ui));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin { left: 16, right: 12, top: 12, bottom: 8 }))
            .show(ui_root, |ui| self.view(ui));
        self.feedback.show(&ctx, &self.version, self.shots.is_some());
        self.more.show(&ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn siblings_wrap_round_ignoring_case() {
        let names: Vec<String> = ["a.stl", "B.obj", "c.3mf"].iter().map(|s| s.to_string()).collect();
        assert_eq!(sibling_index(&names, "b.OBJ", 1), Some(2));
        assert_eq!(sibling_index(&names, "c.3mf", 1), Some(0));
        assert_eq!(sibling_index(&names, "a.stl", -1), Some(2));
        assert_eq!(sibling_index(&names, "x.stl", 1), None);
        assert_eq!(sibling_index(&names[..1], "a.stl", 1), None);
    }

    #[test]
    fn units_read_naturally() {
        assert_eq!(length_text(12.345, false), "12.35 mm");
        assert_eq!(length_text(254.0, true), "10.000 in");
        assert_eq!(length_text(150.25, false), "150.2 mm");
        assert_eq!(volume_text(1000.0, false), "1.00 cm³");
        assert_eq!(area_text(645.16, true), "1.00 in²");
        assert_eq!(count_text(1234567), "1,234,567");
        assert_eq!(count_text(12), "12");
        assert_eq!(size_text(2 * 1024 * 1024), "2.0 MB");
    }

    /// `cargo test --release -- --ignored large_stl --nocapture`: writes a
    /// 2-million-triangle binary STL (about 100 MB) and times each step of
    /// opening it as the app does on its loading thread.
    #[test]
    #[ignore]
    fn large_stl_load_time() {
        let (nu, nv) = (1000usize, 1000usize);
        let path = std::env::temp_dir().join("stlv-large-torus.stl");
        {
            use std::io::Write;
            let mut w = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
            w.write_all(&[0u8; 80]).unwrap();
            w.write_all(&((nu * nv * 2) as u32).to_le_bytes()).unwrap();
            let point = |i: usize, j: usize| -> [f32; 3] {
                let u = (i % nu) as f32 / nu as f32 * std::f32::consts::TAU;
                let v = (j % nv) as f32 / nv as f32 * std::f32::consts::TAU;
                let r = 40.0 + 15.0 * v.cos();
                [r * u.cos(), r * u.sin(), 15.0 * v.sin()]
            };
            for i in 0..nu {
                for j in 0..nv {
                    let (a, b, c, d) = (point(i, j), point(i + 1, j), point(i + 1, j + 1), point(i, j + 1));
                    for tri in [[a, b, c], [a, c, d]] {
                        w.write_all(&[0u8; 12]).unwrap();
                        for p in tri {
                            for x in p {
                                w.write_all(&x.to_le_bytes()).unwrap();
                            }
                        }
                        w.write_all(&[0, 0]).unwrap();
                    }
                }
            }
        }
        let size = std::fs::metadata(&path).unwrap().len();
        let t0 = Instant::now();
        let mesh = formats::load(&path, &|_| {}).unwrap();
        let parsed = t0.elapsed();
        let prepared = prepare(mesh);
        let ready = t0.elapsed();
        let check = mesh::check(&prepared.mesh, prepared.stats.volume);
        let checked = t0.elapsed();
        println!(
            "file {:.1} MB, {} triangles, {} vertices: parsed+welded {:.2} s, ready to draw {:.2} s, print check done {:.2} s",
            size as f64 / 1e6,
            prepared.stats.triangles,
            prepared.stats.vertices,
            parsed.as_secs_f64(),
            ready.as_secs_f64(),
            checked.as_secs_f64()
        );
        // A click to measure or set the pivot casts a ray at every triangle.
        let t1 = Instant::now();
        let m = &prepared.mesh;
        let hits = (0..m.triangle_count())
            .filter(|&t| {
                let [a, b, c] = m.triangle(t);
                math::ray_triangle([0.0, -200.0, 0.0], [0.0, 1.0, 0.0], a, b, c).is_some()
            })
            .count();
        println!("one pick over every triangle: {:.0} ms ({hits} hits)", t1.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(prepared.stats.triangles, 2_000_000);
        assert!(check.is_clean(), "{:?}", (check.open_edges, check.flipped_faces));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn check_summaries() {
        assert_eq!(check_summary(&Check::default(), Lang::En.strings()), ("Watertight".to_owned(), true));
        let holes = Check { open_edges: 3, flipped_faces: 1, ..Default::default() };
        assert_eq!(check_summary(&holes, Lang::En.strings()).0, "Has holes, flipped faces");
        let inside = Check { inside_out: true, ..Default::default() };
        assert!(!check_summary(&inside, Lang::En.strings()).1);
    }
}
