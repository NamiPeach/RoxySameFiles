//! Те, що залежить від системи.
use std::fs::{File, Metadata};
use std::path::{Path, PathBuf};

/// Людина відмовилася у вікні Windows.
pub const STOPPED: &str = "Видалення скасовано.";

pub struct Disk {
    pub root: PathBuf,
    pub label: String,
    pub used: u64,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt, io::AsRawHandle};
    use windows_sys::Win32::{Storage::FileSystem::*, System::Com::*, System::Registry::*, UI::Shell::*, UI::WindowsAndMessaging::GetForegroundWindow};

    pub fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(Some(0)).collect()
    }
    /// Довгі шляхи Windows відкриває лише з таким початком.
    pub fn long(p: &Path) -> PathBuf {
        let s = p.as_os_str();
        if s.len() < 240 || s.to_string_lossy().starts_with(r"\\") {
            return p.to_path_buf();
        }
        let mut o = std::ffi::OsString::from(r"\\?\");
        o.push(s);
        o.into()
    }
    pub fn is_link(m: &Metadata) -> bool {
        // Хмарні теки теж мають позначку reparse, але це справжні теки.
        m.file_type().is_symlink()
    }
    pub fn in_cloud(m: &Metadata) -> bool {
        m.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0
    }
    pub fn link_id(f: &File) -> Option<(u64, u64)> {
        unsafe {
            let mut i: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
            (GetFileInformationByHandle(f.as_raw_handle() as _, &mut i) != 0 && i.nNumberOfLinks > 1)
                .then(|| (i.dwVolumeSerialNumber as u64, (i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64))
        }
    }
    pub fn windows_dir() -> Option<PathBuf> {
        Some(std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()).into())
    }
    pub fn disks() -> Vec<Disk> {
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| mask >> i & 1 == 1)
            .filter_map(|i| {
                let root = PathBuf::from(format!("{}:\\", (b'A' + i) as char));
                let w = wide(&root);
                // 2 - знімний, 3 - звичайний; мережеві диски й дисководи не чіпаємо
                if !matches!(unsafe { GetDriveTypeW(w.as_ptr()) }, 2 | 3) {
                    return None;
                }
                let (mut all, mut free) = (0u64, 0u64);
                (unsafe { GetDiskFreeSpaceExW(w.as_ptr(), std::ptr::null_mut(), &mut all, &mut free) } != 0 && all > 0)
                    .then(|| Disk { root, label: format!("{}:", (b'A' + i) as char), used: all - free })
            })
            .collect()
    }
    /// Відкриває Провідник і виділяє там файл або теку.
    pub fn reveal(p: &Path) {
        let p = p.to_path_buf();
        std::thread::spawn(move || {
            let ok = unsafe {
                CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
                let id = ILCreateFromPathW(wide(&p).as_ptr());
                let ok = !id.is_null() && SHOpenFolderAndSelectItems(id, 0, std::ptr::null(), 0) >= 0;
                if !id.is_null() {
                    ILFree(id);
                }
                CoUninitialize();
                ok
            };
            if !ok {
                // Запасний шлях. Лапки тут саме такі: Провідник розбирає рядок по-своєму.
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
            }
        });
    }
    /// Чи є на цьому диску Кошик. На флешках його немає, у мережевих тек теж.
    pub fn has_bin(p: &Path) -> bool {
        match p.components().next() {
            Some(std::path::Component::Prefix(x)) => {
                let mut root = std::ffi::OsString::from(x.as_os_str());
                root.push("\\");
                unsafe { GetDriveTypeW(wide(Path::new(&root)).as_ptr()) == 3 }
            }
            _ => false,
        }
    }
    /// Переносить файл або теку в Кошик. Якщо Кошика немає (флешка) або файл завеликий для нього,
    /// Windows сама перепитає, чи видалити назавжди.
    pub fn trash(p: &Path) -> Result<(), String> {
        let mut from = wide(p);
        if from.len() > 259 {
            return Err("Шлях задовгий для Кошика. Видали через Провідник.".into());
        }
        from.push(0);
        let code = unsafe {
            CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
            op.hwnd = GetForegroundWindow();
            op.wFunc = FO_DELETE;
            op.pFrom = from.as_ptr();
            op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT | FOF_NOERRORUI) as u16;
            let code = SHFileOperationW(&mut op);
            CoUninitialize();
            if code == 0 && op.fAnyOperationsAborted != 0 { -1 } else { code }
        };
        match (code, p.exists()) {
            (_, false) => Ok(()),
            (-1, _) => Err(STOPPED.into()),
            _ => Err("Windows не дала видалити. Можливо, файл відкритий в іншій програмі.".into()),
        }
    }
    /// Колір, який людина вибрала в параметрах Windows.
    pub fn accent() -> Option<[u8; 3]> {
        let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent\0".encode_utf16().collect();
        let name: Vec<u16> = "AccentPalette\0".encode_utf16().collect();
        let (mut b, mut n) = ([0u8; 32], 32u32);
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), b.as_mut_ptr() as _, &mut n) };
        // четвертий колір - основний, п'ятий - темніший, на ньому добре видно білий напис
        (r == 0 && n >= 20).then(|| [b[16], b[17], b[18]])
    }
    pub fn local_date(secs: i64) -> (i32, u32, u32) {
        use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
        #[link(name = "kernel32")]
        extern "system" {
            fn FileTimeToSystemTime(f: *const FILETIME, s: *mut SYSTEMTIME) -> i32;
            fn SystemTimeToTzSpecificLocalTime(z: *const core::ffi::c_void, u: *const SYSTEMTIME, l: *mut SYSTEMTIME) -> i32;
        }
        unsafe {
            let t = (secs.max(0) as u64 + 11_644_473_600) * 10_000_000;
            let f = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
            let (mut u, mut l): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
            FileTimeToSystemTime(&f, &mut u);
            SystemTimeToTzSpecificLocalTime(std::ptr::null(), &u, &mut l);
            (l.wYear as i32, l.wMonth as u32, l.wDay as u32)
        }
    }
}

#[cfg(not(windows))]
mod imp {
    //! Лише для перевірок під час розробки.
    use super::*;
    use std::os::unix::fs::MetadataExt;
    pub fn long(p: &Path) -> PathBuf { p.to_path_buf() }
    pub fn is_link(m: &Metadata) -> bool { m.file_type().is_symlink() }
    pub fn in_cloud(_: &Metadata) -> bool { false }
    pub fn link_id(f: &File) -> Option<(u64, u64)> { f.metadata().ok().filter(|m| m.nlink() > 1).map(|m| (m.dev(), m.ino())) }
    pub fn windows_dir() -> Option<PathBuf> { None }
    pub fn disks() -> Vec<Disk> { vec![Disk { root: "/".into(), label: "/".into(), used: 0 }] }
    pub fn reveal(_: &Path) {}
    pub fn has_bin(_: &Path) -> bool { true }
    pub fn trash(p: &Path) -> Result<(), String> {
        let to = std::env::temp_dir().join(format!("same-trash-{}-{}", std::process::id(), std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()));
        std::fs::rename(p, to).map_err(|e| e.to_string())
    }
    pub fn accent() -> Option<[u8; 3]> { None }
    pub fn local_date(secs: i64) -> (i32, u32, u32) {
        let z = secs.div_euclid(86400) + 719_468;
        let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        ((yoe + era * 400 + (m <= 2) as i64) as i32, m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
    }
}
pub use imp::*;
