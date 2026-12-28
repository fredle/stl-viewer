//! 3D Viewer - STL, 3MF & OBJ - Open STL, 3MF, OBJ and GLB models in a second, now that Microsoft's 3D Viewer has left the Store.
//!
//!   stl_viewer.exe                 open the app
//!   stl_viewer.exe --auto-update   internal: background update check/download
//!   stl_viewer.exe <model file>   open a file (Explorer's "Open with")
//!   stl_viewer.exe --register-shell | --unregister-shell   "Open with" entries
//!   stl_viewer.exe --shots <dir>   write screenshots of made-up scenes, then exit
//!                                 (add --theme dark for the dark look)

#![windows_subsystem = "windows"]

mod app;
mod camera;
mod demo;
mod export;
mod feedback;
mod formats;
mod i18n;
mod license;
mod math;
mod mesh;
mod more_apps;
mod rate;
mod repair;
mod scene;
mod settings;
mod shell;
mod shots;
mod snapshot;
mod theme;
mod viewport;
mod update;
mod verify;

fn main() {
    // First thing, always: Velopack may need to run an install/uninstall/
    // update hook and exit before any of our own argument handling runs.
    update::run_app_hooks();

    let args: Vec<String> = std::env::args().skip(1).collect();

    // The detached child spawned below; must not spawn another.
    if args.first().map(String::as_str) == Some("--auto-update") {
        update::run_background_update();
        return;
    }
    // Manual (re)registration of "Open with"; the Velopack hooks normally do
    // this.
    match args.first().map(String::as_str) {
        Some("--register-shell") => {
            if let Err(e) = shell::register() {
                eprintln!("{e}");
            }
            return;
        }
        Some("--unregister-shell") => {
            shell::unregister();
            return;
        }
        _ => {}
    }
    if !args.iter().any(|a| a == "--shots") {
        update::maybe_spawn_background_update();
    }

    if let Err(e) = app::run(args) {
        eprintln!("{e}");
    }
}
