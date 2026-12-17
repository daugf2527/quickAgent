//! NMC station clocks are Beijing time, independent of the desktop time zone.
use super::{Forecast, Weather, now};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Sun {
    rise: u16,
    set: u16,
}

impl Default for Sun {
    fn default() -> Self {
        Self {
            rise: 360,
            set: 1080,
        }
    }
}

fn minute(text: &str) -> Option<u16> {
    let (h, m) = text.split_once(':')?;
    if h.len() != 2 || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let h = h.parse::<u16>().ok()?;
    let m = m.parse::<u16>().ok()?;
    if h >= 24 || m >= 60 {
        return None;
    }
    Some(h * 60 + m)
}

fn beijing_minute(epoch: u64) -> u16 {
    ((epoch / 60 + 480) % 1440) as u16
}

impl Sun {
    pub fn parse(rise: &str, set: &str) -> Option<Self> {
        let sun = Self {
            rise: minute(rise)?,
            set: minute(set)?,
        };
        sun.valid().then_some(sun)
    }

    fn valid(self) -> bool {
        self.rise < self.set && self.set < 1440
    }

    fn at(self, time: u16) -> Lighting {
        // On the horizon there is only afterglow: never carry direct rays past sunset.
        let rising = time.abs_diff(self.rise) <= time.abs_diff(self.set);
        let distance = time.abs_diff(if rising { self.rise } else { self.set });
        let t = (distance as f32 / 30.).min(1.);
        let strength = t * t * (3. - 2. * t);
        let is_night = time < self.rise || time >= self.set;
        Lighting {
            day: if is_night { 0. } else { strength },
            night: if is_night { strength } else { 0. },
            dawn: if rising { 1. - strength } else { 0. },
            dusk: if rising { 0. } else { 1. - strength },
            is_night,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lighting {
    pub day: f32,
    pub night: f32,
    pub dawn: f32,
    pub dusk: f32,
    pub is_night: bool,
}

impl Lighting {
    pub fn name(self) -> &'static str {
        if self.dawn > 0. {
            "晨曦"
        } else if self.dusk > 0. {
            "晚霞"
        } else if self.is_night {
            "夜间"
        } else {
            "白天"
        }
    }
}

impl Weather {
    pub fn station_sun(&self) -> Option<Sun> {
        let r = self.report.as_ref()?;
        if now().checked_sub(r.fetched)? >= 86400 {
            return None;
        }
        if let Some(sun) = r.sun.filter(|s| s.valid()) {
            return Some(sun);
        }
        // The previous cache stored only the formatted line, not numeric minutes.
        let mut times = r
            .daylight
            .split_whitespace()
            .filter(|word| word.contains(':'));
        Sun::parse(times.next()?, times.next()?)
    }

    pub fn lighting(&self) -> Lighting {
        let minute = self
            .ui
            .preview_minute
            .unwrap_or_else(|| beijing_minute(now()));
        self.station_sun().unwrap_or_default().at(minute)
    }
}

impl Forecast {
    pub fn description(&self, light: Lighting) -> &str {
        if self.estimated
            && let Some(pair) = &self.periods
        {
            return &pair[usize::from(light.is_night)];
        }
        &self.condition
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::Scene;

    #[test]
    fn harbin_uses_current_beijing_time_not_observation_time() {
        let mut w = Weather::sample();
        let r = w.report.as_mut().unwrap();
        r.published = "2026-12-15 15:30".into();
        r.sun = Sun::parse("07:08", "15:49");
        r.estimated = true;
        r.periods = Some(["晴".into(), "小雪".into()]);
        w.ui.preview_minute = Some(beijing_minute(7 * 3600 + 48 * 60));
        assert_eq!(w.effect(), Scene::Clear);
        w.ui.preview_minute = Some(949);
        assert_eq!(w.effect(), Scene::Snow);
        assert_eq!(w.lighting().dusk, 1.);
        w.ui.preview_minute = Some(966);
        assert_eq!(w.lighting().day, 0.);
        assert!(w.lighting().night > 0.5);
        w.report.as_mut().unwrap().estimated = false;
        assert_eq!(w.effect(), Scene::Rain);
        w.scene = Scene::Clear;
        assert_eq!(w.effect(), Scene::Clear);
        assert!(w.lighting().is_night);
        assert_eq!(beijing_minute(16 * 3600), 0);
    }

    #[test]
    fn light_is_continuous_and_normalized_across_midnight_and_twilight() {
        let sun = Sun::parse("07:08", "15:49").unwrap();
        assert_eq!(sun.at(428).dawn, 1.);
        assert_eq!(sun.at(458).day, 1.);
        assert_eq!(sun.at(979).night, 1.);
        let mut prev = sun.at(1439);
        for m in 0..1440 {
            let l = sun.at(m);
            assert!((l.day + l.night + l.dawn + l.dusk - 1.).abs() < 0.00001);
            assert!((l.day - prev.day).abs() < 0.051 && (l.night - prev.night).abs() < 0.051);
            prev = l;
        }
    }

    #[test]
    fn bad_sun_times_and_legacy_cache_fall_back_safely() {
        for value in ["", "-", "06:60", "19:00", "99:00", "xx:yy"] {
            assert!(Sun::parse(value, "18:00").is_none());
        }
        let mut old = serde_json::to_value(Weather::sample()).unwrap();
        let report = old["report"].as_object_mut().unwrap();
        report.remove("sun");
        report.remove("periods");
        let mut w: Weather = serde_json::from_value(old).unwrap();
        assert_eq!(w.station_sun(), Sun::parse("06:47", "17:00"));
        w.report.as_mut().unwrap().daylight.clear();
        assert!(w.station_sun().is_none());
        w.ui.preview_minute = Some(12 * 60);
        assert_eq!(w.lighting().day, 1.);
        w.ui.preview_minute = Some(23 * 60);
        assert_eq!(w.lighting().night, 1.);
    }
}
