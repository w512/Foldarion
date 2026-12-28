//! Preferences kept between runs, in a small `key=value` text file.

use crate::ui::treemap::{ALL_LEVELS, ColorScheme, ViewOpts};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

/// Allowed values of the "Min block px" slider.
pub const MIN_SIDE_RANGE: RangeInclusive<f32> = 2.0..=24.0;
/// Choices for the number of levels on the map.
pub const LEVELS: [(u8, &str); 4] = [
    (2, "2 levels"),
    (3, "3 levels"),
    (4, "4 levels"),
    (ALL_LEVELS, "All levels"),
];

/// Light/dark preference; `System` follows the OS.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum ThemePref {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemePref {
    pub const ALL: [ThemePref; 3] = [ThemePref::System, ThemePref::Dark, ThemePref::Light];

    pub fn label(self) -> &'static str {
        match self {
            ThemePref::System => "System",
            ThemePref::Dark => "Dark",
            ThemePref::Light => "Light",
        }
    }

    fn as_key(self) -> &'static str {
        match self {
            ThemePref::System => "system",
            ThemePref::Dark => "dark",
            ThemePref::Light => "light",
        }
    }
}

/// Where the window was.
#[derive(Clone, PartialEq, Debug)]
pub struct WindowPlace {
    /// Left, top, width, height within the display.
    pub bounds: [f32; 4],
    pub maximized: bool,
    /// Identifies the display, if the system tells.
    pub display: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    /// Last folder scanned; pre-fills the picker and the "scan again" button.
    pub last_dir: Option<PathBuf>,
    pub theme: ThemePref,
    pub opts: ViewOpts,
    /// Show the "largest files" side panel.
    pub show_top: bool,
    /// Show the folder tree.
    pub show_tree: bool,
    /// Leave other volumes mounted below the scanned folder out of the scan.
    pub one_volume: bool,
    /// Sizes are the space on the disk rather than the length of the files.
    pub on_disk: bool,
    pub window: Option<WindowPlace>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            last_dir: None,
            theme: ThemePref::default(),
            opts: ViewOpts::default(),
            show_top: false,
            show_tree: true,
            one_volume: true,
            on_disk: false,
            window: None,
        }
    }
}

impl Settings {
    /// The settings file of the current user.
    pub fn default_path() -> Option<PathBuf> {
        let var = |name| {
            env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let dir = if cfg!(target_os = "macos") {
            var("HOME")?.join("Library/Application Support/Foldarion")
        } else if cfg!(windows) {
            var("APPDATA")?.join("Foldarion")
        } else {
            var("XDG_CONFIG_HOME")
                .or_else(|| Some(var("HOME")?.join(".config")))?
                .join("foldarion")
        };
        Some(dir.join("settings.conf"))
    }

    /// Reads the file; whatever is missing or malformed keeps its default.
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path).map_or_else(|_| Self::default(), |text| Self::parse(&text))
    }

    /// Replaces the file in one step, so that a crash cannot leave half of it.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, self.to_text())?;
        fs::rename(&temporary, path)
    }

    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for (key, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let flag = |target: &mut bool| match value {
                "1" => *target = true,
                "0" => *target = false,
                _ => {}
            };
            match key {
                "last_dir" => s.last_dir = Some(value.into()),
                "theme" => {
                    if let Some(theme) = ThemePref::ALL.into_iter().find(|t| t.as_key() == value) {
                        s.theme = theme;
                    }
                }
                "color_scheme" => {
                    if let Some(scheme) = ColorScheme::from_key(value) {
                        s.opts.scheme = scheme;
                    }
                }
                "units" => s.opts.binary = value != "decimal",
                "min_side" => {
                    if let Ok(px) = value.parse::<f32>()
                        && MIN_SIDE_RANGE.contains(&px)
                    {
                        s.opts.min_side = px;
                    }
                }
                "map_levels" => {
                    if let Ok(levels) = value.parse::<u8>()
                        && LEVELS.iter().any(|&(n, _)| n == levels)
                    {
                        s.opts.levels = levels;
                    }
                }
                "colorblind" => flag(&mut s.opts.colorblind),
                "show_percent" => flag(&mut s.opts.show_percent),
                "show_legend" => flag(&mut s.opts.show_legend),
                "show_top" => flag(&mut s.show_top),
                "show_tree" => flag(&mut s.show_tree),
                "one_volume" => flag(&mut s.one_volume),
                "size" => s.on_disk = value == "disk",
                "window" => s.window = parse_window(value),
                _ => {}
            }
        }
        s
    }

    fn to_text(&self) -> String {
        let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
        let mut lines = vec![
            ("theme", self.theme.as_key().to_owned()),
            ("color_scheme", self.opts.scheme.as_key().to_owned()),
            (
                "units",
                if self.opts.binary {
                    "binary"
                } else {
                    "decimal"
                }
                .to_owned(),
            ),
            ("min_side", self.opts.min_side.to_string()),
            ("map_levels", self.opts.levels.to_string()),
            ("colorblind", flag(self.opts.colorblind)),
            ("show_percent", flag(self.opts.show_percent)),
            ("show_legend", flag(self.opts.show_legend)),
            ("show_top", flag(self.show_top)),
            ("show_tree", flag(self.show_tree)),
            ("one_volume", flag(self.one_volume)),
            (
                "size",
                if self.on_disk { "disk" } else { "length" }.to_owned(),
            ),
        ];
        // A path that does not survive as one line of text is not kept.
        if let Some(dir) = self.last_dir.as_ref().and_then(|dir| dir.to_str())
            && !dir.contains(['\n', '\r'])
        {
            lines.push(("last_dir", dir.to_owned()));
        }
        if let Some(window) = &self.window {
            let [x, y, w, h] = window.bounds;
            let state = if window.maximized { "max" } else { "normal" };
            let display = window.display.as_deref().unwrap_or_default();
            lines.push(("window", format!("{x} {y} {w} {h} {state} {display}")));
        }
        lines
            .into_iter()
            .map(|(key, value)| format!("{key}={value}\n"))
            .collect()
    }
}

fn parse_window(value: &str) -> Option<WindowPlace> {
    let mut parts = value.split_whitespace();
    let mut number = || {
        let n: f32 = parts.next()?.parse().ok()?;
        n.is_finite().then_some(n)
    };
    let bounds = [number()?, number()?, number()?, number()?];
    Some(WindowPlace {
        bounds,
        maximized: parts.next()? == "max",
        display: parts.next().map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_restart() {
        // Every value differs from its default.
        let settings = Settings {
            last_dir: Some("/tmp/a = b".into()),
            theme: ThemePref::Light,
            opts: ViewOpts {
                scheme: ColorScheme::Heat,
                min_side: 11.5,
                show_percent: false,
                binary: false,
                colorblind: true,
                show_legend: false,
                levels: ALL_LEVELS,
            },
            show_top: true,
            show_tree: false,
            one_volume: false,
            on_disk: true,
            window: Some(WindowPlace {
                bounds: [-10.0, 20.5, 800.0, 600.0],
                maximized: true,
                display: Some("37D8832A-2D66".into()),
            }),
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/settings.conf");
        settings.save(&path).unwrap();
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
    }

    #[test]
    fn missing_or_malformed_values_keep_the_defaults() {
        let missing = Settings::load(Path::new("/nonexistent/settings.conf"));
        assert_eq!(missing, Settings::default());
        let text = "min_side=NaN\nmap_levels=9\ntheme=pink\nshow_tree=maybe\n\
                    window=1 2 x\nnonsense\nunknown=1\n";
        assert_eq!(Settings::parse(text), Settings::default());
    }
}
