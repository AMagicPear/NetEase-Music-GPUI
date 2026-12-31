use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_kit::base::{Button, ColorTokens, Scrollbar, ScrollbarMode, Theme};

use crate::models::Playlist;
use crate::playback::{PlaybackController, PlaybackEvent};
use crate::state::library::MusicLibrary;
use crate::state::search_results::SearchResults;
use crate::ui::assets::{track_cover_image, track_cover_url};
use crate::ui::components::{
    ACTION_BUTTON_HEIGHT, PAGE_SIDE_PADDING, PlayingIndicator, ROW_HEIGHT, SECONDARY_FONT_WEIGHT,
    SongDisplay, SongRowIds, SongRowProps, TabBar, TabChanged, TabItem, TableColumn, VirtualTable,
    centered_empty, hovered_row_after, index_column_width, play_all_button, play_count_label,
    song_row_cells, song_table_columns, spinner,
};
use crate::ui::events::{Navigate, NavigationBus};
use crate::ui::theme::DOLPHIN_FAMILY;

const SEARCH_ROW_IDS: SongRowIds = SongRowIds {
    play_wrap: "search-select-song",
    play_icon: "search-song-play",
    pause_wrap: "search-pause-song",
    pause_icon: "search-song-pause",
    download: "search-song-download",
    collect: "search-song-collect",
    comment: "search-song-comment",
    more: "search-song-more",
    like: "search-song-like",
};

/// 歌单表「歌曲数」「播放量」的固定宽度。两列内容最长是「1234万」「1163首」
/// （约 44px），给到 56px 留一点余量；再宽只会挤占标题和创建者的弹性空间，
/// 不会再产生右缘空洞（两列弹性权重已和为 1，整表铺满）。
const TRACK_COUNT_COLUMN_WIDTH: Pixels = px(56.);
const PLAY_COUNT_COLUMN_WIDTH: Pixels = px(56.);

/// 一个分类 tab 的语义。下标只是「第几栏」，不表达「这栏该显示什么」，
/// 这里补上这份对应关系。
#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchTab {
    /// 综合 / 单曲：共用同一份单曲结果。
    Songs,
    /// 歌单：单独一份结果，切到这栏时才去取。
    Playlists,
    /// 还没接的分类，先给占位空状态。
    Unsupported,
}

/// 与官方客户端一致的分类 tab 顺序。
///
/// 标签和语义写在同一个数组里：下标就是 `TabBar` 的 `selected_index`，
/// 两份平行数组迟早会各自加一条、悄悄错位。
const SEARCH_TABS: [(SearchTab, &str); 10] = [
    (SearchTab::Songs, "综合"),
    (SearchTab::Songs, "单曲"),
    (SearchTab::Playlists, "歌单"),
    (SearchTab::Unsupported, "播客"),
    (SearchTab::Unsupported, "专辑"),
    (SearchTab::Unsupported, "歌手"),
    (SearchTab::Unsupported, "MV"),
    (SearchTab::Unsupported, "用户"),
    (SearchTab::Unsupported, "歌词"),
    (SearchTab::Unsupported, "声音"),
];

/// 单曲 tab 的下标：只有它带「播放全部」。
const SONG_TAB: usize = 1;

/// 搜索结果页。和歌单详情页一样只是「一个用 `VirtualTable` 的列表页」，两者互不依赖：
/// 共用的表格长相和行内零件都在 `components::virtual_table` / `components::song_table` 里。
///
/// 布局上的区别：这里整页不滚动，搜索词标题和分类 tab 常驻，只有表格区域滚动。
pub struct SearchPage {
    results: Entity<SearchResults>,
    _results_subscription: Subscription,
    tabs: Entity<TabBar>,
    _tabs_subscription: Subscription,
    /// 上次见到的关键词：换词时把 tab 复位到「综合」。
    keywords: Option<String>,
    library: Entity<MusicLibrary>,
    playback: Entity<PlaybackController>,
    _playback_subscription: Subscription,
    columns: Rc<Vec<TableColumn>>,
    playlist_columns: Rc<Vec<TableColumn>>,
    song_display: Vec<SongDisplay>,
    /// 表格区域自己的滚动位置。只包住表格，不包标题和 tab。
    table_scroll: ScrollHandle,
    /// hover 中的行，用 id 标记，不随列表刷新错位。
    hovered_row: Option<u64>,
    playing_indicator: PlayingIndicator,
}

/// 歌单的列定义，与官方客户端一致。
///
/// 「歌曲数」和「播放量」都是短数字，给固定宽度；其余宽度按权重分给标题和创建者，
/// 标题权重更大 —— 歌单名比创建者更容易长到需要截断。
///
/// 两列权重和必须是 1：GPUI 走 taffy 布局，而 taffy 沿用 CSS flexbox 的规矩——
/// 「权重和小于 1」时不会把剩余宽度分光，漏掉的 `(1 − 和)` 会以空洞堆在最后一列
/// 「播放量」右侧。和刚好为 1，整表才铺满、播放量紧贴右缘。
fn playlist_table_columns(row_count: usize) -> Rc<Vec<TableColumn>> {
    Rc::new(vec![
        TableColumn::new("#", Some(index_column_width(row_count))).align_right(),
        TableColumn::new("标题", None).weight(0.7),
        TableColumn::new("歌曲数", Some(TRACK_COUNT_COLUMN_WIDTH)),
        TableColumn::new("创建者", None).weight(0.3),
        TableColumn::new("播放量", Some(PLAY_COUNT_COLUMN_WIDTH)),
    ])
}

impl SearchPage {
    pub fn new(
        library: Entity<MusicLibrary>,
        playback: Entity<PlaybackController>,
        results: Entity<SearchResults>,
        playing_indicator: PlayingIndicator,
        cx: &mut Context<Self>,
    ) -> Self {
        let tabs = cx.new(|_| {
            TabBar::new(
                SEARCH_TABS
                    .iter()
                    .map(|(_, label)| TabItem::new(*label))
                    .collect(),
            )
        });
        let tabs_subscription = cx.subscribe(&tabs, |this, _, _: &TabChanged, cx| {
            // 单曲和歌单是两套编号，留着上一栏的行号会让新栏里同号的行凭空高亮。
            this.hovered_row = None;
            this.load_tab_results(cx);
        });
        // 换了关键词就把 tab 复位到「综合」，避免新结果挂在旧分类下。
        let results_subscription = cx.observe(&results, |this, results, cx| {
            let keywords = results.read(cx).keywords.clone();
            if this.keywords != keywords {
                this.keywords = keywords;
                this.tabs.update(cx, |tabs, cx| tabs.select(0, cx));
            }
            // 序号列宽跟着行数走，结果换了要重新算一遍列定义。
            let results = results.read(cx);
            let songs = results.songs();
            this.song_display = songs.iter().map(SongDisplay::new).collect();
            this.columns = song_table_columns(songs.len(), 0.35);
            this.playlist_columns = playlist_table_columns(results.playlists().len());
            cx.notify();
        });
        // 行首的播放指示只跟「哪首在播、是否在播」走，都是 SnapshotChanged 的份内事；
        // 位置推进（10 次/秒）不打到这，列表不会跟着进度条白闪。
        let playback_subscription = cx.subscribe(&playback, move |_, _, event, cx| {
            if matches!(event, PlaybackEvent::SnapshotChanged) {
                cx.notify();
            }
        });
        let (song_count, playlist_count, song_display) = {
            let results = results.read(cx);
            let songs = results.songs();
            (
                songs.len(),
                results.playlists().len(),
                songs.iter().map(SongDisplay::new).collect(),
            )
        };
        Self {
            results,
            _results_subscription: results_subscription,
            tabs,
            _tabs_subscription: tabs_subscription,
            keywords: None,
            library,
            playback,
            _playback_subscription: playback_subscription,
            columns: song_table_columns(song_count, 0.35),
            playlist_columns: playlist_table_columns(playlist_count),
            song_display,
            table_scroll: ScrollHandle::default(),
            hovered_row: None,
            playing_indicator,
        }
    }

    /// 用当前结果整表作为播放队列，从 `song_id` 开始播放。
    fn play_from(&mut self, song_id: u64, cx: &mut Context<Self>) {
        let songs = self.results.read(cx).songs().to_vec();
        self.playback.update(cx, |playback, cx| {
            playback.play_list(0, songs, song_id, cx);
        });
    }

    /// 切分类时才去取这一栏的结果。歌单是懒加载的：搜索时顺手多发一次请求，
    /// 对只看单曲的人是纯浪费往返。
    fn load_tab_results(&mut self, cx: &mut Context<Self>) {
        match SEARCH_TABS[self.tabs.read(cx).selected_index()].0 {
            SearchTab::Songs => self
                .results
                .update(cx, |results, cx| results.refresh_songs(cx)),
            SearchTab::Playlists => self
                .results
                .update(cx, |results, cx| results.search_playlists(cx)),
            SearchTab::Unsupported => {}
        }
        cx.notify();
    }

    /// 搜索词大标题 + 分类 tab 行。没搜过时整块都不出现。
    fn result_header(
        &mut self,
        kind: SearchTab,
        tab: usize,
        colors: ColorTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(keywords) = self.results.read(cx).keywords.clone() else {
            return div().into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            // 和表格用同一个留白常量，标题、tab、表格左边缘才对得齐。
            .px(PAGE_SIDE_PADDING)
            .child(
                div()
                    .text_size(px(24.))
                    .line_clamp(1)
                    .font_weight(FontWeight::BOLD)
                    .text_color(colors.foreground)
                    .child(keywords),
            )
            // tab 行：左侧分类，右侧「播放全部」（只在单曲分类显示）。
            // 按按钮高度定行高，按钮时有时无时不会塌陷。
            .child(
                div()
                    .h(ACTION_BUTTON_HEIGHT)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(self.tabs.clone())
                    .when(kind == SearchTab::Songs && tab == SONG_TAB, |row| {
                        row.child(play_all_button(colors, false).on_click(cx.listener(
                            |this, _, _, cx| {
                                let songs = this.results.read(cx).songs().to_vec();
                                this.playback.update(cx, |playback, cx| {
                                    playback.play_list_from_start(0, songs, cx);
                                });
                            },
                        )))
                    }),
            )
            .into_any_element()
    }

    /// 分类 tab 下面的列表区：加载中 / 出错 / 空结果 / 表格都在这里收敛。
    /// 状态按分类各存一份，所以切栏不会把另一栏的结果也变成加载中。
    fn tab_list(
        &mut self,
        kind: SearchTab,
        colors: ColorTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // 还没接的分类直接给占位，和搜没搜过无关。
        if kind == SearchTab::Unsupported {
            return centered_empty(
                "images/empty/cm_empty_wuzuopin.png",
                "该分类暂未支持，先看看单曲吧",
                colors,
            )
            .into_any_element();
        }
        let (loading, error, empty) = {
            let results = self.results.read(cx);
            match kind {
                SearchTab::Songs => (
                    results.songs.is_loading() && results.songs.value().is_none(),
                    results
                        .songs
                        .value()
                        .is_none()
                        .then(|| results.songs.error())
                        .flatten()
                        .map(|_| "搜索加载失败，请重试".to_string()),
                    results.songs().is_empty(),
                ),
                _ => (
                    results.playlists.is_loading() && results.playlists.value().is_none(),
                    results
                        .playlists
                        .value()
                        .is_none()
                        .then(|| results.playlists.error())
                        .flatten()
                        .map(|_| "搜索加载失败，请重试".to_string()),
                    results.playlists().is_empty(),
                ),
            }
        };
        let searched = self.results.read(cx).keywords.is_some();
        if loading {
            return div()
                .w_full()
                .py(px(36.))
                .flex()
                .justify_center()
                .child(spinner(
                    "search-loading-animation",
                    20.,
                    colors.muted_foreground,
                ))
                .into_any_element();
        }
        if let Some(error) = error {
            return div()
                .flex()
                .items_center()
                .text_color(colors.muted_foreground)
                .child(error)
                .child(
                    Button::new("search-retry")
                        .ml_2()
                        .child("重试")
                        .on_click(cx.listener(move |this, _, _, cx| this.retry(kind, cx))),
                )
                .into_any_element();
        }
        if !searched || empty {
            return centered_empty(
                "images/empty/cm_empty_wuzuopin.png",
                if searched {
                    "没有找到相关内容"
                } else {
                    "搜索你感兴趣的音乐"
                },
                colors,
            )
            .into_any_element();
        }
        let table = if kind == SearchTab::Songs {
            self.song_table(cx)
        } else {
            self.playlist_table(cx)
        };
        // 表格区域自己滚动。留白加在滚动容器自己身上而不是父级：padding 在裁剪框内部，
        // 行的 hover 投影才有地方画到行外面去；父级不留白，滚动条才落在页面右边缘。
        div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .id("search-table-scroll")
                    .flex_1()
                    .min_h(px(0.))
                    .px(PAGE_SIDE_PADDING)
                    .overflow_y_scroll()
                    // 横向手势不改写成竖向：一次滑动只认一个方向。
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.table_scroll)
                    .child(table),
            )
            .child(Scrollbar::vertical(&self.table_scroll).mode(ScrollbarMode::Always))
            .into_any_element()
    }

    /// 出错后的重试。关键词没变，所以只重取当前这一栏，
    /// 不该把已经拿到手的另一种结果也一起清掉。
    pub fn revalidate(&mut self, cx: &mut Context<Self>) {
        self.load_tab_results(cx);
    }

    fn retry(&mut self, kind: SearchTab, cx: &mut Context<Self>) {
        match kind {
            SearchTab::Songs => {
                if let Some(keywords) = self.results.read(cx).keywords.clone() {
                    self.results
                        .update(cx, |results, cx| results.search(keywords, cx));
                }
            }
            SearchTab::Playlists => self
                .results
                .update(cx, |results, cx| results.search_playlists(cx)),
            SearchTab::Unsupported => {}
        }
    }

    fn song_table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        VirtualTable::new(
            cx.entity(),
            "search-songs",
            self.columns.clone(),
            self.results.read(cx).songs().len(),
            |this, index, _, cx| this.song_cells(index, cx),
            |this, index, cx| this.results.read(cx).songs()[index].id,
            cx,
        )
        .on_row_hover(|this, key, hovered, cx| this.set_hovered_row(key, hovered, cx))
        .on_row_double_click(|this, key, cx| this.play_from(key, cx))
        .on_row_aux_click(|this, key, position, window, cx| {
            let Some(song) = this
                .results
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

    fn playlist_table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        VirtualTable::new(
            cx.entity(),
            "search-playlists",
            self.playlist_columns.clone(),
            self.results.read(cx).playlists().len(),
            |this, index, _, cx| this.playlist_cells(index, cx),
            |this, index, cx| this.results.read(cx).playlists()[index].id,
            cx,
        )
        .on_row_hover(|this, key, hovered, cx| this.set_hovered_row(key, hovered, cx))
        .into_any_element()
    }

    /// hover 转移规则和歌单页共用一份，避免两边的表现分叉。
    fn set_hovered_row(&mut self, id: u64, hovered: bool, cx: &mut Context<Self>) {
        let next = hovered_row_after(self.hovered_row, id, hovered);
        if next != self.hovered_row {
            self.hovered_row = next;
            cx.notify();
        }
    }

    /// 离开本页时把表格滚回顶部，否则下次回来会停在上次滚到的那一行。
    pub fn reset_scroll(&mut self) {
        self.table_scroll.set_offset(point(px(0.), px(0.)));
    }

    fn playlist_cells(&mut self, index: usize, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let colors = Theme::global(cx).tokens.colors;
        let playlist = self.results.read(cx).playlists()[index].clone();
        vec![
            div()
                .w_full()
                .flex()
                .justify_end()
                .whitespace_nowrap()
                .font_family(DOLPHIN_FAMILY)
                .text_color(colors.muted_foreground)
                .child(format!("{:02}", index + 1))
                .into_any_element(),
            self.playlist_title_cell(&playlist, colors, cx),
            // 「歌曲数」和「播放量」都是短数字，用和时长一样的弱化灰。
            // nowrap：定宽列宁可裁掉也不折行，折行会顶破 56px 的固定行高。
            div()
                .whitespace_nowrap()
                .font_weight(SECONDARY_FONT_WEIGHT)
                .text_color(colors.foreground.alpha(0.45))
                .child(format!("{}首", playlist.track_count))
                .into_any_element(),
            div()
                .truncate()
                .text_color(colors.secondary_foreground)
                .child(playlist.creator.nickname.clone())
                .into_any_element(),
            // 表头和单元格都左对齐（列定义没加 align_right），数字贴着列左缘，
            // 和「歌曲数」一列同行对齐更整齐。
            div()
                .w_full()
                .whitespace_nowrap()
                .font_weight(SECONDARY_FONT_WEIGHT)
                .text_color(colors.foreground.alpha(0.45))
                .child(play_count_label(playlist.play_count))
                .into_any_element(),
        ]
    }

    /// 歌单标题格：方形封面 + 歌单名。整格都是入口，和官方客户端一样点封面或名字进歌单；
    /// 撑到 `ROW_HEIGHT` 是为了让上下留白也算点击区。
    fn playlist_title_cell(
        &mut self,
        playlist: &Playlist,
        colors: ColorTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let playlist_id = playlist.id;
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .min_w(px(0.))
            .h(ROW_HEIGHT)
            .id(("search-playlist-open", playlist_id))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open_playlist(playlist_id, cx)))
            .child(
                div()
                    .size(px(40.))
                    .flex_none()
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(colors.muted)
                    .child(
                        // track_cover_url 顺手做两件事：空地址换默认封面，真实地址拼上
                        // CDN 缩放参数，不必下载原图再在本地缩。
                        img(track_cover_image(track_cover_url(
                            playlist.cover_img_url.as_deref(),
                            80,
                        )))
                        .size_full()
                        // GPUI 的 overflow_hidden 按矩形裁剪，圆角要直接设在图片上。
                        .rounded(px(4.))
                        .object_fit(ObjectFit::Cover),
                    ),
            )
            .child(
                div()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(px(14.))
                    .text_color(colors.foreground)
                    .child(playlist.name.clone()),
            )
            .into_any_element()
    }

    /// 点开搜索结果里的歌单。摘要按 id 现取：闭包要活到点击那一刻，
    /// 在渲染行时就克隆一份挂进去，可能挂着的正好是上一次搜索的旧副本。
    fn open_playlist(&mut self, playlist_id: u64, cx: &mut Context<Self>) {
        let Some(summary) = self
            .results
            .read(cx)
            .playlists()
            .iter()
            .find(|playlist| playlist.id == playlist_id)
            .cloned()
        else {
            return;
        };
        NavigationBus::emit(
            cx,
            Navigate::Playlist {
                id: playlist_id,
                summary: Some(summary),
            },
        );
    }

    fn song_cells(&self, index: usize, cx: &Context<Self>) -> Vec<AnyElement> {
        let results = self.results.read(cx);
        let song = &results.songs()[index];
        let display = &self.song_display[index];
        let hovered = self.hovered_row == Some(song.id);
        song_row_cells(
            SongRowProps {
                ids: SEARCH_ROW_IDS,
                index,
                song,
                display,
                hovered,
                // 搜索页的「命中」是服务端的模糊匹配，没有用户输入关键词可标。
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

impl Render for SearchPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.playing_indicator.clear();
        let colors = Theme::global(cx).tokens.colors;
        let tab = self.tabs.read(cx).selected_index();
        let kind = SEARCH_TABS[tab].0;
        // 整页撑满内容区：只有表格区域滚动，标题和 tab 行必须拿到确定高度，
        // 否则下面那个 flex_1 的滚动容器会塌成 0。shell.rs 对本页关掉了页面滚动容器。
        div()
            .size_full()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(self.result_header(kind, tab, colors, cx))
            .child(self.tab_list(kind, colors, cx))
    }
}
