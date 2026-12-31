use std::time::Instant;

use gpui::*;
use gpui_kit::base::Theme;

const WIDTH: Pixels = px(12.);
const HEIGHT: Pixels = px(15.);

/// 正在播放的跳动三竖条动画。作为独立缓存视图直接内嵌在歌曲行里：
/// - 跟随正常绘制顺序，自然落在悬浮页头、滚动条和各种浮层下方；
/// - `request_animation_frame` 只标记自己为脏，外层缓存页面只需局部重绘这 12×15 区域。
pub struct PlayingIndicator {
    started_at: Instant,
}

impl Default for PlayingIndicator {
    fn default() -> Self {
        Self {
            started_at: Instant::now(),
        }
    }
}

impl PlayingIndicator {
    pub fn element(entity: &Entity<Self>) -> impl IntoElement {
        entity
            .clone()
            .cached(StyleRefinement::default().w(WIDTH).h(HEIGHT))
    }
}

impl Render for PlayingIndicator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color = Theme::global(cx).tokens.colors.primary;
        let started_at = self.started_at;
        canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                if !bounds.intersects(&window.content_mask().bounds) {
                    return;
                }
                let reduce_motion = cx.reduce_motion();
                let progress = if reduce_motion {
                    0.
                } else {
                    started_at.elapsed().as_secs_f32() / 2.
                };
                for bar in indicator_bars(bounds, progress) {
                    window.paint_quad(fill(bar, color));
                }
                if !reduce_motion {
                    window.request_animation_frame();
                }
            },
        )
        .w(WIDTH)
        .h(HEIGHT)
    }
}

fn indicator_bars(bounds: Bounds<Pixels>, progress: f32) -> [Bounds<Pixels>; 3] {
    [0, 1, 2].map(|index| {
        let phase = index as f32 * 0.33;
        let height = px(2. + ((progress + phase) * std::f32::consts::TAU).sin().abs() * 13.);
        Bounds::new(
            point(
                bounds.left() + px(index as f32 * 5.),
                bounds.bottom() - height,
            ),
            size(px(2.), height),
        )
    })
}
