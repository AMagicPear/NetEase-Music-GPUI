use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{prelude::FluentBuilder, *};

use super::vinyl_stage::{Tonearm, vinyl_stage};
use crate::playback::{PlaybackController, PlaybackEvent};
use crate::ui::assets::{track_cover_image, track_cover_url};

const LARGE_COVER_RATIO: f32 = 0.63;

/// 大小唱片共用时钟；暂停后保留角度，恢复播放时继续转。
#[derive(Clone, Copy, Default)]
pub(in crate::ui) struct RotationClock {
    elapsed: Duration,
    started: Option<Instant>,
}

impl RotationClock {
    fn sync(&mut self, playing: bool, now: Instant) {
        if playing {
            self.started.get_or_insert(now);
        } else if let Some(started) = self.started.take() {
            self.elapsed += now.duration_since(started);
        }
    }

    fn angle(self, now: Instant) -> f32 {
        let elapsed = self.elapsed
            + self
                .started
                .map_or(Duration::ZERO, |started| now.duration_since(started));
        (elapsed.as_secs_f64() % 40.) as f32 / 40. * std::f32::consts::TAU
    }
}

/// 唱片播放状态、时钟与可选唱臂。
///
/// - 播放页的大唱片与摘要唱片通过 [`Vinyl::element`] 直接内嵌在页面树里（独立缓存视图），
///   自然落在页头和悬浮按钮下方，同时 `gpui-fast` 只局部重绘唱片区域。
/// - 播放栏的迷你唱片仍用 [`Vinyl::placeholder`] + [`Vinyl::overlay`] 挂在窗口根部，
///   因为播放栏包含 `deferred(progress_bar)`，暂不走内嵌局部拼接。
pub(in crate::ui) struct Vinyl {
    clock: Rc<Cell<RotationClock>>,
    disc_path: &'static str,
    cover_url: Option<String>,
    cover: Option<SharedString>,
    playing: bool,
    revision: u64,
    tonearm: Option<Tonearm>,
    tonearm_reset: Cell<bool>,
    placement: Rc<Cell<Option<Placement>>>,
    _playback_subscription: Subscription,
}

#[derive(Clone, Copy)]
struct Placement {
    bounds: Bounds<Pixels>,
    mask: ContentMask<Pixels>,
    opacity: f32,
}

impl Vinyl {
    pub(in crate::ui) fn new(
        playback: Entity<PlaybackController>,
        clock: Rc<Cell<RotationClock>>,
        disc_path: &'static str,
        cx: &mut Context<Self>,
    ) -> Self {
        // 黑胶只关心播放态和封面（及带唱臂时的 revision）：换歌、播放/暂停都在 SnapshotChanged 里，
        // 100ms 的位置推进不打到这，旋转由时钟自己驱动。
        let subscription = cx.subscribe(&playback, |this, playback, event, cx| {
            if matches!(event, PlaybackEvent::SnapshotChanged) && this.sync(playback.read(cx)) {
                cx.notify();
            }
        });
        let mut this = Self {
            clock,
            disc_path,
            cover_url: None,
            cover: None,
            playing: false,
            revision: 0,
            tonearm: None,
            tonearm_reset: Cell::new(false),
            placement: Rc::default(),
            _playback_subscription: subscription,
        };
        this.sync(playback.read(cx));
        this
    }

    pub(in crate::ui) fn with_tonearm(mut self) -> Self {
        self.tonearm = Some(Tonearm::default());
        self
    }

    pub(in crate::ui) fn reset_tonearm(&self) {
        self.tonearm_reset.set(true);
    }

    pub(in crate::ui) fn element(entity: &Entity<Self>, side: f32) -> impl IntoElement {
        entity
            .clone()
            .cached(StyleRefinement::default().size(px(side)).flex_none())
    }

    pub(in crate::ui) fn clear(&self) {
        self.placement.set(None);
    }

    /// 播放栏占位；动画绘制层挂在缓存页面旁边。
    pub(in crate::ui) fn placeholder(&self, side: f32, opacity: f32) -> Div {
        let placement = self.placement.clone();
        div()
            .size(px(side))
            .flex_none()
            .child(div().size_full())
            // 位置依赖每帧 prepaint，不能复用滚动图层中缓存的旧坐标。
            .on_children_prepainted(move |bounds, window, _| {
                placement.set(Some(Placement {
                    bounds: bounds[0],
                    mask: window.content_mask(),
                    opacity,
                }));
            })
    }

    fn sync(&mut self, playback: &PlaybackController) -> bool {
        let snapshot = playback.snapshot();
        let playing_changed = self.playing != snapshot.is_playing;
        self.playing = snapshot.is_playing;
        let revision_changed = self.revision != snapshot.revision;
        self.revision = snapshot.revision;
        let mut clock = self.clock.get();
        clock.sync(self.playing, Instant::now());
        self.clock.set(clock);
        let cover_url = snapshot.current_song.as_ref().map(|song| {
            track_cover_url(
                song.al.pic_url.as_deref(),
                if self.disc_path == "images/disc.png" {
                    480
                } else {
                    80
                },
            )
        });
        let cover_changed = self.cover_url != cover_url;
        if cover_changed {
            self.cover_url = cover_url.clone();
            self.cover = cover_url.map(Into::into);
        }
        playing_changed || cover_changed || (self.tonearm.is_some() && revision_changed)
    }

    /// 直接挂到窗口根部，避免播放栏内的独立 Entity 绘制缓存复用旧的占位坐标。
    pub(in crate::ui) fn overlay(&self) -> AnyElement {
        let placement = self.placement.clone();
        let clock = self.clock.clone();
        let disc_path = self.disc_path;
        let cover = self.cover.clone();
        let playing = self.playing;
        canvas(
            move |_, window, cx| {
                let placement = placement.get()?;
                if placement.opacity <= 0. || !placement.bounds.intersects(&placement.mask.bounds) {
                    return None;
                }
                let side = placement.bounds.size.width;
                let angle = clock.get().angle(Instant::now());
                let disc = build_disc(disc_path, cover.clone(), side, angle);
                let mut element = div()
                    .size(side)
                    .opacity(placement.opacity)
                    .child(disc)
                    .into_any_element();
                window.with_content_mask(Some(placement.mask), |window| {
                    element.layout_as_root(size(side.into(), side.into()), window, cx);
                    element.prepaint_at(placement.bounds.origin, window, cx);
                });
                Some((element, placement.mask, playing && !cx.reduce_motion()))
            },
            |_, frame, window, cx| {
                if let Some((mut element, mask, animate)) = frame {
                    window.with_content_mask(Some(mask), |window| element.paint(window, cx));
                    if animate && window.is_visible() {
                        window.request_animation_frame();
                    }
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full()
        .into_any_element()
    }
}

impl Render for Vinyl {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock = self.clock.clone();
        let disc_path = self.disc_path;
        let cover = self.cover.clone();
        let playing = self.playing;
        let arm_angle = self.tonearm.as_mut().map(|tonearm| {
            if self.tonearm_reset.replace(false) {
                *tonearm = Tonearm::default();
            }
            tonearm.angle(playing, self.revision, window, cx)
        });
        canvas(
            move |bounds, window, cx| {
                if !bounds.intersects(&window.content_mask().bounds) {
                    return None;
                }
                let side = bounds.size.width;
                let angle = clock.get().angle(Instant::now());
                let disc = build_disc(disc_path, cover.clone(), side, angle);
                let mut element = match arm_angle {
                    Some(arm_angle) => {
                        vinyl_stage(f32::from(side), Some(disc), arm_angle).into_any_element()
                    }
                    None => disc.into_any_element(),
                };
                element.layout_as_root(size(side.into(), side.into()), window, cx);
                element.prepaint_at(bounds.origin, window, cx);
                Some((element, playing && !cx.reduce_motion()))
            },
            |_, frame, window, cx| {
                if let Some((mut element, animate)) = frame {
                    element.paint(window, cx);
                    if animate && window.is_visible() {
                        window.request_animation_frame();
                    }
                }
            },
        )
        .size_full()
    }
}

fn build_disc(
    disc_path: &'static str,
    cover: Option<SharedString>,
    side: Pixels,
    angle: f32,
) -> Div {
    let cover_ratio = if disc_path == "images/disc.png" {
        LARGE_COVER_RATIO
    } else {
        2. / 3.
    };
    div()
        .size(side)
        .relative()
        .child(
            img(disc_path)
                .size_full()
                .with_transformation(Transformation::rotate(radians(angle))),
        )
        .when_some(cover, |disc, cover| {
            disc.child(
                img(track_cover_image(cover))
                    .absolute()
                    .left(relative((1. - cover_ratio) / 2.))
                    .top(relative((1. - cover_ratio) / 2.))
                    .size(relative(cover_ratio))
                    .rounded_full()
                    .object_fit(ObjectFit::Cover)
                    .with_transformation(Transformation::rotate(radians(angle))),
            )
        })
}
