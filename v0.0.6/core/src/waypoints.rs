//! Waypoint'ler (üst çubuktaki hızlı konumlar) ve depolama kullanımı.

use std::path::{Path, PathBuf};

/// Simge numaraları: 0 klasör, 1 depolama, 2 indirilenler, 3 müzik, 4 belgeler,
/// 5 kamera, 6 filmler, 7 resimler, 8 SD kart, 9 yıldız
pub const ICON_COUNT: u8 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waypoint {
    pub name: String,
    pub icon: u8,
    pub path: PathBuf,
}

impl Waypoint {
    pub fn new(name: &str, icon: u8, path: impl Into<PathBuf>) -> Self {
        Self { name: name.to_string(), icon: icon.min(ICON_COUNT - 1), path: path.into() }
    }
}

/// Her zaman görünen varsayılan waypoint'ler (yalnızca var olanlar).
pub fn default_waypoints(start: &Path) -> Vec<Waypoint> {
    let mut v = vec![Waypoint::new("Device storage", 1, start)];
    for (name, icon, dir) in [
        ("Downloads", 2u8, "Download"),
        ("Music", 3, "Music"),
        ("Documents", 4, "Documents"),
        ("Camera", 5, "DCIM"),
        ("Movies", 6, "Movies"),
        ("Pictures", 7, "Pictures"),
    ] {
        let p = start.join(dir);
        if p.is_dir() {
            v.push(Waypoint::new(name, icon, p));
        }
    }
    // Harici SD kart / USB: /storage/XXXX-XXXX
    if let Ok(rd) = std::fs::read_dir("/storage") {
        let mut ext: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                p.is_dir() && n != "emulated" && n != "self" && n.contains('-')
            })
            .collect();
        ext.sort();
        for p in ext {
            v.push(Waypoint::new("SD card", 8, p));
        }
    }
    v
}

/// (boş, toplam) bayt. Başarısızsa None.
pub fn storage_usage(path: &Path) -> Option<(u64, u64)> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
    if r != 0 {
        return None;
    }
    let frsize = st.f_frsize as u64;
    Some((st.f_bavail as u64 * frsize, st.f_blocks as u64 * frsize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_only_existing() {
        let d = std::env::temp_dir().join(format!("rarch_wp_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Download")).unwrap();
        std::fs::create_dir_all(d.join("Music")).unwrap();
        let w = default_waypoints(&d);
        let names: Vec<_> = w.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(&names[..3], ["Device storage", "Downloads", "Music"]);
        assert!(!names.contains(&"Movies"));
        let (free, total) = storage_usage(&d).unwrap();
        assert!(total > 0 && free <= total);
        let _ = std::fs::remove_dir_all(&d);
    }
}
