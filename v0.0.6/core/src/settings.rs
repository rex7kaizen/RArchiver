//! Kalıcı ayarlar ve sık kullanılanlar (basit anahtar=değer metin dosyası).

use crate::listing::SortKey;
use crate::waypoints::Waypoint;
use std::fs;
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    /// Ayrıntılı (varsayılan)
    List,
    Compact,
    Grid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub show_hidden: bool,
    pub sort: SortKey,
    pub descending: bool,
    pub folders_first: bool,
    pub view: ViewMode,
    /// 0 RArchiver Koyu Mor, 1 RArchiver Açık Lavanta, 2 Klasik (ZArchiver renkleri)
    pub theme: u8,
    /// 0 küçük, 1 normal, 2 büyük
    pub row_size: u8,
    pub show_time: bool,
    /// Kullanıcının eklediği waypoint'ler
    pub waypoints: Vec<Waypoint>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            show_hidden: true, // Karar: gizli klasörler varsayılan görünür
            sort: SortKey::Name,
            descending: false,
            folders_first: true,
            view: ViewMode::List,
            theme: 0,
            row_size: 1,
            show_time: true,
            waypoints: Vec::new(),
        }
    }
}

fn sort_name(k: SortKey) -> &'static str {
    match k {
        SortKey::Name => "name",
        SortKey::Modified => "modified",
        SortKey::Size => "size",
        SortKey::Type => "type",
    }
}

impl Settings {
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let b = |v: bool| if v { "1" } else { "0" };
        s += &format!("show_hidden={}\n", b(self.show_hidden));
        s += &format!("sort={}\n", sort_name(self.sort));
        s += &format!("descending={}\n", b(self.descending));
        s += &format!("folders_first={}\n", b(self.folders_first));
        s += &format!("view={}\n", match self.view { ViewMode::Grid => "grid", ViewMode::Compact => "compact", ViewMode::List => "list" });
        s += &format!("theme={}\n", self.theme);
        s += &format!("row_size={}\n", self.row_size);
        s += &format!("show_time={}\n", b(self.show_time));
        for w in &self.waypoints {
            s += &format!("wp={}|{}|{}\n", w.name.replace('|', " "), w.icon, w.path.to_string_lossy());
        }
        s
    }

    pub fn from_text(text: &str) -> Self {
        let mut st = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let on = v == "1";
            match k {
                "show_hidden" => st.show_hidden = on,
                "sort" => {
                    st.sort = match v {
                        "modified" => SortKey::Modified,
                        "size" => SortKey::Size,
                        "type" => SortKey::Type,
                        _ => SortKey::Name,
                    }
                }
                "descending" => st.descending = on,
                "folders_first" => st.folders_first = on,
                "view" => st.view = match v { "grid" => ViewMode::Grid, "compact" => ViewMode::Compact, _ => ViewMode::List },
                "theme" => st.theme = v.parse::<u8>().unwrap_or(0).min(2),
                "row_size" => st.row_size = v.parse::<u8>().unwrap_or(1).min(2),
                "show_time" => st.show_time = on,
                "wp" => {
                    let mut it = v.splitn(3, '|');
                    if let (Some(n), Some(i), Some(p)) = (it.next(), it.next(), it.next()) {
                        if !p.is_empty() {
                            st.waypoints.push(Waypoint::new(n, i.parse().unwrap_or(0), p));
                        }
                    }
                }
                _ => {}
            }
        }
        st
    }

    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path).map(|t| Self::from_text(&t)).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(p) = path.parent() {
            fs::create_dir_all(p)?;
        }
        fs::write(path, self.to_text())
    }

    pub fn is_waypoint(&self, p: &Path) -> bool {
        self.waypoints.iter().any(|w| w.path == p)
    }

    pub fn add_waypoint(&mut self, w: Waypoint) {
        if !self.is_waypoint(&w.path) {
            self.waypoints.push(w);
        }
    }

    pub fn remove_waypoint(&mut self, p: &Path) {
        self.waypoints.retain(|w| w.path != p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut s = Settings::default();
        s.theme = 2;
        s.sort = SortKey::Size;
        s.descending = true;
        s.view = ViewMode::Grid;
        s.row_size = 2;
        s.view = ViewMode::Compact;
        s.sort = SortKey::Type;
        s.add_waypoint(Waypoint::new("Kamera", 5, "/storage/emulated/0/DCIM"));
        s.add_waypoint(Waypoint::new("Kamera", 5, "/storage/emulated/0/DCIM"));
        assert_eq!(s.waypoints.len(), 1);
        let t = s.to_text();
        assert_eq!(Settings::from_text(&t), s);
        s.remove_waypoint(Path::new("/storage/emulated/0/DCIM"));
        assert!(s.waypoints.is_empty());
        assert_eq!(Settings::from_text(""), Settings::default());
    }
}
