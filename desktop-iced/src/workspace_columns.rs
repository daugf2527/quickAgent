//! Layout widths are temporary; a window resize never rewrites the saved panel widths.

pub(crate) const DOCK_WIDTH: f32 = 48.0;
pub(crate) const SPLITTER_WIDTH: f32 = 10.0;
pub(crate) const COLLAPSED_WIDTH: f32 = 40.0;
pub(crate) const MIN_SIDEBAR_WIDTH: f32 = 180.0;
pub(crate) const MIN_INSPECTOR_WIDTH: f32 = 260.0;
pub(crate) const MIN_COMPANION_WIDTH: f32 = 320.0;
pub(crate) const MIN_CENTER_LAYOUT: f32 = 384.0;

const CENTER_SLIVER: f32 = 12.0;
const PANEL_SLIVER: f32 = 48.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct WorkspaceColumns {
    pub left: f32,
    pub center: f32,
    pub right: f32,
}

impl WorkspaceColumns {
    /// Left/right requests are present only for resizable, visible panels. The
    /// last dragged panel can borrow space from the other without overwriting it.
    pub fn fit(
        window: f32,
        fixed_left: f32,
        left: Option<f32>,
        right: Option<f32>,
        prefer_left: bool,
    ) -> Self {
        let splitters = usize::from(left.is_some()) + usize::from(right.is_some());
        let room = (window - DOCK_WIDTH - splitters as f32 * SPLITTER_WIDTH).max(0.0);
        let fixed_left = fixed_left.min(room);
        let available = room - fixed_left;
        let panel_budget = (available - CENTER_SLIVER).max(0.0);
        let fit_pair = |first: Option<f32>, second: Option<f32>| {
            let reserved = second
                .map_or(0.0, |w| w.min(PANEL_SLIVER))
                .min(panel_budget * 0.5);
            let first = first.unwrap_or_default().min(panel_budget - reserved);
            let second = second.unwrap_or_default().min(panel_budget - first);
            (first, second)
        };
        let (left, right) = if prefer_left {
            fit_pair(left, right)
        } else {
            let (right, left) = fit_pair(right, left);
            (left, right)
        };
        Self {
            left: left + fixed_left,
            center: (available - left - right).max(0.0),
            right,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn either_side_can_expand_across_the_window_and_leave_recoverable_handles() {
        let right = WorkspaceColumns::fit(1450.0, 0.0, Some(248.0), Some(1500.0), false);
        assert_eq!(
            right,
            WorkspaceColumns {
                left: 48.0,
                center: 12.0,
                right: 1322.0
            }
        );
        let left = WorkspaceColumns::fit(1450.0, 0.0, Some(1500.0), Some(430.0), true);
        assert_eq!(
            left,
            WorkspaceColumns {
                left: 1322.0,
                center: 12.0,
                right: 48.0
            }
        );
    }

    #[test]
    fn window_resize_only_limits_rendered_widths_until_there_is_room_again() {
        let fit = |w| WorkspaceColumns::fit(w, 0.0, Some(248.0), Some(940.0), false);
        assert_eq!(
            fit(1450.0),
            WorkspaceColumns {
                left: 248.0,
                center: 194.0,
                right: 940.0
            }
        );
        assert_eq!(
            fit(900.0),
            WorkspaceColumns {
                left: 48.0,
                center: 12.0,
                right: 772.0
            }
        );
        assert_eq!(
            fit(1600.0),
            WorkspaceColumns {
                left: 248.0,
                center: 344.0,
                right: 940.0
            }
        );
    }

    #[test]
    fn collapsed_and_hidden_sidebars_only_reserve_space_for_visible_controls() {
        let collapse = WorkspaceColumns::fit(900.0, COLLAPSED_WIDTH, None, Some(840.0), false);
        assert_eq!(
            collapse,
            WorkspaceColumns {
                left: 40.0,
                center: 12.0,
                right: 790.0
            }
        );
        assert_eq!(
            WorkspaceColumns::fit(900.0, 0.0, Some(248.0), None, false).center,
            594.0
        );
    }
}
