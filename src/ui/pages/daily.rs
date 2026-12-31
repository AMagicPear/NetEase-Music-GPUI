//! 每日推荐页：日期标题 + 「播放全部」+ 虚拟歌曲表。
//!
//! 与歌单页的区别只在数据来源和页头：这里没有详情、评论和收藏者，
//! 直接复用共享的 `VirtualTable` 和 `song_row_cells`。

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_kit::base::{Button, ColorTokens, Theme};

use crate::playback::{PlaybackController, PlaybackEvent};
use crate::state::{daily::DailySongsStore, library::MusicLibrary, resource::DataState};
use crate::ui::components::{
    PlayingIndicator, SongDisplay, SongRowIds, SongRowProps, TableColumn, VirtualTable,
    centered_empty, download_action_button, hovered_row_after, icon_action_button, play_all_button,
    show_song_list_more_menu, song_row_cells, song_table_columns, spinner,
};
use crate::ui::theme::DOLPHIN_FAMILY;

const DAILY_ROW_IDS: SongRowIds = SongRowIds {
    play_wrap: "daily-select-song",
    play_icon: "daily-song-play",
    pause_wrap: "daily-pause-song",
    pause_icon: "daily-song-pause",
    download: "daily-song-download",
    collect: "daily-song-collect",
    comment: "daily-song-comment",
    more: "daily-song-more",
    like: "daily-song-like",
};

/// 日推不是歌单，没有可用的歌单 ID；队列来源用 0，与搜索页一致。
const DAILY_SOURCE: u64 = 0;

pub struct DailySongsPage {
    store: Entity<DailySongsStore>,
    _store_subscription: Subscription,
    library: Entity<MusicLibrary>,
    _library_subscription: Subscription,
    playback: Entity<PlaybackController>,
    _playback_subscription: Subscription,
    playing_indicator: PlayingIndicator,
    columns: Rc<Vec<TableColumn>>,
    song_display: Vec<SongDisplay>,
    hovered_row: Option<u64>,
}

impl DailySongsPage {
    pub fn new(
        store: Entity<DailySongsStore>,
        library: Entity<MusicLibrary>,
        playback: Entity<PlaybackController>,
        playing_indicator: PlayingIndicator,
        cx: &mut Context<Self>,
    ) -> Self {
        let store_subscription = cx.observe(&store, |this, store, cx| {
            let songs = store.read(cx).songs();
            this.song_display = songs.iter().map(SongDisplay::new).collect();
            // 序号列宽跟着行数走，数据换了要重新算列定义。
            this.columns = song_table_columns(songs.len(), 0.35);
            cx.notify();
        });
        // 喜欢状态、当前播放歌曲都在行渲染时现读；这里只负责触发重绘。
        let library_subscription = cx.observe(&library, |_, _, cx| cx.notify());
        let playback_subscription = cx.subscribe(&playback, |_, _, event, cx| {
            if matches!(event, PlaybackEvent::SnapshotChanged) {
                cx.notify();
            }
        });
        let (row_count, song_display) = {
            let songs = store.read(cx).songs();
            (songs.len(), songs.iter().map(SongDisplay::new).collect())
        };
        Self {
            store,
            _store_subscription: store_subscription,
            library,
            _library_subscription: library_subscription,
            playback,
            _playback_subscription: playback_subscription,
            playing_indicator,
            columns: song_table_columns(row_count, 0.35),
            song_display,
            hovered_row: None,
        }
    }

    /// 切回本页时静默刷新一次：日推按天更新，切回来该是当天的。
    pub fn revalidate(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.revalidate(cx));
    }

    fn play_from(&mut self, song_id: u64, cx: &mut Context<Self>) {
        let songs = self.store.read(cx).songs().to_vec();
        self.playback.update(cx, |playback, cx| {
            playback.play_list(DAILY_SOURCE, songs, song_id, cx);
        });
    }

    fn set_hovered_row(&mut self, id: u64, hovered: bool, cx: &mut Context<Self>) {
        let next = hovered_row_after(self.hovered_row, id, hovered);
        if next != self.hovered_row {
            self.hovered_row = next;
            cx.notify();
        }
    }

    fn header(&self, colors: ColorTokens, cx: &mut Context<Self>) -> AnyElement {
        let count = self.store.read(cx).songs().len();
        let today =
            time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(5.))
                            .font_family(DOLPHIN_FAMILY)
                            .text_color(colors.foreground)
                            .child(div().text_size(px(40.)).child(today.day().to_string()))
                            .child(
                                div()
                                    .mb(px(5.))
                                    .flex()
                                    .items_end()
                                    .gap(px(4.))
                                    .text_size(px(20.))
                                    .child("/")
                                    .child(u8::from(today.month()).to_string()),
                            ),
                    )
                    .child(
                        div()
                            .mb(px(4.))
                            .text_size(px(22.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(colors.foreground)
                            .child("每日推荐"),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(colors.muted_foreground)
                    .child("根据你的音乐口味生成，每天6:00更新"),
            )
            .when(count > 0, |row| {
                row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(play_all_button(colors, false).on_click(cx.listener(
                            |this, _, _, cx| {
                                let songs = this.store.read(cx).songs().to_vec();
                                this.playback.update(cx, |playback, cx| {
                                    playback.play_list_from_start(DAILY_SOURCE, songs, cx);
                                });
                            },
                        )))
                        .child(download_action_button("daily-download-button", colors))
                        .child(
                            icon_action_button(
                                "daily-more-button",
                                "icons/xpoint.svg",
                                "更多",
                                colors,
                            )
                            .on_click(|event, window, cx| {
                                show_song_list_more_menu(event.position(), window, cx);
                            }),
                        ),
                )
            })
            .into_any_element()
    }

    fn body(&mut self, colors: ColorTokens, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        // 游客没有日推：给登录提示，而不是「暂无推荐」。
        if store.needs_login() {
            return centered_empty(
                "images/empty/cm_empty_wuzuopin.png",
                "登录后为你生成每日推荐",
                colors,
            )
            .into_any_element();
        }
        // 还没有过数据：按状态给提示。有数据就直接往下走——旧内容继续显示，
        // 新的到了自然替换。
        match store.state() {
            DataState::Idle | DataState::Loading => {
                return div()
                    .w_full()
                    .py(px(36.))
                    .flex()
                    .justify_center()
                    .child(spinner("daily-loading", 20., colors.muted_foreground))
                    .into_any_element();
            }
            DataState::Failed => {
                return div()
                    .w_full()
                    .py(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .text_size(px(14.))
                    .text_color(colors.muted_foreground)
                    .child("每日推荐加载失败，请重试")
                    .child(Button::new("daily-retry").child("重试").on_click({
                        let entity = cx.entity();
                        move |_, _, cx| {
                            entity.update(cx, |this, cx| {
                                this.store.update(cx, |store, cx| store.reload(cx));
                            });
                        }
                    }))
                    .into_any_element();
            }
            DataState::Ready(songs) => {
                if songs.is_empty() {
                    return centered_empty(
                        "images/empty/cm_empty_wuzuopin.png",
                        "暂无每日推荐",
                        colors,
                    )
                    .into_any_element();
                }
            }
        }
        self.song_table(cx)
    }

    fn song_table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let songs = self.store.read(cx).songs().len();
        VirtualTable::new(
            cx.entity(),
            "daily-songs",
            self.columns.clone(),
            songs,
            |this, index, _, cx| this.song_cells(index, cx),
            |this, index, cx| this.store.read(cx).songs()[index].id,
            cx,
        )
        .on_row_hover(|this, id, hovered, cx| this.set_hovered_row(id, hovered, cx))
        .on_row_double_click(|this, key, cx| this.play_from(key, cx))
        .on_row_aux_click(|this, key, position, window, cx| {
            let Some(song) = this
                .store
                .read(cx)
                .songs()
                .iter()
                .find(|song| song.id == key)
                .cloned()
            else {
                return;
            };
            crate::ui::components::show_song_menu(position, song, window, cx)
        })
        .into_any_element()
    }

    fn song_cells(&self, index: usize, cx: &Context<Self>) -> Vec<AnyElement> {
        let store = self.store.read(cx);
        let song = &store.songs()[index];
        let display = &self.song_display[index];
        let hovered = self.hovered_row == Some(song.id);
        song_row_cells(
            SongRowProps {
                ids: DAILY_ROW_IDS,
                index,
                song,
                display,
                hovered,
                keyword: "",
                playing_indicator: &self.playing_indicator,
                playback: &self.playback,
                library: &self.library,
            },
            |this: &mut Self, song_id, cx| this.play_from(song_id, cx),
            cx,
        )
    }
}

impl Render for DailySongsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.playing_indicator.clear();
        let colors = Theme::global(cx).tokens.colors;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(self.header(colors, cx))
            .child(self.body(colors, cx))
    }
}
