use crate::{
    QuickAgentApp,
    state::Message,
    weather::{Action, Lookup, Scene, now, provider},
};
use iced::Task;

impl QuickAgentApp {
    fn request_forecast(&mut self) -> Task<Message> {
        let w = &mut self.state.weather;
        let Some(city) = w.station.clone() else {
            return Task::none();
        };
        if w.ui.loading {
            return Task::none();
        }
        w.ui.last_attempt = now();
        w.ui.loading = true;
        w.ui.fetch_id += 1;
        let id = w.ui.fetch_id;
        Task::perform(provider::fetch(w.custom.clone(), city), move |r| {
            Message::Weather(Action::Received(id, r))
        })
    }

    pub(crate) fn update_weather(&mut self, action: Action) -> Task<Message> {
        let w = &mut self.state.weather;
        let mut refresh = false;
        let mut persist = true;
        match action {
            Action::Check => {
                refresh = w.due(now());
                persist = false;
            }
            Action::Refresh => return self.request_forecast(),
            Action::Query(q) => {
                w.reset_search();
                w.ui.query = q.chars().take(48).collect();
                return Task::none();
            }
            Action::Search | Action::Locate => {
                if w.ui.searching.is_some() {
                    return Task::none();
                }
                let query = matches!(action, Action::Search).then(|| w.ui.query.trim().to_string());
                if query.as_deref() == Some("") {
                    return Task::none();
                }
                w.reset_search();
                w.ui.searching = Some(if query.is_some() {
                    Lookup::Search
                } else {
                    Lookup::Locate
                });
                let id = w.ui.search_id;
                return Task::perform(provider::cities(w.custom.clone(), query), move |r| {
                    Message::Weather(Action::Locations(id, r))
                });
            }
            Action::Locations(id, result) => {
                if id != w.ui.search_id {
                    return Task::none();
                }
                let Some(lookup) = w.ui.searching.take() else {
                    return Task::none();
                };
                match result {
                    // Only the explicit first-use IP button opts in to automatic updates.
                    // A search or a possible change of city still needs confirmation.
                    Ok(cities)
                        if lookup == Lookup::Locate && w.station.is_none() && cities.len() == 1 =>
                    {
                        return self.update_weather(Action::Select(cities[0].clone()));
                    }
                    Ok(cities) => w.ui.cities = cities,
                    Err(e) => w.ui.search_error = Some(e),
                }
                return Task::none();
            }
            Action::Select(city) => {
                w.change_city(Some(city));
                refresh = true;
            }
            Action::Forget => w.change_city(None),
            Action::Received(id, result) => {
                if id != w.ui.fetch_id || !w.ui.loading {
                    return Task::none();
                }
                w.ui.loading = false;
                match result {
                    Ok(report) => {
                        w.report = Some(*report);
                        w.ui.error = None;
                    }
                    Err(e) => {
                        w.ui.error = Some(e);
                        persist = false;
                    }
                }
            }
            Action::SetScene(scene) => w.scene = scene,
            Action::EditSource => {
                w.ui.editing = !w.ui.editing;
                w.ui.draft = w.custom.clone();
                w.ui.search_error = None;
                return Task::none();
            }
            Action::EditUrl(value) => {
                w.ui.draft = value.chars().take(512).collect();
                return Task::none();
            }
            Action::SaveSource => {
                let base = match provider::origin(&w.ui.draft) {
                    Ok(url) if url == crate::weather::NMC => String::new(),
                    Ok(url) => url,
                    Err(e) => {
                        w.ui.search_error = Some(e);
                        return Task::none();
                    }
                };
                w.ui.editing = false;
                w.ui.search_error = None;
                if w.custom == base {
                    return Task::none();
                }
                // Do not disclose a prior location to a newly configured service.
                w.change_city(None);
                w.custom = base;
            }
        }
        if persist && self.persist_ui_prefs {
            w.ui.save_failed = w.save().is_err();
        }
        let scene = w.effect();
        w.ui.glass.sync(scene, w.scene == Scene::Off);
        self.state.snow.set_enabled(scene == Scene::Snow);
        if refresh {
            self.request_forecast()
        } else {
            Task::none()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::Weather;

    #[test]
    fn weather_ip_first_use_fetches_and_displays_harbin_at_night() {
        let mut app = QuickAgentApp::boot_inner(false, iced::Size::new(1000., 720.), 1.);
        let city = crate::weather::Station {
            code: "pzXOG".into(),
            city: "哈尔滨".into(),
            province: "黑龙江省".into(),
        };
        let _ = app.update_weather(Action::Locate);
        let id = app.state.weather.ui.search_id;
        let _ = app.update_weather(Action::Locations(id, Ok(vec![city.clone()])));
        let w = &app.state.weather;
        assert_eq!(w.station.as_ref(), Some(&city));
        assert!(w.ui.loading && w.ui.cities.is_empty());
        let fetch = w.ui.fetch_id;
        let mut report = Weather::sample().report.unwrap();
        report.sun = crate::weather::solar::Sun::parse("07:08", "15:49");
        report.condition = "多云".into();
        report.estimated = true;
        report.periods = None;
        app.state.weather.ui.preview_minute = Some(16 * 60 + 20);
        let _ = app.update_weather(Action::Received(fetch, Ok(Box::new(report))));
        let w = &app.state.weather;
        assert_eq!(w.effect(), Scene::Cloud);
        assert_eq!(w.lighting().night, 1.0);
        assert!(!w.ui.loading);
    }

    #[test]
    fn weather_lookup_never_overwrites_search_city_or_manual_background() {
        let mut app = QuickAgentApp::boot_inner(false, iced::Size::new(1000., 720.), 1.);
        let city = Weather::sample().station.unwrap();
        let _ = app.update_weather(Action::Locate);
        let stale = app.state.weather.ui.search_id;
        let _ = app.update_weather(Action::Query(city.city.clone()));
        let _ = app.update_weather(Action::Search);
        let _ = app.update_weather(Action::Locations(stale, Ok(vec![city.clone()])));
        let search = app.state.weather.ui.search_id;
        let _ = app.update_weather(Action::Locations(search, Ok(vec![city.clone()])));
        assert!(app.state.weather.station.is_none());
        assert_eq!(app.state.weather.ui.cities, vec![city.clone()]);
        for scene in [Scene::Off, Scene::Snow] {
            let _ = app.update_weather(Action::Forget);
            let _ = app.update_weather(Action::SetScene(scene));
            let _ = app.update_weather(Action::Locate);
            let id = app.state.weather.ui.search_id;
            let _ = app.update_weather(Action::Locations(id, Ok(vec![city.clone()])));
            assert_eq!(app.state.weather.effect(), scene);
            let _ = app.update_weather(Action::Locate);
            let id = app.state.weather.ui.search_id;
            let mut other = city.clone();
            other.code = "other".into();
            let _ = app.update_weather(Action::Locations(id, Ok(vec![other.clone()])));
            assert_eq!(app.state.weather.station.as_ref(), Some(&city));
            assert_eq!(app.state.weather.ui.cities, vec![other]);
        }
    }

    #[test]
    fn rain_stops_then_drains_without_scheduling_forever() {
        let mut app = QuickAgentApp::boot_inner(false, iced::Size::new(1000., 720.), 1.);
        let _ = app.update_weather(Action::SetScene(Scene::Rain));
        for _ in 0..60 {
            let _ = app.update(Message::SnowTick);
        }
        let _ = app.update_weather(Action::SetScene(Scene::Clear));
        let before = app.state.weather.ui.glass.clone();
        for _ in 0..80 {
            let _ = app.update(Message::SnowTick);
        }
        let now = &app.state.weather.ui.glass;
        assert_eq!(now.seconds, before.seconds);
        assert!(now.moisture > 0.0 && now.moisture < before.moisture);
        for _ in 0..120 {
            let _ = app.update(Message::SnowTick);
        }
        assert_eq!(app.state.weather.ui.glass.moisture, 0.0);
        let _ = app.update_weather(Action::SetScene(Scene::Rain));
        let _ = app.update_weather(Action::SetScene(Scene::Off));
        assert_eq!(app.state.weather.ui.glass.moisture, 0.0);
    }

    #[test]
    fn weather_forget_ignores_late_response_and_manual_snow_works_offline() {
        let mut app = QuickAgentApp::boot_inner(false, iced::Size::new(1000., 720.), 1.);
        app.state.weather = Weather::sample();
        let previous = app.state.weather.report.clone().unwrap();
        app.state.weather.ui.loading = true;
        let _ = app.update_weather(Action::Forget);
        let _ = app.update_weather(Action::Received(0, Ok(Box::new(previous))));
        assert!(app.state.weather.report.is_none());
        assert!(!app.state.weather.due(now()));
        let _ = app.update_weather(Action::SetScene(Scene::Snow));
        assert!(app.state.snow.enabled);
        let _ = app.update(Message::ToggleSnowEffect);
        assert_eq!(app.state.weather.scene, Scene::Off);
    }
    #[test]
    fn weather_failure_keeps_cache_but_never_serializes_searches() {
        let mut app = QuickAgentApp::boot_inner(false, iced::Size::new(1000., 720.), 1.);
        app.state.weather = Weather::sample();
        app.state.weather.ui.query = "unsent query".into();
        app.state.weather.ui.loading = true;
        let _ = app.update_weather(Action::Received(0, Err("offline".into())));
        let w = &app.state.weather;
        assert_eq!(w.ui.error.as_deref(), Some("offline"));
        let json = serde_json::to_string(w).unwrap();
        assert!(!json.contains("unsent query"));
        let cached: Weather = serde_json::from_str(&json).unwrap();
        assert_eq!(cached.effect(), Scene::Rain);
        assert!(!cached.ui.loading);
        assert_eq!(cached.report.unwrap().days.len(), 7);
    }
    #[test]
    fn weather_changing_origin_does_not_forward_the_previous_station() {
        let mut app = QuickAgentApp::boot_inner(false, iced::Size::new(1000., 720.), 1.);
        app.state.weather = Weather::sample();
        let _ = app.update_weather(Action::EditUrl("https://example.cn/bridge/".to_owned()));
        let _ = app.update_weather(Action::SaveSource);
        assert_eq!(app.state.weather.custom, "https://example.cn/bridge");
        assert!(app.state.weather.station.is_none());
    }
}
