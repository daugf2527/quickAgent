//! NMC-compatible HTTPS origin. Only explicit city searches and IP lookup send location queries.
use super::{Forecast, NMC, Station, now};
use serde_json::Value;
use std::time::Duration;

pub fn origin(raw: &str) -> Result<String, String> {
    let input = raw.trim().trim_end_matches('/');
    if input.is_empty() {
        return Ok(NMC.into());
    }
    let url = reqwest::Url::parse(input).map_err(|_| "请填写 HTTPS 地址")?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host().is_none()
    {
        return Err("请使用不含账号、查询参数和片段的 HTTPS 地址".into());
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

async fn request(base: &str, path: &str, params: &[(&str, &str)]) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法创建天气客户端")?;
    let mut res = client
        .get(format!("{}{path}", origin(base)?))
        .query(params)
        .send()
        .await
        .map_err(|_| "暂时无法连接天气服务")?;
    if !res.status().is_success() {
        return Err(format!("天气服务返回 {}", res.status()));
    }
    let mut body = Vec::new();
    while let Some(bytes) = res.chunk().await.map_err(|_| "天气数据接收中断")? {
        if body.len() + bytes.len() > 512 * 1024 {
            return Err("天气数据过大".into());
        }
        body.extend_from_slice(&bytes);
    }
    serde_json::from_slice(&body).map_err(|_| "天气接口格式不兼容".into())
}

// Offline headless preset and parser regression fixture; never used as live data.
impl super::Weather {
    pub fn sample() -> Self {
        let v: Value = serde_json::from_str(include_str!("sample.json")).unwrap();
        Self {
            station: Some(serde_json::from_value(v["real"]["station"].clone()).unwrap()),
            report: Some(parse(&v, "HIieJ").unwrap()),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{INTERVAL, Scene, Weather};
    use super::*;
    use serde_json::json;
    #[test]
    #[ignore = "requires explicit network access to www.nmc.cn"]
    fn nmc_online_smoke() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let cities = cities(String::new(), Some("杭州".into())).await.unwrap();
            let city = cities.into_iter().find(|s| s.city == "杭州").unwrap();
            let data = fetch(String::new(), city).await.unwrap();
            assert!(!data.days.is_empty());
            assert!(!data.published.is_empty());
        });
    }
    #[test]
    fn weather_parses_real_station_and_cache_expiry() {
        let mut w = Weather::sample();
        let r = w.report.as_ref().unwrap();
        assert_eq!(w.effect(), Scene::Rain);
        assert_eq!(r.hours.len(), 6);
        assert_eq!(r.days.len(), 7);
        assert_eq!(r.days[1].1, "小雨转多云");
        assert!(!w.due(r.fetched + INTERVAL - 1));
        assert!(w.due(r.fetched + INTERVAL));
        w.report.as_mut().unwrap().fetched = now() - 4 * 3600;
        assert_eq!(w.effect(), Scene::Off);
        w.scene = Scene::Snow;
        assert_eq!(w.effect(), Scene::Snow);
    }
    #[test]
    fn weather_rejects_mismatches_and_marks_night_forecast() {
        let mut v: Value = serde_json::from_str(include_str!("sample.json")).unwrap();
        assert!(parse(&v, "wrong").is_err());
        v["real"]["weather"]["info"] = json!("-");
        v["real"]["publish_time"] = json!("2026-12-15 20:00");
        v["predict"]["detail"][0]["night"]["weather"]["info"] = json!("小雪");
        let r = parse(&v, "HIieJ").unwrap();
        assert!(r.estimated);
        assert_eq!(Scene::from_text(&r.condition), Scene::Snow);
        v["real"]["weather"]["temperature"] = json!(9999);
        assert!(parse(&v, "HIieJ").is_err());
    }
    #[test]
    fn forecast_switches_at_station_sunset_even_with_an_older_observation() {
        let mut v: Value = serde_json::from_str(include_str!("sample.json")).unwrap();
        v["real"]["publish_time"] = json!("2026-12-15 15:30");
        v["real"]["sunriseSunset"] = json!({"sunrise":"07:08", "sunset":"15:49"});
        v["real"]["weather"]["info"] = json!("-");
        v["predict"]["detail"][0]["day"]["weather"]["info"] = json!("晴");
        v["predict"]["detail"][0]["night"]["weather"]["info"] = json!("小雪");
        let mut w = Weather::sample();
        w.report = Some(parse(&v, "HIieJ").unwrap());
        w.ui.preview_minute = Some(15 * 60 + 48);
        assert_eq!(w.effect(), Scene::Clear);
        w.ui.preview_minute = Some(15 * 60 + 49);
        assert_eq!(w.effect(), Scene::Snow);
        assert_eq!(w.lighting().dusk, 1.0);
        w.report.as_mut().unwrap().fetched = now() - 86400;
        assert!(w.station_sun().is_none());
        assert_eq!(w.effect(), Scene::Off);
    }
    #[test]
    fn weather_search_and_source_validation() {
        let v = json!({"data":["invalid","a23|朝阳|辽宁省|/foo","x24|朝阳|北京市|/bar"]});
        assert_eq!(candidates(&v).len(), 2);
        assert_eq!(origin("").unwrap(), NMC);
        for bad in [
            "http://example.cn",
            "https://foo:pass@example.cn",
            "https://example.cn/?key=123",
            r"C:\temp",
            r"\\?\C:\temp",
        ] {
            assert!(origin(bad).is_err());
        }
    }
}

fn valid(s: &Station) -> bool {
    !s.city.trim().is_empty()
        && (1..=24).contains(&s.code.len())
        && s.code.bytes().all(|b| b.is_ascii_alphanumeric())
}
fn candidates(v: &Value) -> Vec<Station> {
    v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let mut fields = item.as_str()?.split('|');
            Some(Station {
                code: fields.next()?.into(),
                city: fields.next()?.into(),
                province: fields.next()?.into(),
            })
        })
        .filter(valid)
        .take(10)
        .collect()
}

pub async fn cities(base: String, query: Option<String>) -> Result<Vec<Station>, String> {
    let found = if let Some(q) = query {
        candidates(&request(&base, "/essearch/api/autocomplete", &[("q", q.trim())]).await?)
    } else {
        let v = request(&base, "/rest/position", &[]).await?;
        serde_json::from_value::<Station>(v)
            .ok()
            .filter(valid)
            .into_iter()
            .collect()
    };
    if found.is_empty() {
        Err("没有找到城市，请尝试其他名称".into())
    } else {
        Ok(found)
    }
}

pub async fn fetch(base: String, station: Station) -> Result<Box<Forecast>, String> {
    let raw = request(&base, "/rest/weather", &[("stationid", &station.code)]).await?;
    parse(&raw["data"], &station.code).map(Box::new)
}

fn string(v: &Value) -> Option<&str> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !matches!(*s, "" | "-" | "9999" | "暂无" | "无"))
}
fn number(v: &Value) -> Option<f32> {
    let n = v.as_f64().or_else(|| v.as_str()?.parse().ok())?;
    (-100.0..=100.0).contains(&n).then_some(n as f32)
}
fn clock(v: &Value) -> Option<&str> {
    string(v)?.split_whitespace().last()?.get(..5)
}
fn parse(v: &Value, code: &str) -> Result<Forecast, String> {
    let real = &v["real"];
    if real["station"]["code"].as_str() != Some(code) {
        return Err("站点已失效，请重新搜索城市".into());
    }
    let weather = &real["weather"];
    let temperature = number(&weather["temperature"]).ok_or("暂无有效气温")?;
    let published = string(&real["publish_time"]).ok_or("缺少实况时间")?;
    let pred = &v["predict"]["detail"];
    let sun = &real["sunriseSunset"];
    let rise = clock(&sun["sunrise"]).unwrap_or("06:00");
    let set = clock(&sun["sunset"]).unwrap_or("18:00");
    let time = clock(&real["publish_time"]).unwrap_or("12:00");
    let phase = if time >= rise && time < set {
        "day"
    } else {
        "night"
    };
    let actual = string(&weather["info"]);
    let condition = actual
        .or_else(|| string(&pred[0][phase]["weather"]["info"]))
        .unwrap_or("暂无天气现象");
    let days = pred
        .as_array()
        .into_iter()
        .flatten()
        .take(7)
        .filter_map(|d| {
            let day = &d["day"]["weather"];
            let night = &d["night"]["weather"];
            let a = string(&day["info"]);
            let b = string(&night["info"]);
            let detail = match (a, b) {
                (Some(a), Some(b)) if a != b => format!("{a}转{b}"),
                _ => a.or(b).unwrap_or("—").to_owned(),
            };
            let temp =
                |w: &Value| number(&w["temperature"]).map_or("—".into(), |t| format!("{t:.0}°"));
            Some((
                string(&d["date"])?.get(5..10)?.to_string(),
                detail,
                format!("{}  /  {}", temp(day), temp(night)),
            ))
        })
        .collect();
    // passedchart is historical, never advertise it as an hourly forecast.
    let mut hours: Vec<_> = v["passedchart"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| Some((clock(&h["time"])?.to_owned(), number(&h["temperature"])?)))
        .take(6)
        .collect();
    hours.reverse();
    let mut detail = Vec::new();
    if let Some(t) = number(&weather["feelst"]) {
        detail.push(format!("体感 {t:.0}°"))
    }
    if let Some(h) = number(&weather["humidity"]).filter(|h| *h >= 0.0) {
        detail.push(format!("湿度 {h:.0}%"))
    }
    if let Some(w) = string(&real["wind"]["direct"]) {
        detail.push(format!(
            "{w} {}",
            string(&real["wind"]["power"]).unwrap_or_default()
        ))
    }
    if let Some(a) = v["air"]["aqi"].as_u64().filter(|a| *a <= 500) {
        detail.push(format!("AQI {a}"))
    }
    let periods = if actual.is_none() {
        string(&pred[0]["day"]["weather"]["info"])
            .zip(string(&pred[0]["night"]["weather"]["info"]))
            .map(|(day, night)| [day.to_owned(), night.to_owned()])
    } else {
        None
    };
    let sun = super::solar::Sun::parse(rise, set)
        .filter(|_| clock(&sun["sunrise"]).is_some() && clock(&sun["sunset"]).is_some());
    let daylight = sun.map_or_else(String::new, |_| format!("日出 {rise}   ·   日落 {set}"));
    Ok(Forecast {
        published: published.into(),
        condition: condition.into(),
        estimated: actual.is_none(),
        temperature,
        detail: detail.join("   ·   "),
        days,
        hours,
        daylight,
        sun,
        periods,
        fetched: now(),
    })
}
