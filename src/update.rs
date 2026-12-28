//! Self-update via Velopack from the download mirror on R2 (dl.highbough.org). Factory-owned: keep this
//! file as-is unless the app needs install/uninstall hooks of its own.
//!
//! Only works on a build installed by Velopack - a `cargo run` dev build has
//! no install root for `UpdateManager` to find, and every function here
//! quietly does nothing in that case.

use velopack::locator::{LocationContext, auto_locate_app_manifest};
use velopack::sources::{HttpSource, UpdateSource};
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, VelopackApp};

/// The update feed: the release workflow copies each release here (R2, no
/// egress charge). Apps older than this still read GitHub Releases.
const FEED_URL: &str = "https://dl.highbough.org/stl-viewer/updates";
const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

/// Must run before anything else in `main` - Velopack may terminate or
/// restart the process to carry out an install/uninstall/update step.
pub fn run_app_hooks() {
    // Never apply a package just because it is on disk: only `run_background_update`
    // applies one, after checking who signed it.
    VelopackApp::build()
        .set_auto_apply_on_startup(false)
        .on_after_install_fast_callback(|_| register_shell())
        .on_after_update_fast_callback(|_| register_shell())
        .on_before_uninstall_fast_callback(|_| crate::shell::unregister())
        .run();
}

fn register_shell() {
    // "Open with" is a nicety: never let it fail an install or update.
    let _ = crate::shell::register();
}

/// The running version, for display.
pub fn current_version() -> String {
    manager()
        .map(|um| um.get_current_version_as_string())
        .unwrap_or_else(|_| format!("{} (dev)", env!("CARGO_PKG_VERSION")))
}

fn manager() -> Result<UpdateManager, String> {
    let source = HttpSource::new(FEED_URL);
    UpdateManager::new(source, None, None).map_err(|e| e.to_string())
}

fn check() -> Option<UpdateInfo> {
    let um = manager().ok()?;
    match um.check_for_updates().ok()? {
        UpdateCheck::UpdateAvailable(info) => Some(*info),
        _ => None,
    }
}

/// Called at startup. If auto-update is on and the last check was over a day
/// ago, stamps the time and spawns a detached `--auto-update` child, so a
/// download never holds up (or dies with) the main window.
pub fn maybe_spawn_background_update() {
    let mut settings = crate::settings::load();
    if !settings.auto_update {
        return;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if now.saturating_sub(settings.last_update_check) < CHECK_INTERVAL_SECS {
        return;
    }
    settings.last_update_check = now;
    crate::settings::save(&settings);

    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .arg("--auto-update")
            .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW)
            .spawn();
    }
}

/// Body of the `--auto-update` child: check, download, verify the signature, and hand the
/// apply step to Velopack, which waits for this process to exit. The new version runs on
/// the next launch.
pub fn run_background_update() {
    let Some(info) = check() else { return };
    let Ok(um) = manager() else { return };
    if let Err(e) = fetch_verified(&info) {
        eprintln!("update rejected: {e}");
        return;
    }
    let _ = um.wait_exit_then_apply_updates(&info.TargetFullRelease, true, false, [] as [&str; 0]);
}

/// Downloads the full package under a temporary name, which Velopack ignores, and gives it
/// its real name only once the package is verified. Velopack's own downloader is not
/// used: it replaces Update.exe from the package before anyone has checked it.
fn fetch_verified(info: &UpdateInfo) -> Result<(), String> {
    let locator = auto_locate_app_manifest(LocationContext::FromCurrentExe).map_err(|e| e.to_string())?;
    let asset = &info.TargetFullRelease;
    let name = asset.FileName.as_str();
    if !name.ends_with(".nupkg") || name.contains(['/', '\\', ':']) {
        return Err(format!("bad package name {name}"));
    }
    let packages = locator.get_packages_dir();
    std::fs::create_dir_all(&packages).map_err(|e| e.to_string())?;
    let target = packages.join(name);
    let part = packages.join(format!("{name}.download"));
    if !target.exists() {
        HttpSource::new(FEED_URL).download_release_entry(asset, &part, None).map_err(|e| e.to_string())?;
    }
    let file = if target.exists() { &target } else { &part };
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (product, _) = crate::verify::product_info(&exe)?;
    let built = semver::Version::parse(env!("CARGO_PKG_VERSION")).map_err(|e| e.to_string())?;
    let expected = crate::verify::Expected {
        app_id: &locator.get_manifest_id(),
        main_exe: exe.file_name().and_then(|n| n.to_str()).ok_or("no program name")?,
        product: &product,
        channel: &locator.get_manifest_channel(),
        running: &locator.get_manifest_version().max(built),
        offered: &asset.Version,
    };
    let update_exe = crate::verify::verify_package(file, &expected).inspect_err(|_| {
        let _ = std::fs::remove_file(file);
    })?;
    if file == &part {
        std::fs::rename(&part, &target).map_err(|e| e.to_string())?;
    }
    // As Velopack does after its own download. A copy still in use keeps the old one.
    let _ = std::fs::write(locator.get_update_path(), update_exe);
    Ok(())
}
