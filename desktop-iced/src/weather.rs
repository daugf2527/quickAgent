//! City-level, opt-in weather. No kernel, model or browser session is involved.
pub mod provider;
pub mod solar;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub const NMC: &str = "https://www.nmc.cn";
pub const INTERVAL: u64 = 1800;

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Scene {
    #[default]
    Auto,
    Off,
    Clear,
    Cloud,
    Mist,
    Rain,
    Snow,
}
impl Scene {
    pub fn from_text(text: &str) -> Self {
        if text.contains('雪') || text.contains("冰粒") {
            Self::Snow
        } else if text.contains(['雨', '雹']) {
            Self::Rain
        } else if text.contains(['雾', '霾', '沙', '尘']) {
            Self::Mist
        } else if text.contains(['云', '阴']) {
            Self::Cloud
        } else if text.contains('晴') {
            Self::Clear
        } else {
            Self::Off
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Station {
    pub code: String,
    pub city: String,
    pub province: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Forecast {
    pub published: String,
    pub condition: String,
    pub estimated: bool,
    pub temperature: f32,
    pub detail: String,
    pub daylight: String,
    #[serde(default)]
    pub sun: Option<solar::Sun>,
    #[serde(default)]
    pub periods: Option<[String; 2]>,
    pub days: Vec<(String, String, String)>,
    pub hours: Vec<(String, f32)>,
    pub fetched: u64,
}

#[derive(Debug, Clone)]
pub enum Action {
    Query(String),
    Search,
    Locate,
    Select(Station),
    Forget,
    Refresh,
    Check,
    SetScene(Scene),
    EditSource,
    EditUrl(String),
    SaveSource,
    Locations(u64, Result<Vec<Station>, String>),
    Received(u64, Result<Box<Forecast>, String>),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Weather {
    pub station: Option<Station>,
    pub report: Option<Forecast>,
    pub scene: Scene,
    pub custom: String,
    #[serde(skip)]
    pub ui: Controls,
}

/// Non-persistent, active-window time. After rain stops the pattern freezes
/// while the remaining water evaporates, without scheduling a permanent timer.
#[derive(Debug, Clone, Default)]
pub struct WetGlass {
    pub seconds: f32,
    pub moisture: f32,
}

pub const RAIN_PERIOD: std::time::Duration = std::time::Duration::from_millis(66);

impl WetGlass {
    pub fn sync(&mut self, scene: Scene, disabled: bool) {
        if disabled || scene == Scene::Snow {
            *self = Self::default();
        } else if scene == Scene::Rain && self.moisture == 0.0 {
            // Start with fine dew visible even before the first animation frame.
            self.moisture = 0.55;
        }
    }

    pub fn tick(&mut self, raining: bool) {
        let dt = RAIN_PERIOD.as_secs_f32();
        if raining {
            self.seconds += dt;
            self.moisture = (self.moisture + dt / 4.0).min(1.0);
        } else {
            self.moisture = (self.moisture - dt / 12.0).max(0.0);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
    Search,
    Locate,
}

#[derive(Debug, Clone, Default)]
pub struct Controls {
    pub editing: bool,
    pub draft: String,
    pub query: String,
    pub cities: Vec<Station>,
    pub searching: Option<Lookup>,
    pub loading: bool,
    pub search_id: u64,
    pub fetch_id: u64,
    pub search_error: Option<String>,
    pub error: Option<String>,
    pub save_failed: bool,
    pub phase: f32,
    pub glass: WetGlass,
    pub last_attempt: u64,
    /// Only used by deterministic offscreen previews. Never persisted.
    pub preview_minute: Option<u16>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Weather {
    pub fn load(enabled: bool, old_snow: bool) -> Self {
        if enabled {
            let path = crate::kernel::desktop_data_dir().join("weather.json");
            if let Some(mut saved) = std::fs::read(path)
                .ok()
                .and_then(|v| serde_json::from_slice::<Self>(&v).ok())
            {
                if saved.station.is_none() {
                    saved.report = None;
                }
                return saved;
            }
        }
        Self {
            scene: if old_snow { Scene::Snow } else { Scene::Auto },
            ..Self::default()
        }
    }
    pub fn save(&self) -> std::io::Result<()> {
        let dir = crate::kernel::desktop_data_dir();
        std::fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!("weather-{}.tmp", std::process::id()));
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(tmp, dir.join("weather.json"))
    }
    pub fn effect(&self) -> Scene {
        if self.scene != Scene::Auto {
            return self.scene;
        }
        self.report
            .as_ref()
            .filter(|r| now().saturating_sub(r.fetched) < 3 * 3600)
            .map(|r| Scene::from_text(r.description(self.lighting())))
            .unwrap_or(Scene::Off)
    }
    pub fn due(&self, time: u64) -> bool {
        let last = self
            .ui
            .last_attempt
            .max(self.report.as_ref().map_or(0, |r| r.fetched));
        self.station.is_some() && !self.ui.loading && (last > time || time - last >= INTERVAL)
    }
    pub fn reset_search(&mut self) {
        self.ui.search_id += 1;
        self.ui.search_error = None;
        self.ui.searching = None;
        self.ui.cities.clear();
    }
    pub fn change_city(&mut self, city: Option<Station>) {
        self.reset_search();
        self.ui.query.clear();
        self.ui.fetch_id += 1;
        self.ui.error = None;
        self.ui.loading = false;
        self.ui.last_attempt = 0;
        self.report = None;
        self.station = city;
    }
}
