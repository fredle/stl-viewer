//! Checks a downloaded update before it is applied. Factory-owned: the same file in every app
//! (template/src/verify.rs).
//!
//! The update feed only lists checksums, so whoever can write to the feed could otherwise
//! run code on every installed copy. A package is applied only if:
//!
//! - it holds exactly the files `vpk` makes for this app, and nothing else (Velopack writes
//!   entry paths to disk without checking that they stay inside the install folder);
//! - its manifests, which are not signed, describe this app and ask for nothing extra;
//! - every program in it carries a valid Authenticode signature from the publisher below;
//! - the signed version information says it is this app, at the version the feed offers,
//!   and that version is newer than the running one (so an older release of ours, or
//!   another of our programs, cannot be passed off as an update).
//!
//! The package is read with `zip8`, the same zip version Velopack unpacks it with (see
//! Cargo.toml): another version can read a different name for the same entry.
//!
//! If `vpk` changes what it packs, the release workflow's check fails before publishing.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use semver::Version;
use velopack::bundle::{Manifest, read_manifest_from_string};

/// Common name and organisation on the Azure Trusted Signing certificate. The certificate
/// itself is renewed every few days, so the name is pinned and not the thumbprint.
const PUBLISHER: &str = "FBL Consulting Ltd";

/// ProductName of Velopack's updater, which the package carries as `Squirrel.exe`.
const UPDATER_PRODUCT: &str = "Velopack";

/// The only shortcuts an update may ask for (never `Startup`).
const SHORTCUTS: &[&str] = &["Desktop", "StartMenu", "StartMenuRoot"];

/// What the installed copy knows about itself and what the feed offers.
pub struct Expected<'a> {
    /// Velopack pack id of the installed app.
    pub app_id: &'a str,
    /// File name of the running program.
    pub main_exe: &'a str,
    /// ProductName in the running program's version information.
    pub product: &'a str,
    /// Release channel of the installed app.
    pub channel: &'a str,
    pub running: &'a Version,
    /// Version the feed says this package is.
    pub offered: &'a str,
}

/// The two things read from a program inside the package.
struct Checks {
    signature: fn(&Path) -> Result<(), String>,
    product: fn(&Path) -> Result<(String, String), String>,
}

const CHECKS: Checks = Checks { signature: verify_file, product: product_info };

/// Verifies the package at `path`. Returns the new Update.exe (the package's `Squirrel.exe`),
/// taken from the bytes that were verified.
pub fn verify_package(path: &Path, expected: &Expected) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let work = std::env::temp_dir().join(format!("highbough-verify-{}", std::process::id()));
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let result = check_package(file, &work, expected, &CHECKS);
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// A zip with two entries of one name reads as one entry, so the count in its end record is
/// compared with the count of distinct names. `vpk` writes no archive comment.
fn entry_count(file: &mut (impl Read + Seek)) -> Result<usize, String> {
    let mut end = [0u8; 22];
    file.seek(SeekFrom::End(-22)).map_err(|e| e.to_string())?;
    file.read_exact(&mut end).map_err(|e| e.to_string())?;
    let count = u16::from_le_bytes([end[10], end[11]]);
    if !end.starts_with(b"PK\x05\x06") || end[20..] != [0, 0] || count == u16::MAX {
        return Err("unexpected end of the package".to_string());
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    Ok(usize::from(count))
}

fn read_entry<R: Read + Seek>(zip: &mut zip8::ZipArchive<R>, name: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut entry = zip.by_name(name).map_err(|_| format!("no {name} in the package"))?;
    entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn read_manifest<R: Read + Seek>(zip: &mut zip8::ZipArchive<R>, name: &str, expected: &Expected) -> Result<Manifest, String> {
    let xml = String::from_utf8(read_entry(zip, name)?).map_err(|_| format!("{name}: not text"))?;
    let manifest = read_manifest_from_string(&xml).map_err(|e| format!("{name}: {e}"))?;
    check_manifest(&manifest, expected).map_err(|e| format!("{name}: {e}"))?;
    Ok(manifest)
}

fn check_manifest(m: &Manifest, expected: &Expected) -> Result<(), String> {
    if m.id != expected.app_id {
        return Err(format!("is for {}, not {}", m.id, expected.app_id));
    }
    if m.main_exe != expected.main_exe {
        return Err(format!("main program is {}, not {}", m.main_exe, expected.main_exe));
    }
    if Version::parse(expected.offered).ok().as_ref() != Some(&m.version) {
        return Err(format!("is version {}, not the offered {}", m.version, expected.offered));
    }
    if m.channel != expected.channel {
        return Err(format!("is for channel {}", m.channel));
    }
    if !m.runtime_dependencies.trim().is_empty() {
        return Err("asks for runtime dependencies".to_string());
    }
    // The title becomes a shortcut's file name, and names the stub Update.exe writes to the
    // install folder: one called `Update` would overwrite Update.exe itself.
    if m.title.trim().eq_ignore_ascii_case("update") {
        return Err("title is the updater's name".to_string());
    }
    if m.title.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) || m.title.contains(char::is_control) || m.title.starts_with('.') {
        return Err("title is not a file name".to_string());
    }
    if m.shortcut_locations.split(',').map(str::trim).any(|s| !s.is_empty() && !SHORTCUTS.contains(&s)) {
        return Err(format!("asks for shortcuts in {}", m.shortcut_locations));
    }
    if !m.shortcut_aumid.is_empty() && m.shortcut_aumid != format!("velopack.{}", m.id) {
        return Err(format!("unexpected shortcut id {}", m.shortcut_aumid));
    }
    Ok(())
}

fn check_package(mut file: impl Read + Seek, work: &Path, expected: &Expected, checks: &Checks) -> Result<Vec<u8>, String> {
    let offered = Version::parse(expected.offered).map_err(|_| format!("bad version {}", expected.offered))?;
    if offered <= *expected.running {
        return Err(format!("{offered} is not newer than {}", expected.running));
    }
    if expected.product.is_empty() || expected.app_id.is_empty() {
        return Err("the running app has no product name or id".to_string());
    }
    let records = entry_count(&mut file)?;
    let mut zip = zip8::ZipArchive::new(file).map_err(|e| e.to_string())?;
    if zip.len() != records {
        return Err("two files in the package have the same name".to_string());
    }

    let nuspec = format!("{}.nuspec", expected.app_id);
    let main = format!("lib/app/{}", expected.main_exe);
    let updater = "lib/app/Squirrel.exe".to_string();
    let installed_manifest = "lib/app/sq.version".to_string();
    let manifest = read_manifest(&mut zip, &nuspec, expected)?;
    read_manifest(&mut zip, &installed_manifest, expected)?;
    // vpk names the start-up stub after the title (with `&` still XML-escaped, as the
    // release workflow passes it) or the id.
    let stubs = [manifest.title.clone(), manifest.title.replace('&', "&amp;"), manifest.id.clone()].map(|n| format!("lib/app/{n}_ExecutionStub.exe"));

    // Exact names only: no other folder, `..`, `\`, `:`, `__symlink` or second manifest.
    let allowed: HashSet<&str> = ["[Content_Types].xml", "_rels/.rels", "setup.ico", &nuspec, &installed_manifest, &main, &updater, &stubs[0], &stubs[1], &stubs[2]].into();
    // Names as they are decoded, which is what Velopack writes to disk: two entries stored
    // with different bytes can decode to one name, so entries are read by index below.
    let mut names = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        names.push(zip.by_index_raw(i).map_err(|e| e.to_string())?.name().to_string());
    }
    if let Some(name) = names.iter().find(|n| !allowed.contains(n.as_str())) {
        return Err(format!("unexpected file in package: {name}"));
    }
    // Windows file names ignore case.
    let mut seen = HashSet::new();
    if !names.iter().all(|n| seen.insert(n.to_lowercase())) {
        return Err("two files in the package have the same name".to_string());
    }
    for required in [&main, &updater] {
        if !names.contains(required) {
            return Err(format!("no {required} in the package"));
        }
    }

    let mut update_exe = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let mut bytes = Vec::new();
        zip.by_index(i).and_then(|mut entry| Ok(entry.read_to_end(&mut bytes)?)).map_err(|e| format!("{name}: {e}"))?;
        let is_program = name.ends_with(".exe");
        if !is_program && !bytes.starts_with(b"MZ") {
            continue;
        }
        // Our own file name, never the one in the package.
        let copy = work.join(format!("{i}.exe"));
        std::fs::write(&copy, &bytes).map_err(|e| e.to_string())?;
        (checks.signature)(&copy).map_err(|e| format!("{name}: {e}"))?;
        let (product, version) = (checks.product)(&copy).map_err(|e| format!("{name}: {e}"))?;
        if *name == updater {
            if product != UPDATER_PRODUCT {
                return Err(format!("{name}: is {product}, not the updater"));
            }
            update_exe = bytes;
        } else if product != expected.product {
            return Err(format!("{name}: is {product}, not {}", expected.product));
        } else if Version::parse(&version).ok().as_ref() != Some(&offered) {
            return Err(format!("{name}: is version {version}, not the offered {offered}"));
        }
    }
    Ok(update_exe)
}

/// ProductName and ProductVersion from a program's version information. The signature covers
/// them, so they cannot be changed without breaking it.
pub fn product_info(path: &Path) -> Result<(String, String), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    use windows::core::PCWSTR;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: `block` holds the version resource for as long as the pointers into it are
    // read, and each read stays within the length Windows reports.
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None);
        if size == 0 {
            return Err("no version information".to_string());
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, block.as_mut_ptr().cast()).map_err(|e| e.to_string())?;

        let query = |key: &str| {
            let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
            let mut data = std::ptr::null_mut();
            let mut len = 0u32;
            let found = VerQueryValueW(block.as_ptr().cast(), PCWSTR(key.as_ptr()), &mut data, &mut len).as_bool();
            (found && !data.is_null() && len > 0).then_some((data as *const u16, len as usize))
        };
        // The first language and code page the resource declares.
        let (translation, bytes) = query(r"\VarFileInfo\Translation").ok_or("no version language")?;
        if bytes < 4 {
            return Err("no version language".to_string());
        }
        let table = format!(r"\StringFileInfo\{:04x}{:04x}", *translation, *translation.add(1));
        let text = |name: &str| {
            let (data, len) = query(&format!("{table}\\{name}")).ok_or_else(|| format!("no {name}"))?;
            Ok::<_, String>(String::from_utf16_lossy(std::slice::from_raw_parts(data, len)).trim_end_matches('\0').trim().to_string())
        };
        Ok((text("ProductName")?, text("ProductVersion")?))
    }
}

/// Ok only if Windows trusts the file's embedded signature and the signer is [`PUBLISHER`].
fn verify_file(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::Security::Cryptography::{CERT_NAME_ATTR_TYPE, CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW, szOID_ORGANIZATION_NAME};
    use windows::Win32::Security::WinTrust::*;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwProvFlags: WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data`, `file` and `wide` outlive both calls; the signer pointers come from the
    // state of the first call and are only read before the second one closes it.
    unsafe {
        let status = WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast());
        let signer = if status == 0 { signer_names(data.hWVTStateData) } else { None };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(HWND::default(), &mut action, (&raw mut data).cast());
        if status != 0 {
            return Err(format!("signature not valid (0x{:08X})", status as u32));
        }
        return match signer {
            Some((name, org)) if name == PUBLISHER && org == PUBLISHER => Ok(()),
            Some((name, _)) => Err(format!("signed by {name}, not by {PUBLISHER}")),
            None => Err("no signer".to_string()),
        };
    }

    unsafe fn signer_names(state: HANDLE) -> Option<(String, String)> {
        unsafe {
            let provider = WTHelperProvDataFromStateData(state);
            if provider.is_null() {
                return None;
            }
            let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
            if signer.is_null() {
                return None;
            }
            let cert = WTHelperGetProvCertFromChain(signer, 0);
            if cert.is_null() || (*cert).pCert.is_null() {
                return None;
            }
            let read = |kind: u32, para: Option<*const core::ffi::c_void>| {
                let mut buf = [0u16; 256];
                let len = CertGetNameStringW((*cert).pCert, kind, 0, para, Some(&mut buf)) as usize;
                String::from_utf16_lossy(&buf[..len.saturating_sub(1)])
            };
            Some((
                read(CERT_NAME_SIMPLE_DISPLAY_TYPE, None),
                read(CERT_NAME_ATTR_TYPE, Some(szOID_ORGANIZATION_NAME.0.cast())),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    /// Stands in for a signed program: `MZ|ProductName|ProductVersion`, or unsigned if it
    /// does not start that way.
    fn fake_signature(path: &Path) -> Result<(), String> {
        let bytes = std::fs::read(path).unwrap();
        if bytes.starts_with(b"MZ|") { Ok(()) } else { Err("signature not valid".to_string()) }
    }

    fn fake_product(path: &Path) -> Result<(String, String), String> {
        let text = String::from_utf8(std::fs::read(path).unwrap()).unwrap();
        let mut parts = text.split('|').skip(1).map(str::to_string);
        Ok((parts.next().unwrap(), parts.next().unwrap()))
    }

    const APP: &[u8] = b"MZ|My App|1.2.0";
    const VELOPACK: &[u8] = b"MZ|Velopack|1.2.161";

    /// The manifest `vpk` writes, with `extra` elements added after it.
    fn nuspec(extra: &str) -> Vec<u8> {
        format!(
            "<?xml version=\"1.0\"?><package><metadata><id>MyApp</id><title>My App</title><version>1.2.0</version>\
             <channel>win</channel><mainExe>app.exe</mainExe><shortcutLocations>Desktop,StartMenuRoot</shortcutLocations>\
             <shortcutAumid>velopack.MyApp</shortcutAumid>{extra}</metadata></package>"
        )
        .into_bytes()
    }

    /// The files `vpk` packs for an app.
    fn files() -> Vec<(String, Vec<u8>)> {
        [
            ("[Content_Types].xml", b"<x/>".to_vec()),
            ("MyApp.nuspec", nuspec("")),
            ("setup.ico", b"icon".to_vec()),
            ("_rels/.rels", b"<x/>".to_vec()),
            ("lib/app/app.exe", APP.to_vec()),
            ("lib/app/My App_ExecutionStub.exe", APP.to_vec()),
            ("lib/app/sq.version", nuspec("")),
            ("lib/app/Squirrel.exe", VELOPACK.to_vec()),
        ]
        .map(|(n, b)| (n.to_string(), b))
        .to_vec()
    }

    fn with(name: &str, bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut all = files();
        match all.iter_mut().find(|f| f.0 == name) {
            Some(f) => f.1 = bytes.to_vec(),
            None => all.push((name.to_string(), bytes.to_vec())),
        }
        all
    }

    fn zipped(files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut zip = zip8::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zip.start_file(name.as_str(), zip8::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn check_as(package: Vec<u8>, running: &str, offered: &str) -> Result<Vec<u8>, String> {
        let work = std::env::temp_dir().join(format!("highbough-verify-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&work).unwrap();
        let running = Version::parse(running).unwrap();
        let expected = Expected { app_id: "MyApp", main_exe: "app.exe", product: "My App", channel: "win", running: &running, offered };
        let result = check_package(Cursor::new(package), &work, &expected, &Checks { signature: fake_signature, product: fake_product });
        let _ = std::fs::remove_dir_all(&work);
        result
    }

    fn check(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
        check_as(zipped(files), "1.1.0", "1.2.0")
    }

    fn refused(files: &[(String, Vec<u8>)], why: &str) {
        let err = check(files).unwrap_err();
        assert!(err.contains(why), "expected {why:?}, got {err:?}");
    }

    #[test]
    fn accepts_what_vpk_packs() {
        assert_eq!(check(&files()).unwrap(), VELOPACK);
    }

    /// An `&` in the app's name reaches vpk escaped, and stays so in the stub's file name.
    #[test]
    fn accepts_a_name_with_an_ampersand() {
        let mut all = with("MyApp.nuspec", &nuspec("<title>A &amp; B</title>"));
        all.retain(|f| !f.0.ends_with("_ExecutionStub.exe"));
        all.push(("lib/app/A &amp; B_ExecutionStub.exe".to_string(), APP.to_vec()));
        check(&all).unwrap();
    }

    #[test]
    fn refuses_any_other_file() {
        for name in [
            "lib/app/notes.txt",
            "lib/app/run.cmd.",
            "lib/app/helper.dll",
            "lib/app/../../Startup/x.txt",
            "lib/app/..\\..\\x.txt",
            "lib/app/./app.exe",
            "lib/app/C:x.txt",
            "lib/app/app.exe:stream",
            "/x.txt",
            "C:/x.txt",
            "lib\\app\\app.exe",
            "lib/app/APP.exe",
            "lib/other/app.exe",
            "lib/app/link.__symlink",
            "lib/app/sub/",
            "Other.nuspec",
            "lib/app/MyApp.nuspec",
        ] {
            refused(&with(name, b"x"), "unexpected file");
        }
    }

    /// One entry with two Unicode path fields, the second keyed to the name the first gives.
    /// zip 8 (Velopack) applies both; zip 9 stops after the first, so a check made with it
    /// read `setup.ico` while the installer wrote outside its folder (3D Viewer SECURITY 10).
    #[test]
    fn refuses_a_name_that_zip_versions_read_differently() {
        const HEADER: &str = "setup.icX";
        const OUTSIDE: &str = "lib/app/../../outside.txt";
        // The writer will not add 0x7075 itself, so a placeholder id is patched afterwards.
        const PLACEHOLDER: u16 = 0xBEEF;
        let unicode_path = |of: &str, name: &str| {
            let mut field = vec![1u8];
            let mut crc = flate_crc(of.as_bytes()).to_le_bytes().to_vec();
            field.append(&mut crc);
            field.extend_from_slice(name.as_bytes());
            field.into_boxed_slice()
        };
        let mut zip = zip8::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files() {
            let mut options = zip8::write::FileOptions::<zip8::write::ExtendedFileOptions>::default();
            let name = if name == "setup.ico" {
                options.add_extra_data(PLACEHOLDER, unicode_path(HEADER, "setup.ico"), true).unwrap();
                options.add_extra_data(PLACEHOLDER, unicode_path("setup.ico", OUTSIDE), true).unwrap();
                HEADER.to_string()
            } else {
                name
            };
            zip.start_file(name, options).unwrap();
            zip.write_all(&bytes).unwrap();
        }
        let mut package = zip.finish().unwrap().into_inner();
        let mut patched = 0;
        for at in 0..package.len() - 5 {
            // Id, a length under 256, then the field's version byte.
            if package[at..at + 2] == PLACEHOLDER.to_le_bytes() && package[at + 3..at + 5] == [0, 1] {
                package[at..at + 2].copy_from_slice(&0x7075u16.to_le_bytes());
                patched += 1;
            }
        }
        assert_eq!(patched, 2);
        let err = check_as(package, "1.1.0", "1.2.0").unwrap_err();
        assert!(err.contains(&format!("unexpected file in package: {OUTSIDE}")), "{err}");
    }

    /// CRC-32 as zip uses it.
    fn flate_crc(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0u32, |crc, &b| (0..8).fold(crc ^ u32::from(b), |c, _| (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())))
    }

    /// The check is only sound while it reads with the zip version Velopack unpacks with. If
    /// this fails after an update, move `zip8` in Cargo.toml to Velopack's version.
    #[test]
    fn velopack_unpacks_with_the_zip_version_checked_here() {
        let lock = include_str!("../Cargo.lock").replace('\r', "");
        let velopack = lock.split("[[package]]").find(|p| p.contains("\nname = \"velopack\"\n")).expect("velopack in Cargo.lock");
        // Cargo names the version only when the build has more than one.
        assert!(velopack.contains("\n \"zip\",\n") || velopack.contains("\n \"zip 8."), "velopack no longer unpacks with zip 8");
    }

    #[test]
    fn refuses_two_entries_of_one_name() {
        let mut package = zipped(&with("lib/app/sq.versioX", &nuspec("")));
        let (from, to) = (b"lib/app/sq.versioX", b"lib/app/sq.version");
        while let Some(at) = package.windows(from.len()).position(|w| w == from) {
            package[at..at + to.len()].copy_from_slice(to);
        }
        let err = check_as(package, "1.1.0", "1.2.0").unwrap_err();
        assert!(err.contains("same name"), "{err}");
    }

    /// One name stored as UTF-8 and again in the DOS code page: both would be written out.
    #[test]
    fn refuses_two_entries_that_decode_to_one_name() {
        let mut all = with("MyApp.nuspec", &nuspec("<title>\u{e9}</title>"));
        all.retain(|f| !f.0.ends_with("_ExecutionStub.exe"));
        all.push(("lib/app/\u{e9}_ExecutionStub.exe".to_string(), APP.to_vec()));
        all.push(("lib/app/X_ExecutionStub.exe".to_string(), b"MZ unsigned".to_vec()));
        let mut package = zipped(&all);
        let (from, to) = (b"lib/app/X_Exec", b"lib/app/\x82_Exec");
        while let Some(at) = package.windows(from.len()).position(|w| w == from) {
            package[at..at + to.len()].copy_from_slice(to);
        }
        let err = check_as(package, "1.1.0", "1.2.0").unwrap_err();
        assert!(err.contains("same name"), "{err}");
    }

    /// Stubs for the title and the id that differ only in case are one file on disk.
    #[test]
    fn refuses_names_that_differ_only_in_case() {
        let mut all = with("MyApp.nuspec", &nuspec("<title>myapp</title>"));
        all.retain(|f| !f.0.ends_with("_ExecutionStub.exe"));
        all.push(("lib/app/myapp_ExecutionStub.exe".to_string(), APP.to_vec()));
        all.push(("lib/app/MyApp_ExecutionStub.exe".to_string(), APP.to_vec()));
        refused(&all, "same name");
    }

    #[test]
    fn refuses_manifests_that_differ_from_this_app() {
        for (extra, why) in [
            ("<id>Other</id>", "is for Other"),
            ("<mainExe>Squirrel.exe</mainExe>", "main program"),
            ("<version>9.0.0</version>", "not the offered"),
            ("<channel>..\\x</channel>", "channel"),
            ("<runtimeDependencies>net8</runtimeDependencies>", "runtime dependencies"),
            ("<title>..\\..\\Startup\\x</title>", "not a file name"),
            ("<title>Update</title>", "updater's name"),
            ("<shortcutLocations>Startup</shortcutLocations>", "shortcuts"),
            ("<shortcutAumid>someone.else</shortcutAumid>", "shortcut id"),
        ] {
            // Either manifest: the second is the one the installed app keeps.
            refused(&with("MyApp.nuspec", &nuspec(extra)), why);
            refused(&with("lib/app/sq.version", &nuspec(extra)), why);
        }
    }

    #[test]
    fn refuses_a_package_missing_a_part() {
        for part in ["MyApp.nuspec", "lib/app/sq.version", "lib/app/app.exe", "lib/app/Squirrel.exe"] {
            let mut all = files();
            all.retain(|f| f.0 != part);
            refused(&all, part);
        }
    }

    #[test]
    fn refuses_an_unsigned_program() {
        for name in ["lib/app/app.exe", "lib/app/Squirrel.exe", "lib/app/My App_ExecutionStub.exe", "setup.ico"] {
            refused(&with(name, b"MZ unsigned"), "signature not valid");
        }
    }

    /// An older release of ours, relabelled as newer by whoever writes the feed.
    #[test]
    fn refuses_an_older_release_under_a_newer_number() {
        refused(&with("lib/app/app.exe", b"MZ|My App|1.0.0"), "is version 1.0.0");
        refused(&with("lib/app/My App_ExecutionStub.exe", b"MZ|My App|1.0.0"), "is version 1.0.0");
    }

    /// Another of our signed programs under this app's file name.
    #[test]
    fn refuses_another_of_our_programs() {
        refused(&with("lib/app/app.exe", b"MZ|Other App|1.2.0"), "is Other App");
        refused(&with("lib/app/Squirrel.exe", b"MZ|Other App|1.2.0"), "not the updater");
    }

    #[test]
    fn refuses_a_version_that_is_not_newer() {
        for running in ["1.2.0", "1.3.0"] {
            let err = check_as(zipped(&files()), running, "1.2.0").unwrap_err();
            assert!(err.contains("not newer"), "{err}");
        }
    }

    /// Someone else's valid signature is not ours.
    #[test]
    fn rejects_another_publisher() {
        let other = Path::new(r"C:\Program Files\dotnet\dotnet.exe");
        if other.exists() {
            let err = verify_file(other).unwrap_err();
            assert!(err.contains("not by FBL Consulting Ltd"), "{err}");
        }
    }

    #[test]
    fn rejects_a_file_with_no_signature() {
        let err = verify_file(&std::env::current_exe().unwrap()).unwrap_err();
        assert!(err.contains("signature not valid"), "{err}");
    }

    #[test]
    fn reads_the_product_name_and_version() {
        let (product, version) = product_info(Path::new(r"C:\Windows\System32\notepad.exe")).unwrap();
        assert!(product.contains("Windows") && version.starts_with(|c: char| c.is_ascii_digit()), "{product} {version}");
    }

    /// Accepts a real signed program. Set SIGNED_EXE to one of ours.
    #[test]
    #[ignore]
    fn accepts_our_signature() {
        verify_file(Path::new(&std::env::var("SIGNED_EXE").expect("SIGNED_EXE"))).unwrap();
    }

    /// Run by the release workflow on the package it has just built, so a release that
    /// installed copies would refuse is never published. VERIFY_EXE is the built program:
    /// its file and product names are what an installed copy will expect.
    #[test]
    #[ignore]
    fn accepts_the_release_package() {
        let var = |name: &str| std::env::var(name).expect(name);
        let exe = std::path::PathBuf::from(var("VERIFY_EXE"));
        let (product, _) = product_info(&exe).unwrap();
        let version = var("VERIFY_VERSION");
        verify_package(
            Path::new(&var("VERIFY_PACKAGE")),
            &Expected {
                app_id: &var("VERIFY_APP_ID"),
                main_exe: exe.file_name().unwrap().to_str().unwrap(),
                product: &product,
                channel: "win",
                running: &Version::new(0, 0, 0),
                offered: &version,
            },
        )
        .unwrap();
    }
}
