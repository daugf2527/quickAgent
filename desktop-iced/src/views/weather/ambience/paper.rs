//! Software mode: cache one low-resolution wash and let iced scale it. No timer,
//! full-resolution mask or repeated path tessellation when the transcript scrolls.
use super::{COMPOSER_FADE, OUTER_FADE, SIDEBAR_FADE, smooth_fade};
use crate::{
    state::Message,
    weather::{Scene, solar::Lighting},
};
use iced::{ContentFit, Element, Length, widget::image};
use std::cell::RefCell;

thread_local! {
    static LAST: RefCell<Option<(Scene, bool, Lighting, image::Handle)>> = const { RefCell::new(None) };
}

pub(super) fn sky(scene: Scene, dark: bool, light: Lighting) -> Element<'static, Message> {
    let handle = LAST.with_borrow_mut(|last| {
        if let Some((kind, ink, saved_light, img)) = last
            && (*kind, *ink, *saved_light) == (scene, dark, light)
        {
            return img.clone();
        }
        let mut pixels = Vec::with_capacity(320 * 200 * 4);
        for y in 0..200 {
            for x in 0..320 {
                pixels.extend(lit_pixel(
                    scene,
                    dark,
                    x as f32 / 319.,
                    y as f32 / 199.,
                    light,
                ));
            }
        }
        let img = image::Handle::from_rgba(320, 200, pixels);
        *last = Some((scene, dark, light, img.clone()));
        img
    });
    image(handle)
        .content_fit(ContentFit::Fill)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn lit_pixel(scene: Scene, dark: bool, x: f32, y: f32, light: Lighting) -> [u8; 4] {
    let (rgb, opacity) = match scene {
        Scene::Clear => {
            let a = (1.14 - x) / (1.34 - x + y);
            let ray = |center: f32, w: f32| (1. - ((a - center) / w).abs()).max(0.).powi(2);
            let level =
                ray(0.48, 0.12) + ray(0.57, 0.05) + 0.6 * ray(0.32, 0.10) + 0.7 * ray(0.66, 0.08);
            let fade = (1. - (1.14 - x).hypot(y + 0.2) * 0.58).max(0.);
            ([255, 185, 76], fade * (0.08 + level * 0.52))
        }
        Scene::Snow => ([123, 180, 221], 0.06 + 0.16 * x * (1. - y)),
        Scene::Rain => ([68, 141, 198], 0.04 + 0.13 * x * (1. - y)),
        _ => {
            let fog = scene == Scene::Mist;
            let v = y * if fog { 40. } else { 14. };
            let folds = (v + (x * 8.).cos() * 1.4).sin() + 0.6 * (v * 1.7 - 13. * x).cos();
            let color = match (fog, dark) {
                (true, true) => [159, 197, 200],
                (true, false) => [85, 132, 139],
                (false, true) => [125, 169, 217],
                (false, false) => [52, 132, 209],
            };
            (
                color,
                (0.18 + 0.09 * folds) * if fog { 0.57 + 0.43 * y } else { 1. - 0.54 * y },
            )
        }
    };
    let (rgb, opacity) = if light.day == 1. {
        (rgb, opacity)
    } else {
        let r = ((x - 0.715) * 1.6).hypot(y - 0.246);
        let halo = (1. - r * 3.5).max(0.).powi(2);
        let moon = matches!(scene, Scene::Clear | Scene::Snow)
            && r < 0.033
            && ((x - 0.723) * 1.6).hypot(y - 0.239) > 0.030;
        let (night_color, night_alpha) = match scene {
            _ if moon => ([250, 253, 255], 0.80),
            Scene::Clear | Scene::Snow => {
                if dark {
                    ([114, 168, 237], 0.13 + halo * 0.34)
                } else {
                    ([78, 106, 167], 0.28 - halo * 0.17)
                }
            }
            _ => ([75, 115, 184], 0.08 + opacity * 0.93),
        };
        let horizon = (1. - (y - 0.55).abs() * 2.7).max(0.);
        let glow = if light.dawn > 0. {
            [245, 171, 105]
        } else {
            [213, 123, 144]
        };
        let a = opacity * light.day;
        let b = night_alpha * light.night;
        let c = (0.08 + 0.23 * horizon + opacity * 0.32) * (light.dawn + light.dusk);
        let total = a + b + c;
        let color = std::array::from_fn(|i| {
            ((rgb[i] as f32 * a + night_color[i] as f32 * b + glow[i] as f32 * c)
                / total.max(0.0001)) as u8
        });
        (color, total)
    };
    let coverage = smooth_fade(x, SIDEBAR_FADE)
        * smooth_fade(y, OUTER_FADE)
        * smooth_fade(1. - x, OUTER_FADE)
        * smooth_fade(1. - y, COMPOSER_FADE);
    [rgb[0], rgb[1], rgb[2], (255. * opacity * coverage) as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(scene: Scene, dark: bool, x: f32, y: f32) -> [u8; 4] {
        let day = Lighting {
            day: 1.,
            night: 0.,
            dawn: 0.,
            dusk: 0.,
            is_night: false,
        };
        lit_pixel(scene, dark, x, y, day)
    }

    #[test]
    fn night_wash_changes_every_scene_but_stays_transparent_at_the_edges() {
        let night = Lighting {
            day: 0.,
            night: 1.,
            dawn: 0.,
            dusk: 0.,
            is_night: true,
        };
        for scene in [
            Scene::Clear,
            Scene::Cloud,
            Scene::Mist,
            Scene::Rain,
            Scene::Snow,
        ] {
            for dark in [false, true] {
                assert_ne!(
                    pixel(scene, dark, 0.5, 0.5),
                    lit_pixel(scene, dark, 0.5, 0.5, night)
                );
                assert_eq!(lit_pixel(scene, dark, 0., 0.5, night)[3], 0);
            }
        }
    }

    #[test]
    fn weather_fades_to_paper_on_all_edges_without_dimming_the_center() {
        for scene in [Scene::Clear, Scene::Cloud, Scene::Mist, Scene::Rain] {
            for dark in [false, true] {
                let alpha = |x, y| pixel(scene, dark, x, y)[3];
                for t in [0., 0.25, 0.5, 0.75, 1.] {
                    assert_eq!(
                        [alpha(0., t), alpha(t, 0.), alpha(1., t), alpha(t, 1.)],
                        [0; 4]
                    );
                }
                assert!(alpha(0.5, 0.5) > 0);
            }
        }
        let rain = |x| pixel(Scene::Rain, false, x, 0.5)[3];
        assert!(rain(0.05) < rain(0.12) && rain(0.12) < rain(0.23));
        assert_eq!(rain(0.5), (255. * (0.04 + 0.13 * 0.5 * 0.5)) as u8);
    }

    #[test]
    fn software_weather_has_visible_structure_inside_the_reading_area() {
        for scene in [Scene::Clear, Scene::Cloud, Scene::Mist, Scene::Rain] {
            for dark in [false, true] {
                let alpha = (20..80).map(|x| pixel(scene, dark, x as f32 / 100., 0.5)[3]);
                assert!(
                    alpha.clone().max().unwrap() - alpha.min().unwrap() >= 8,
                    "{scene:?}"
                );
            }
        }
    }
}
