//! 歌单页头：元数据、标签、操作按钮、悬浮页头与歌单内搜索胶囊。

use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_kit::base::input::Input;
use gpui_kit::base::{ColorTokens, Theme, Transition, transition};
use gpui_kit::component::Sizable;
use gpui_kit::component::avatar::Avatar;

use super::PlaylistPage;
use crate::models::Playlist;
use crate::ui::assets::thumbnail_url;
use crate::ui::components::{
    SECONDARY_FONT_WEIGHT, download_action_button, icon_action_button, play_all_button,
    play_count_label, search_clear_button, show_song_list_more_menu,
};
use crate::ui::cover_color::Backdrop;
use crate::ui::theme::DOLPHIN_FAMILY;

/// 搜索框收起时的宽度。
const SEARCH_COLLAPSED_WIDTH: Pixels = px(72.);
/// 搜索框展开后的宽度，和官方「歌单内搜索」一致。
const SEARCH_EXPANDED_WIDTH: Pixels = px(200.);
const SEARCH_BOX_HEIGHT: Pixels = px(30.);
/// 收起 / 展开的时长。
pub(super) const SEARCH_EXPAND_DURATION: Duration = Duration::from_millis(220);
/// 边框变色比宽度快一档。
pub(super) const SEARCH_BORDER_DURATION: Duration = Duration::from_millis(150);

/// 标签胶囊：跟在作者后面横向排开，一行放不下时整体被裁掉，不挤走创建时间。
fn tag_row(tags: &[String], colors: ColorTokens) -> AnyElement {
    div()
        .ml(px(12.))
        .flex()
        .items_center()
        .gap(px(4.))
        .min_w(px(0.))
        .overflow_hidden()
        .whitespace_nowrap()
        .children(tags.iter().map(|tag| {
            div()
                .flex_none()
                .h(px(18.))
                .px(px(6.))
                .flex()
                .items_center()
                .rounded(px(9.))
                .bg(colors.muted)
                .text_size(px(11.))
                .text_color(colors.secondary_foreground)
                .child(tag.clone())
        }))
        .into_any_element()
}

impl PlaylistPage {
    /// 评论列表的首个条目：歌单元数据、页签行，外加吸顶编辑框的等高占位。
    pub(super) fn render_comments_header(&self, _: &mut Window, cx: &Context<Self>) -> AnyElement {
        let colors = Theme::global(cx).tokens.colors;
        div()
            .w_full()
            .px(px(40.))
            .pt(px(18.))
            .child(self.playlist_metadata(colors, cx))
            .child(self.header_controls_row(None))
            .child(self.comments.placeholder())
            .into_any_element()
    }

    pub(super) fn action_buttons(&self, compact: bool, cx: &Context<Self>) -> Div {
        let colors = Theme::global(cx).tokens.colors;
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                play_all_button(colors, compact).on_click(cx.listener(|this, _, _, cx| {
                    let detail = this.detail.read(cx);
                    let Some(playlist_id) = detail.playlist.as_ref().map(|playlist| playlist.id)
                    else {
                        return;
                    };
                    let songs = this
                        .display_order
                        .iter()
                        .map(|&index| detail.songs()[index].clone())
                        .collect();
                    this.playback.update(cx, |playback, cx| {
                        playback.play_list_from_start(playlist_id, songs, cx);
                    });
                })),
            )
            .child(if compact {
                icon_action_button(
                    "playlist-floating-download",
                    "icons/download.svg",
                    "下载",
                    colors,
                )
            } else {
                download_action_button("playlist-download-button", colors)
            })
            .child(
                icon_action_button(
                    if compact {
                        "playlist-floating-more"
                    } else {
                        "playlist-more-button"
                    },
                    "icons/xpoint.svg",
                    "更多",
                    colors,
                )
                .on_click(|event, window, cx| {
                    show_song_list_more_menu(event.position(), window, cx);
                }),
            )
    }

    /// 在滚动容器外预绘制，透明度和位移共用进度；渐隐结束后才移除。
    /// 调用方通过 `read(cx)` 传入自身句柄，避免在 `render()` 里对子 Entity `.update()`。
    pub fn floating_header(&self, view: Entity<Self>, backdrop: Backdrop) -> AnyElement {
        let hidden = self.table_header_hidden.clone();
        canvas(
            move |bounds, window, cx| {
                let progress = transition(
                    "playlist-floating-header-presence",
                    if hidden.get() { 1. } else { 0. },
                    Transition::new(Duration::from_millis(600)).ease(ease_out_quint()),
                    window,
                    cx,
                );
                if progress <= 0. {
                    return None;
                }
                let mut header = view.update(cx, |this, cx| {
                    let colors = Theme::global(cx).tokens.colors;
                    div()
                        .id("playlist-floating-header")
                        .w_full()
                        .h(px(110.))
                        .px(px(40.))
                        .py(px(14.))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .bg(colors.background)
                        .relative()
                        .opacity(progress)
                        .occlude()
                        .child(
                            canvas(move |bounds, _, _| bounds, {
                                let backdrop = backdrop.clone();
                                move |bounds, _, window, _| backdrop.paint(bounds, window)
                            })
                            .absolute()
                            .inset_0(),
                        )
                        .child(this.playlist_title(cx).line_clamp(1))
                        .child(this.action_buttons(true, cx))
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(px(40.))
                                .right(px(40.))
                                .h(px(1.))
                                .bg(colors.border),
                        )
                        .into_any_element()
                });
                header.layout_as_root(
                    size(
                        AvailableSpace::Definite(bounds.size.width),
                        AvailableSpace::Definite(px(110.)),
                    ),
                    window,
                    cx,
                );
                header.prepaint_at(
                    bounds.origin + point(px(0.), px(12. * (1. - progress))),
                    window,
                    cx,
                );
                Some(header)
            },
            |_, header, window, cx| {
                if let Some(mut header) = header {
                    header.paint(window, cx);
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    pub(super) fn playlist_title(&self, cx: &App) -> Div {
        div()
            .text_size(px(24.))
            .line_clamp(2)
            .font_weight(FontWeight::BOLD)
            .text_color(Theme::global(cx).tokens.colors.foreground)
            .child(if self.is_favorite_view {
                "我喜欢的音乐".into()
            } else {
                self.detail
                    .read(cx)
                    .playlist
                    .as_ref()
                    .map(|playlist| playlist.name.clone())
                    .unwrap_or_else(|| "歌单".into())
            })
    }

    /// 元数据下面那排控件：标签在左，`search` 在右。
    pub(super) fn header_controls_row(&self, search: Option<AnyElement>) -> Div {
        div()
            .mt(px(28.))
            .min_h(SEARCH_BOX_HEIGHT)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .child(self.tabs.clone())
            .children(search)
    }

    pub(super) fn playlist_metadata(&self, colors: ColorTokens, cx: &Context<Self>) -> Div {
        let detail = self.detail.read(cx);
        let playlist = detail.playlist.as_ref();
        let cover_url = self.cover_url(cx);
        let play_count = playlist.map(|playlist| playlist.play_count);
        let created_date = playlist
            .and_then(|playlist| playlist.create_time)
            .and_then(|create_time| {
                time::OffsetDateTime::from_unix_timestamp(create_time / 1000).ok()
            })
            .map(|date| {
                format!(
                    "{}-{:02}-{:02}创建",
                    date.year(),
                    u8::from(date.month()),
                    date.day()
                )
            });
        let description = playlist.and_then(Playlist::description).map(str::to_owned);
        let tags = playlist.map(Playlist::tags).unwrap_or_default();
        let cover = div()
            .size(px(170.))
            .flex_none()
            .relative()
            .when_some(cover_url, |cover, url| {
                cover
                    .child(
                        img(url)
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .rounded(px(8.)),
                    )
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(8.))
                            .bg(linear_gradient(
                                180.,
                                linear_color_stop(black().alpha(0.2), 0.),
                                linear_color_stop(black().alpha(0.), 0.35),
                            )),
                    )
            })
            .when_some(play_count, |cover, count| {
                cover.child(
                    div()
                        .absolute()
                        .top_1()
                        .right_2()
                        .flex()
                        .items_center()
                        .text_color(white())
                        .text_size(px(15.))
                        .font_family(DOLPHIN_FAMILY)
                        .child(
                            svg()
                                .path("icons/headphone.svg")
                                .size(px(15.))
                                .text_color(white()),
                        )
                        .child(play_count_label(count)),
                )
            });
        let author = div()
            .flex()
            .min_w(px(0.))
            .items_center()
            .when_some(playlist, |author, playlist| {
                author
                    .child(
                        Avatar::new()
                            .with_size(px(26.))
                            .flex_none()
                            .src(thumbnail_url(&playlist.creator.avatar_url, 52)),
                    )
                    .child(
                        div()
                            .ml(px(6.))
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(colors.secondary_foreground)
                            .child(playlist.creator.nickname.clone()),
                    )
            })
            .when(!tags.is_empty(), |author| {
                author.child(tag_row(tags, colors))
            })
            .when_some(created_date, |row, date| {
                row.child(
                    div()
                        .ml(px(12.))
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(colors.muted_foreground)
                        .font_weight(FontWeight::LIGHT)
                        .child(date),
                )
            });
        div().flex().gap_6().child(cover).child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.))
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(0.))
                        .gap(px(6.))
                        .child(self.playlist_title(cx))
                        .when_some(description, |column, text| {
                            column.child(
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(SECONDARY_FONT_WEIGHT)
                                    .text_color(colors.muted_foreground)
                                    .child(text),
                            )
                        })
                        .child(author),
                )
                .child(self.action_buttons(false, cx)),
        )
    }

    /// 歌单内搜索框：白底胶囊，左边放大镜、右边输入区。
    pub(super) fn search_box(
        &self,
        progress: f32,
        has_value: bool,
        border: Hsla,
        colors: ColorTokens,
        cx: &Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        div()
            .id("playlist-search-box")
            .occlude()
            .h(SEARCH_BOX_HEIGHT)
            .w(
                SEARCH_COLLAPSED_WIDTH
                    + (SEARCH_EXPANDED_WIDTH - SEARCH_COLLAPSED_WIDTH) * progress,
            )
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .bg(white())
            .border_1()
            .border_color(border)
            .rounded_full()
            .overflow_hidden()
            .hover(|style| style.border_color(white()))
            .on_mouse_down_out({
                let focus = self.search_input.focus_handle(cx);
                move |_, window, cx| {
                    if focus.is_focused(window) {
                        window.blur(cx);
                    }
                }
            })
            .on_click(move |_, window, cx| {
                view.update(cx, |this, cx| {
                    window.focus(&this.search_input.focus_handle(cx), cx);
                });
            })
            .child(
                svg()
                    .path("icons/search.svg")
                    .size(px(16.))
                    .flex_none()
                    .text_color(colors.muted_foreground)
                    .hover(|style| style.text_color(colors.foreground)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .text_size(px(13.))
                    .text_color(colors.foreground)
                    .child(Input::new(&self.search_input)),
            )
            .when(has_value, |box_| {
                box_.child(search_clear_button(
                    self.search_input.clone(),
                    "playlist-search-clear",
                    colors,
                ))
            })
            .into_any_element()
    }
}
