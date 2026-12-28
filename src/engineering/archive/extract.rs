use super::*;
use regex::Regex;
use std::sync::LazyLock;
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:图号|图纸编号|drawing[_ ]?no\.?)\s*[:：#]?\s*([a-z0-9][a-z0-9./-]{1,50})")
        .unwrap()
});
static REV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:版次|版本|修订号|rev(?:ision)?\.?)\s*[:：]?\s*([A-Z]?\d{1,4}(?:\.\d+)?|[A-Z])(?:版|[^a-z0-9]|$)|(?:^|[-_ ])([a-z]|\d{1,3}|V\d+(?:\.\d+)?)版").unwrap()
});
static PART: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:部位|工区名称|施工区段)\s*[:：]\s*([^\s，。；|│,]{1,30})|([东西南北中上下左右][一二三四五六七八九十0-9]?(?:工区|区|段|岸)|[A-Za-z一二三四五六七八九十0-9]{1,6}[#号]?(?:工区|区|段|墩|桥台|洞口|隧洞|隧道|楼|井|孔))").unwrap()
});
static QUANTITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(通道净宽|开挖深度|基坑深度|设计标高|底板厚度|支架间距|净宽|净高|埋深|轴距|跨度|标高|厚度|宽度|长度|高度|间距|直径|半径|深度|坡度|流量|风量|压力|荷载|强度|面积|体积|工期|功率|管径|水位|高程|承载力|混凝土强度等级|截面宽度|截面高度|管壁厚度|外径|内径)(?:\s|[：:=为按取值采用设计约是输入原图│|]){0,14}([+-]?\d+(?:\.\d+)?)\s*(mm|cm|m[²³23]/s|m[³3]/min|m[²³23]|mpa|kpa|kn/m[²2]|kn|kw|kg|km|m|天|日|小时|毫米|厘米|千米|米|吨|%|％|°)(?:$|[^A-Za-z0-9²³/])").unwrap()
});
pub(super) fn kind(path: &str) -> &'static str {
    let path = path.to_lowercase();
    if path.ends_with(".dwg") || path.ends_with(".dxf") {
        "图纸"
    } else if path.contains("计算") || path.contains("验算") {
        "计算书"
    } else if path.contains("方案") || path.contains("施工组织") {
        "方案"
    } else if path.contains("交底") {
        "交底"
    } else if path.contains("变更") {
        "变更"
    } else if [
        "图纸",
        "图册",
        "平面图",
        "剖面图",
        "施工图",
        "设计图",
        "详图",
        "图签",
    ]
    .iter()
    .any(|s| path.contains(s))
    {
        "图纸"
    } else {
        "其他"
    }
}
fn tags(re: &Regex, s: &str) -> BTreeSet<String> {
    re.captures_iter(s)
        .filter_map(|m| {
            m.get(1)
                .or_else(|| m.get(2))
                .map(|v| v.as_str().to_uppercase())
        })
        .collect()
}
pub(super) fn parse(d: &mut Document, data: Text) {
    d.warnings = data.warnings;
    let filename = d.path.rsplit('/').next().unwrap_or_default();
    let file = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
    d.kind = kind(filename).into();
    if d.kind == "其他" {
        d.kind = kind(&d.path).into();
    }
    let mut numbers = tags(&NUMBER, file);
    let mut revs = tags(&REV, file);
    let mut parts = tags(&PART, &d.path);
    for (_, line) in &data.lines {
        numbers.extend(tags(&NUMBER, line));
        revs.extend(tags(&REV, line));
        parts.extend(tags(&PART, line));
    }
    if d.kind == "其他" && !numbers.is_empty() {
        d.kind = "图纸".into();
    }
    if d.kind == "图纸" {
        if numbers.len() == 1 {
            d.number = numbers.pop_first().unwrap();
        } else if numbers.len() > 1 {
            d.warnings.push("有多个图号，需核对图签".into());
        }
        if revs.len() == 1 {
            d.revision = revs.pop_first().unwrap();
        } else if revs.len() > 1 {
            d.warnings.push("有多个版次，需核对图签".into());
        }
    }
    let fallback = if parts.len() == 1 {
        parts.pop_first().unwrap()
    } else {
        String::new()
    };
    for (locator, quote) in data.lines {
        let mut parts = tags(&PART, &quote);
        let part = match parts.len() {
            0 => fallback.clone(),
            1 => parts.pop_first().unwrap(),
            _ => String::new(),
        };
        for c in QUANTITY.captures_iter(&quote) {
            let mut value = c[2].to_owned();
            if value.contains('.') {
                value = value.trim_end_matches('0').trim_end_matches('.').to_owned();
            }
            let unit = match &c[3] {
                "毫米" => "mm",
                "厘米" => "cm",
                "米" => "m",
                "千米" => "km",
                "％" => "%",
                s => s,
            };
            d.facts.push(Fact {
                part: part.clone(),
                name: c[1].into(),
                value,
                unit: unit.into(),
                quote: quote.clone(),
                locator: locator.clone(),
            });
            if d.facts.len() >= 1000 {
                d.warnings.push("参数超过单文件上限，已截断".into());
                return;
            }
        }
    }
    if d.facts.iter().any(|f| f.part.is_empty()) {
        d.warnings.push("有参数缺少唯一部位，未跨文件关联".into())
    }
}
