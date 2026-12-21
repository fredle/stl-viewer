//! Explorer integration, per user (HKCU, no admin rights): the app appears
//! in "Open with" for 3D model files, and can be picked as their default.
//! It never takes the default itself (.obj and .off have other meanings too).
//!
//! Registered by the Velopack install/update hooks and removed by the
//! uninstall hook (see `update::run_app_hooks`).

use std::path::Path;

use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey, RegCreateKeyExW,
    RegDeleteKeyW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows::core::{HSTRING, PCWSTR};

const CLASSES: &str = r"Software\Classes";
const PROG_ID: &str = "StlViewer.Model";
/// File types offered in "Open with".
pub const EXTENSIONS: [&str; 8] = [".stl", ".3mf", ".obj", ".ply", ".glb", ".gltf", ".off", ".fbx"];
const APP_NAME: &str = "3D Viewer";

/// One registry value to write; `name == None` is the key's default value.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Entry {
    pub key: String,
    pub name: Option<String>,
    pub value: String,
}

/// `"C:\path\app.exe" "%1"`
pub fn open_command(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

fn exe_file_name(exe: &Path) -> String {
    exe.file_name().and_then(|n| n.to_str()).unwrap_or("stl_viewer.exe").to_owned()
}

/// Everything registration writes, under `base` (normally `Software\Classes`).
pub fn plan(base: &str, exe: &Path) -> Vec<Entry> {
    let e = |key: String, name: Option<&str>, value: String| Entry {
        key,
        name: name.map(str::to_owned),
        value,
    };
    let command = open_command(exe);
    let icon = format!("\"{}\",0", exe.display());
    let prog = format!(r"{base}\{PROG_ID}");
    let app = format!(r"{base}\Applications\{}", exe_file_name(exe));
    let mut out = vec![
        e(prog.clone(), None, "3D model".to_owned()),
        e(format!(r"{prog}\DefaultIcon"), None, icon),
        e(format!(r"{prog}\shell\open\command"), None, command.clone()),
        e(app.clone(), Some("FriendlyAppName"), APP_NAME.to_owned()),
        e(format!(r"{app}\shell\open\command"), None, command),
    ];
    for ext in EXTENSIONS {
        out.push(e(format!(r"{base}\{ext}\OpenWithProgids"), Some(PROG_ID), String::new()));
        out.push(e(format!(r"{app}\SupportedTypes"), Some(ext), String::new()));
    }
    out
}

fn set_value(key: &str, name: Option<&str>, value: &str) -> Result<(), String> {
    let mut hkey = HKEY::default();
    let subkey = HSTRING::from(key);
    // SAFETY: registry calls with valid, NUL-terminated strings; the key is
    // closed before returning.
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &subkey,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .ok()
        .map_err(|e| format!("{key}: {e}"))?;
        let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = std::slice::from_raw_parts(data.as_ptr().cast::<u8>(), data.len() * 2);
        let name_w = name.map(HSTRING::from);
        let name_p = name_w.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
        let r = RegSetValueExW(hkey, name_p, None, REG_SZ, Some(bytes)).ok();
        let _ = RegCloseKey(hkey);
        r.map_err(|e| format!("{key}: {e}"))
    }
}

fn delete_tree(key: &str) {
    let subkey = HSTRING::from(key);
    // SAFETY: plain registry calls.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &subkey);
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &subkey);
    }
}

fn delete_value(key: &str, name: &str) {
    let mut hkey = HKEY::default();
    let subkey = HSTRING::from(key);
    // SAFETY: plain registry calls; the key is closed again.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, &subkey, None, KEY_WRITE, &mut hkey).is_ok() {
            let _ = RegDeleteValueW(hkey, &HSTRING::from(name));
            let _ = RegCloseKey(hkey);
        }
    }
}

fn notify_explorer() {
    // SAFETY: documented call with no pointers.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

pub fn register_under(base: &str, exe: &Path) -> Result<(), String> {
    for entry in plan(base, exe) {
        set_value(&entry.key, entry.name.as_deref(), &entry.value)?;
    }
    Ok(())
}

pub fn unregister_under(base: &str, exe: &Path) {
    delete_tree(&format!(r"{base}\{PROG_ID}"));
    delete_tree(&format!(r"{base}\Applications\{}", exe_file_name(exe)));
    for ext in EXTENSIONS {
        delete_value(&format!(r"{base}\{ext}\OpenWithProgids"), PROG_ID);
    }
}

/// Registers the running exe for the current user.
pub fn register() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    register_under(CLASSES, &exe)?;
    notify_explorer();
    Ok(())
}

pub fn unregister() {
    if let Ok(exe) = std::env::current_exe() {
        unregister_under(CLASSES, &exe);
        notify_explorer();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_lists_open_with_entries_without_taking_the_default() {
        let exe = Path::new(r"C:\Apps\StlViewer\current\stl_viewer.exe");
        let plan = plan(r"Software\Test", exe);
        let command = r#""C:\Apps\StlViewer\current\stl_viewer.exe" "%1""#;
        assert!(plan.iter().any(|e| e.key.ends_with(r"StlViewer.Model\shell\open\command") && e.value == command));
        for ext in EXTENSIONS {
            let key = format!(r"Software\Test\{ext}\OpenWithProgids");
            assert!(plan.iter().any(|e| e.key == key && e.name.as_deref() == Some(PROG_ID)), "{ext}");
            // Never the default value of the extension itself.
            let own = format!(r"Software\Test\{ext}");
            assert!(!plan.iter().any(|e| e.key == own && e.name.is_none()), "{ext}");
        }
        let supported = r"Software\Test\Applications\stl_viewer.exe\SupportedTypes";
        assert_eq!(plan.iter().filter(|e| e.key == supported).count(), EXTENSIONS.len());
    }

    #[test]
    fn registers_and_unregisters_under_a_test_key() {
        let base = r"Software\StlViewerTest";
        let exe = Path::new(r"C:\x\stl_viewer.exe");
        register_under(base, exe).unwrap();
        let mut hkey = HKEY::default();
        let key = HSTRING::from(format!(r"{base}\{PROG_ID}\shell\open\command"));
        let opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &key, None, windows::Win32::System::Registry::KEY_READ, &mut hkey).is_ok() };
        if opened {
            unsafe {
                let _ = RegCloseKey(hkey);
            }
        }
        unregister_under(base, exe);
        delete_tree(base);
        assert!(opened);
    }

}
