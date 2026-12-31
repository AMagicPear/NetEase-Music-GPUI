//! 歌曲列表共用的行内容、标题高亮和操作按钮。

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_kit::base::{Button, ColorTokens, Theme};
use gpui_kit::component::native_menu::NativeMenu;

use super::virtual_table::{ROW_TEXT_SIZE, TableColumn};
use super::{
    PlayingIndicator, empty_state, format_duration, like_icon_path, open_collect_window,
    quality_badge_path, show_song_menu, text_with_matches,
};
use crate::models::Song;
use crate::playback::PlaybackController;
use crate::state::library::MusicLibrary;
use crate::ui::assets::{track_cover_image, track_cover_url};
use crate::ui::events::{Navigate, NavigationBus};
use crate::ui::theme::{DOLPHIN_FAMILY, IconSize, PRESSED_ICON_ALPHA, PRESSED_OPACITY};

// 歌单与日推共用的「更多」菜单动作。
actions!(song_list, [Share, BatchOperation, AddAllToPlaylist]);

pub fn show_song_list_more_menu(position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    NativeMenu::new()
        .menu("分享…", Box::new(Share))
        .menu("批量操作", Box::new(BatchOperation))
        .menu("添加全部至播放列表", Box::new(AddAllToPlaylist))
        .show(position, window, cx);
}

pub const SECONDARY_FONT_WEIGHT: FontWeight = FontWeight::NORMAL;

pub const ACTION_BUTTON_HEIGHT: Pixels = px(36.);
pub const ACTION_BUTTON_PADDING: Pixels = px(12.);

pub const LIKE_COLUMN_WIDTH: Pixels = px(42.);
pub const DURATION_COLUMN_WIDTH: Pixels = px(66.);

/// Dolphin 里最宽的数字是 600/1000 em。
const DOLPHIN_WIDEST_DIGIT_EM: f32 = 0.6;

/// 表头与行共用列宽，至少容纳最长序号和播放按钮。
pub fn index_column_width(row_count: usize) -> Pixels {
    let digits = format!("{:02}", row_count).chars().count() as f32;
    let width = digits * DOLPHIN_WIDEST_DIGIT_EM * f32::from(ROW_TEXT_SIZE);
    // 向上取整，避免像素舍入导致数字折行。
    px(width.ceil().max(20.))
}

/// 歌单、日推和单曲搜索共用的 5 列定义。
pub fn song_table_columns(row_count: usize, album_share: f32) -> Rc<Vec<TableColumn>> {
    Rc::new(vec![
        TableColumn::new("#", Some(index_column_width(row_count))).align_right(),
        TableColumn::new("标题", None).weight(1. - album_share),
        TableColumn::new("专辑", None).weight(album_share),
        TableColumn::new("喜欢", Some(LIKE_COLUMN_WIDTH)),
        TableColumn::new("时长", Some(DURATION_COLUMN_WIDTH)),
    ])
}

/// 离开事件只清除自己，避免晚到的 A 离开事件清掉 B 的 hover。
pub fn hovered_row_after(current: Option<u64>, id: u64, hovered: bool) -> Option<u64> {
    if hovered {
        Some(id)
    } else if current == Some(id) {
        None
    } else {
        current
    }
}

/// 一首歌在列表行里要显示的内容。构造一次、行内多次复用，避免每帧重算。
pub struct SongDisplay {
    pub cover: Option<ImageSource>,
    pub title: SharedString,
    pub subtitle: std::ops::Range<usize>,
    pub album: SharedString,
    pub duration: SharedString,
}

impl SongDisplay {
    pub fn new(song: &Song) -> Self {
        let mut title = song.name.clone();
        let start = title.len();
        if let Some(subtitle) = song.tns.first().or_else(|| song.alia.first()) {
            title.push_str(&format!("（{subtitle}）"));
        }
        let end = title.len();
        Self {
            cover: Some(track_cover_url(song.al.pic_url.as_deref(), 72).into()),
            title: title.into(),
            subtitle: start..end,
            album: song
                .al
                .name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or("未知专辑")
                .to_owned()
                .into(),
            duration: format_duration(song.duration()).into(),
        }
    }
}

// 先替换 RGB 再恢复 alpha，避免播放中的红色标题污染副标题。
fn subtitle_style(colors: ColorTokens) -> HighlightStyle {
    let subtitle_color = colors.muted_foreground;
    HighlightStyle {
        color: Some(subtitle_color.alpha(1.)),
        font_weight: Some(SECONDARY_FONT_WEIGHT),
        fade_out: Some(1. - subtitle_color.a),
        ..Default::default()
    }
}

// GPUI 会混合重叠的高亮色，因此先按命中切开副标题，生成互不重叠的区间。
fn title_segments(
    title: &str,
    subtitle: &std::ops::Range<usize>,
    keyword: &str,
    colors: ColorTokens,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let subtitle_style = subtitle_style(colors);
    let hit_style = super::match_highlight();

    let mut segments: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    let mut cursor = subtitle.start;
    for range in super::keyword_ranges(title, keyword) {
        if range.end <= subtitle.start {
            segments.push((range, hit_style));
            continue;
        }
        let from = range.start.max(subtitle.start);
        let to = range.end.min(subtitle.end);
        if range.start < subtitle.start {
            segments.push((range.start..subtitle.start, hit_style));
        }
        if cursor < from {
            segments.push((cursor..from, subtitle_style));
        }
        segments.push((from..to, hit_style));
        cursor = to;
    }
    if cursor < subtitle.end {
        segments.push((cursor..subtitle.end, subtitle_style));
    }
    segments.sort_by_key(|(range, _)| range.start);
    segments
}

/// 使用同一段 StyledText，标题和副标题一起截断；颜色随当前主题计算。
/// `keyword` 非空时标出命中片段（搜索结果里传真实关键词，其余地方传空串）。
pub fn title_with_subtitle(
    display: &SongDisplay,
    keyword: &str,
    colors: ColorTokens,
) -> StyledText {
    let text = StyledText::new(display.title.clone());
    let segments = title_segments(&display.title, &display.subtitle, keyword, colors);
    if segments.is_empty() {
        text
    } else {
        text.with_highlights(segments)
    }
}

/// 阻止按下冒泡到整行，避免 GPUI 在按下期间取消行 hover、隐藏操作图标。
pub trait KeepRowHover: Sized {
    fn keep_row_hover(self) -> Self;
}

impl<E: InteractiveElement + Sized> KeepRowHover for E {
    fn keep_row_hover(self) -> Self {
        self.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }
}

/// 行 hover 时才出现的图标：序号位置的播放键、标题右侧那排操作按钮，共用这一套样式。
pub fn row_hover_icon(
    id: (&'static str, u64),
    path: &'static str,
    label: &'static str,
    size: Pixels,
    colors: ColorTokens,
) -> AnyElement {
    svg()
        .path(path)
        .size(size)
        .flex_none()
        .text_color(colors.foreground.alpha(0.6))
        .hover(|style| style.text_color(colors.foreground))
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .active(|style| style.text_color(colors.foreground.alpha(PRESSED_ICON_ALPHA)))
        .into_any_element()
}

/// 歌曲行各交互元素的静态 id 前缀，避免每行渲染时堆分配字符串。
#[derive(Clone, Copy)]
pub struct SongRowIds {
    pub play_wrap: &'static str,
    pub play_icon: &'static str,
    pub pause_wrap: &'static str,
    pub pause_icon: &'static str,
    pub download: &'static str,
    pub collect: &'static str,
    pub comment: &'static str,
    pub more: &'static str,
    pub like: &'static str,
}

/// 行 hover 时贴在标题右侧的操作图标：下载 / 收藏 / 评论 / 更多。
fn row_actions(
    ids: SongRowIds,
    song: &Song,
    colors: ColorTokens,
    on_comment: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_collect: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let song_id = song.id;
    let action_icon = |id: &'static str, path: &'static str, label: &'static str| {
        svg()
            .path(path)
            .size(IconSize::Small.pixels())
            .flex_none()
            .text_color(colors.foreground.alpha(0.6))
            .hover(|style| style.text_color(colors.foreground))
            .id((id, song_id))
            .role(Role::Button)
            .aria_label(label)
            // 这排图标只在行 hover 时挂载，按下不能冒到整行，否则按住移动就消失。
            .keep_row_hover()
            .active(|style| style.text_color(colors.foreground.alpha(PRESSED_ICON_ALPHA)))
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .ml(px(10.))
        .child(action_icon(
            ids.download,
            "icons/download_outline.svg",
            "下载",
        ))
        .child(action_icon(ids.collect, "icons/collect.svg", "收藏").on_click(on_collect))
        .child(action_icon(ids.comment, "icons/comment.svg", "评论").on_click(on_comment))
        .child(action_icon(ids.more, "icons/xpoint.svg", "更多").on_click({
            let song = song.clone();
            move |event, window, cx| show_song_menu(event.position(), song.clone(), window, cx)
        }))
        .into_any_element()
}

pub struct SongRowProps<'a> {
    pub ids: SongRowIds,
    pub index: usize,
    pub song: &'a Song,
    pub display: &'a SongDisplay,
    pub hovered: bool,
    pub keyword: &'a str,
    pub playing_indicator: &'a Entity<PlayingIndicator>,
    pub playback: &'a Entity<PlaybackController>,
    pub library: &'a Entity<MusicLibrary>,
}

/// 歌单、日推和单曲搜索共用的 5 列歌曲行渲染。
/// 只借 `&Context<V>`，因此调用方可以直接传入实体读锁里的 `&Song` 而无需克隆。
pub fn song_row_cells<V: 'static>(
    props: SongRowProps<'_>,
    on_play: impl Fn(&mut V, u64, &mut Context<V>) + 'static,
    cx: &Context<V>,
) -> Vec<AnyElement> {
    let colors = Theme::global(cx).tokens.colors;
    let SongRowProps {
        ids,
        index,
        song,
        display,
        hovered,
        keyword,
        playing_indicator,
        playback,
        library,
    } = props;
    let song_id = song.id;
    let liked = library.read(cx).is_liked(song_id);
    let playback_ref = playback.read(cx);
    let snapshot = playback_ref.snapshot();
    let is_current_song = snapshot
        .current_song
        .as_ref()
        .is_some_and(|current| current.id == song_id);
    let is_playing = snapshot.is_playing;
    let play_requested = playback_ref.is_play_requested();

    let album_present = song
        .al
        .name
        .as_deref()
        .is_some_and(|name| !name.trim().is_empty());

    let comment_song = song.clone();
    let on_comment = cx.listener(move |_, _, _, cx| {
        NavigationBus::emit(cx, Navigate::SongComments(comment_song.clone()));
    });
    let collect_song = song.clone();
    let on_collect = cx.listener(move |_, _, window, cx| {
        open_collect_window(window, vec![collect_song.clone()], cx);
    });

    let like_song = song.clone();
    let like_library = library.clone();
    let pause_playback = playback.clone();

    let index_cell = div()
        .w_full()
        .flex()
        .justify_end()
        .whitespace_nowrap()
        .font_family(DOLPHIN_FAMILY);

    let index_element = if is_current_song && play_requested && hovered {
        index_cell
            .child(
                div()
                    .id((ids.pause_wrap, song_id))
                    .keep_row_hover()
                    .on_click(move |_, _, cx| {
                        pause_playback.update(cx, |playback, cx| playback.pause(cx));
                    })
                    .child(row_hover_icon(
                        (ids.pause_icon, song_id),
                        "icons/pause.svg",
                        "暂停",
                        px(20.),
                        colors,
                    )),
            )
            .into_any_element()
    } else if hovered || (is_current_song && !play_requested) {
        index_cell
            .child(
                div()
                    .id((ids.play_wrap, song_id))
                    .keep_row_hover()
                    .on_click(cx.listener(move |this, _, _, cx| on_play(this, song_id, cx)))
                    .child(row_hover_icon(
                        (ids.play_icon, song_id),
                        "icons/play.svg",
                        "播放",
                        px(20.),
                        colors,
                    )),
            )
            .into_any_element()
    } else if is_current_song && is_playing {
        index_cell
            .child(PlayingIndicator::element(playing_indicator))
            .into_any_element()
    } else {
        index_cell
            .text_color(colors.muted_foreground)
            .child(format!("{:02}", index + 1))
            .into_any_element()
    };

    let title_cell = div()
        .flex()
        .items_center()
        .gap(px(10.))
        .min_w(px(0.))
        .child(
            div()
                .size(px(36.))
                .flex_none()
                .rounded(px(4.))
                .overflow_hidden()
                .bg(colors.muted)
                .when_some(display.cover.clone(), |cover, source| {
                    // GPUI 的 overflow_hidden 按矩形裁剪，圆角需要直接设置在图片上。
                    cover.child(
                        img(track_cover_image(source))
                            .size_full()
                            .rounded(px(4.))
                            .object_fit(ObjectFit::Cover),
                    )
                }),
        )
        .child(
            div()
                .min_w(px(0.))
                .flex_1()
                .flex()
                .items_center()
                .child(
                    div()
                        .min_w(px(0.))
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(14.))
                                .text_color(if is_current_song {
                                    colors.primary
                                } else {
                                    colors.foreground
                                })
                                .truncate()
                                .child(title_with_subtitle(display, keyword, colors)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .min_w(px(0.))
                                .when_some(song.best_quality_level(), |row, level| {
                                    row.child(img(quality_badge_path(level)).h(px(13.)).flex_none())
                                })
                                .child(
                                    div()
                                        .min_w(px(0.))
                                        .truncate()
                                        .font_weight(SECONDARY_FONT_WEIGHT)
                                        .text_color(if is_current_song {
                                            colors.primary
                                        } else {
                                            colors.muted_foreground
                                        })
                                        .child(super::artist_label(song, keyword, colors)),
                                ),
                        ),
                )
                .when(hovered, |title| {
                    title.child(row_actions(ids, song, colors, on_comment, on_collect))
                }),
        )
        .into_any_element();

    let album_cell = div()
        .truncate()
        .font_weight(SECONDARY_FONT_WEIGHT)
        .text_color(if album_present {
            colors.secondary_foreground
        } else {
            colors.foreground.alpha(0.45)
        })
        .child(text_with_matches(display.album.clone(), keyword))
        .into_any_element();

    let like_cell = svg()
        .path(like_icon_path(liked))
        .size(IconSize::Small.pixels())
        .text_color(if liked {
            colors.primary
        } else {
            colors.foreground.alpha(0.6)
        })
        .hover(move |style| {
            if liked {
                style.text_color(colors.primary.alpha(0.88))
            } else {
                style.text_color(colors.foreground)
            }
        })
        .id((ids.like, song_id))
        .aria_label(if liked { "已喜欢" } else { "未喜欢" })
        .keep_row_hover()
        .on_click(move |_, _, cx| {
            like_library.update(cx, |library, cx| library.toggle_like(like_song.clone(), cx));
        })
        .into_any_element();

    let duration_cell = div()
        .font_weight(SECONDARY_FONT_WEIGHT)
        .text_color(colors.foreground.alpha(0.45))
        .child(display.duration.clone())
        .into_any_element();

    vec![
        index_element,
        title_cell,
        album_cell,
        like_cell,
        duration_cell,
    ]
}

/// 播放量：十万以下照写，十万起折算成万，万位满四位不再带小数。
pub fn play_count_label(count: u64) -> String {
    const WAN: u64 = 10_000;
    if count < 10 * WAN {
        return count.to_string();
    }
    let wan = count / WAN;
    let tenth = count % WAN / 1_000;
    if wan >= 1_000 || tenth == 0 {
        format!("{wan}万")
    } else {
        format!("{wan}.{tenth}万")
    }
}

/// 「播放全部」：主题红实心按钮，白字白图标，无边框。
pub fn play_all_button(colors: ColorTokens, compact: bool) -> Button {
    Button::new(if compact {
        "playlist-floating-play"
    } else {
        "playlist-play-all-button"
    })
    .h(ACTION_BUTTON_HEIGHT)
    .flex_none()
    .flex()
    .items_center()
    .justify_center()
    .gap(px(4.))
    .px(ACTION_BUTTON_PADDING)
    .when(compact, |button| button.w(ACTION_BUTTON_HEIGHT).px(px(0.)))
    .rounded_lg()
    .bg(colors.primary)
    .hover(|style| style.bg(colors.primary.alpha(0.88)))
    .active(|style| style.opacity(PRESSED_OPACITY))
    .text_size(px(13.))
    .text_color(colors.primary_foreground)
    .child(
        svg()
            .path("icons/play.svg")
            .size(px(18.))
            .flex_none()
            .text_color(colors.primary_foreground),
    )
    .aria_label("播放全部")
    .when(!compact, |button| button.child("播放全部"))
}

/// 方形图标操作按钮（「更多」、紧凑下载等）。
pub fn icon_action_button(
    id: &'static str,
    path: &'static str,
    label: &'static str,
    colors: ColorTokens,
) -> Button {
    Button::new(id)
        .aria_label(label)
        .size(ACTION_BUTTON_HEIGHT)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .border_color(colors.foreground.alpha(0.06))
        .rounded_lg()
        .bg(colors.foreground.alpha(0.03))
        .hover(|style| style.bg(colors.foreground.alpha(0.08)))
        .active(|style| style.opacity(PRESSED_OPACITY))
        .child(
            svg()
                .path(path)
                .size(px(16.))
                .flex_none()
                .text_color(colors.secondary_foreground),
        )
}

/// 带文字的「下载」操作按钮。
pub fn download_action_button(id: &'static str, colors: ColorTokens) -> Button {
    Button::new(id)
        .h(ACTION_BUTTON_HEIGHT)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .px(ACTION_BUTTON_PADDING)
        .border_1()
        .border_color(colors.foreground.alpha(0.06))
        .rounded_lg()
        .bg(colors.foreground.alpha(0.03))
        .hover(|style| style.bg(colors.foreground.alpha(0.08)))
        .active(|style| style.opacity(PRESSED_OPACITY))
        .text_size(px(13.))
        .text_color(colors.secondary_foreground)
        .child(
            svg()
                .path("icons/download.svg")
                .size(px(18.))
                .flex_none()
                .text_color(colors.secondary_foreground),
        )
        .child("下载")
}

/// 空状态在列表区水平居中，顶部对齐（不另加边距）。
pub fn centered_empty(image: &'static str, tip: &str, colors: ColorTokens) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .justify_center()
        .child(empty_state(image, tip, colors))
}

#[cfg(test)]
mod tests {
    use gpui::{Hsla, rgb};
    use gpui_kit::base::ColorTokens;

    use super::{SongDisplay, title_segments};
    use crate::models::Song;
    use crate::ui::theme::link_blue;

    #[test]
    fn title_segments_split_the_subtitle_around_hits() {
        let mut colors = ColorTokens::default();
        colors.foreground = rgb(0x283248).into();
        colors.muted_foreground = Hsla {
            a: 0.6,
            ..Default::default()
        };
        let display = SongDisplay::new(&song_with_subtitle("稻香", "daoxiang"));
        let subtitle = display.subtitle.clone();
        assert_eq!(&display.title, "稻香（daoxiang）");
        assert_eq!(subtitle, 6..20);
        let shape = |keyword: &str| {
            title_segments(&display.title, &subtitle, keyword, colors)
                .into_iter()
                .map(|(range, style)| (range, style.color == Some(link_blue())))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shape("xiang"),
            vec![(6..12, false), (12..17, true), (17..20, false)]
        );
        assert_eq!(shape("稻"), vec![(0..3, true), (6..20, false)]);
        assert_eq!(shape(""), vec![(6..20, false)]);
        assert_eq!(
            shape("香（"),
            vec![(3..6, true), (6..9, true), (9..20, false)]
        );
        for keyword in ["xiang", "稻", "", "g", "稻香", "dao", "a", "香", "（", "）"] {
            let segments = shape(keyword);
            for pair in segments.windows(2) {
                assert!(
                    pair[0].0.end <= pair[1].0.start,
                    "区间重叠或乱序: {pair:?}（keyword={keyword:?}）"
                );
            }
            for (range, _) in &segments {
                assert!(display.title.is_char_boundary(range.start), "{keyword:?}");
                assert!(display.title.is_char_boundary(range.end), "{keyword:?}");
            }
        }
    }

    fn song_with_subtitle(name: &str, tns: &str) -> Song {
        serde_json::from_value(serde_json::json!({
            "id": 1,
            "name": name,
            "ar": [{"id": 1, "name": "周杰伦"}],
            "al": {"id": 1, "name": "叶惠美"},
            "dt": 0,
            "tns": [tns],
        }))
        .unwrap()
    }
}
