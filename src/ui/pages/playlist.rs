mod header;
mod song_order;
mod table;

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_kit::base::input::{InputEditorStyle, InputEvent, InputState};
use gpui_kit::base::{Button, Theme, Transition, transition};

use song_order::{SongSort, next_sort, song_matches, sort_indices};

use crate::models::Playlist;
use crate::playback::{PlaybackController, PlaybackEvent};
use crate::state::{
    library::{MusicLibrary, SongsCollected},
    playlist_detail::PlaylistDetail,
};
use crate::ui::assets::thumbnail_url;
use crate::ui::comments::{CommentResource, CommentsPanel};
use crate::ui::components::{
    PlayingIndicator, SongDisplay, TabBar, TabChanged, TabItem, TableColumn, centered_empty,
    hovered_row_after, song_table_columns, spinner,
};
use crate::ui::cover_color::{Backdrop, blend_color};
use crate::ui::events::{CommentCountChanged, PlaylistCommentsTab, PlaylistMetadataChanged};

/// 页签顺序与 TabBar 的下标一一对应，`as usize` 即选中位置。
#[derive(Clone, Copy, PartialEq)]
#[repr(usize)]
pub(super) enum PlaylistTab {
    Songs = 0,
    Comments = 1,
    Collectors = 2,
}

impl PlaylistTab {
    fn content_title(self) -> &'static str {
        match self {
            Self::Songs => "歌曲列表",
            Self::Comments => "评论",
            Self::Collectors => "收藏者",
        }
    }
}

/// 所有歌单共享一个 View；歌单数据由独立的 Entity 管理。
pub struct PlaylistPage {
    pub(super) detail: Entity<PlaylistDetail>,
    /// 评论页签的全部内容：虚拟列表、吸顶编辑框与输入限长都在 `CommentsPanel` 里，
    /// 页面只给它一份「歌单页头」条目。
    pub(super) comments: CommentsPanel,
    _detail_subscription: Subscription,
    playlist_id: Option<u64>,
    /// 导航意图：当前是否是「我喜欢的音乐」页。
    /// 未登录时详情加载不了、拿不到 specialType，标题靠这个字段保持正确。
    pub(super) is_favorite_view: bool,
    pub(super) tabs: Entity<TabBar>,
    _tabs_subscription: Subscription,
    /// 页签计数跟随评论接口返回的总数。
    _comment_count_subscription: Subscription,
    pub(super) library: Entity<MusicLibrary>,
    pub(super) playback: Entity<PlaybackController>,
    _playback_subscription: Subscription,
    _library_subscription: Subscription,
    _collect_subscription: Subscription,
    /// 原始歌单顺序保存在 detail.songs()；这里只保存显示顺序。
    pub(super) display_order: Vec<usize>,
    /// 按原始歌曲索引缓存；排序只改变 display_order，不复制展示数据。
    pub(super) song_display: Vec<SongDisplay>,
    /// 歌单内搜索。只过滤已加载的歌曲，不发请求。
    pub(super) search_input: Entity<InputState>,
    _search_subscription: Subscription,
    /// 当前生效的关键词（trim 过，大小写折叠由 `keyword_ranges` 做）。
    /// 和 `display_order` 同一次 `rebuild_display_order` 写入，两者永远一致。
    pub(super) search_keyword: SharedString,
    columns: Rc<Vec<TableColumn>>,
    sort: Option<(SongSort, bool)>,
    album_share: f32,
    pub(super) hovered_row: Option<u64>,
    pub(super) table_header_hidden: Rc<Cell<bool>>,
    measured_size: Rc<Cell<Option<Size<Pixels>>>>,
    pub(super) playing_indicator: PlayingIndicator,
}

impl EventEmitter<PlaylistCommentsTab> for PlaylistPage {}
impl EventEmitter<PlaylistMetadataChanged> for PlaylistPage {}

impl PlaylistPage {
    pub fn new(
        window: &mut Window,
        library: Entity<MusicLibrary>,
        playback: Entity<PlaybackController>,
        backdrop: Backdrop,
        playing_indicator: PlayingIndicator,
        cx: &mut Context<Self>,
    ) -> Self {
        let detail = cx.new(|_| PlaylistDetail::default());
        // 列表首个条目就是歌单页头；weak 引用避免页面和列表互相持有。
        let page = cx.weak_entity();
        let comments = CommentsPanel::new(window, cx, Some(backdrop.clone()), move |window, cx| {
            page.update(cx, |page, cx| page.render_comments_header(window, cx))
                .unwrap_or_else(|_| div().into_any_element())
        });
        let tabs = cx.new(|_| {
            TabBar::new(vec![
                TabItem::new("歌曲"),
                TabItem::new("评论"),
                TabItem::new("收藏者"),
            ])
        });
        let mut comments_tab = false;
        let tabs_subscription = cx.subscribe(&tabs, move |this, _, _: &TabChanged, cx| {
            this.measured_size.set(None);
            let on_comments = this.tabs.read(cx).selected_index() == PlaylistTab::Comments as usize;
            if on_comments != comments_tab {
                comments_tab = on_comments;
                cx.emit(PlaylistCommentsTab);
            }
            if on_comments {
                let detail = this.detail.read(cx);
                let total = detail
                    .playlist
                    .as_ref()
                    .and_then(|playlist| playlist.comment_count);
                if let Some(id) = detail.id {
                    this.comments
                        .open_resource(CommentResource::Playlist(id), total, cx);
                }
            }
            cx.notify();
        });
        let library_subscription = cx.observe(&library, |this, library, cx| {
            this.measured_size.set(None);
            let (liked, cache, ready) = {
                let library = library.read(cx);
                (
                    library.likes.value().cloned().unwrap_or_default(),
                    library.liked_song_cache.clone(),
                    library.likes.value().is_some(),
                )
            };
            if ready {
                this.detail.update(cx, |detail, cx| {
                    if detail.reconcile_liked(&liked, &cache) {
                        cx.notify();
                    }
                });
            }
            cx.notify();
        });
        let collect_subscription = cx.subscribe(&library, |this, _, event: &SongsCollected, cx| {
            let open_id = this.detail.read(cx).id;
            if event.result.is_ok() && open_id == Some(event.playlist_id) {
                this.detail.update(cx, |detail, cx| detail.reload(cx));
            }
        });
        let playback_subscription = cx.subscribe(&playback, move |_, _, event, cx| {
            if matches!(event, PlaybackEvent::SnapshotChanged) {
                cx.notify();
            }
        });
        let detail_subscription = cx.observe_in(&detail, window, |this, detail, window, cx| {
            this.measured_size.set(None);
            let (changed, id) = {
                let detail = detail.read(cx);
                (this.playlist_id != detail.id, detail.id)
            };
            if changed {
                this.playlist_id = id;
                this.sort = None;
                this.hovered_row = None;
                // set_value 清空编辑历史且不发 InputEvent::Change，下文 rebuild_display_order 兜底。
                this.search_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                this.comments.clear_draft(window, cx);
            }
            let detail = detail.read(cx);
            this.song_display = detail.songs().iter().map(SongDisplay::new).collect();
            this.rebuild_display_order(cx);
            let playlist = detail.playlist.as_ref();
            let counts = [
                playlist
                    .filter(|playlist| playlist.track_count > 0)
                    .map(|playlist| playlist.track_count.to_string()),
                playlist
                    .and_then(|playlist| playlist.comment_count)
                    .map(|count| count.to_string()),
                playlist
                    .filter(|playlist| playlist.subscribed_count > 0)
                    .map(|playlist| playlist.subscribed_count.to_string()),
            ];
            this.tabs.update(cx, |tabs, cx| {
                if changed {
                    tabs.select(0, cx);
                }
                for (index, count) in counts.into_iter().enumerate() {
                    tabs.set_count(index, count, cx);
                }
            });
            this.comments.remeasure_header(cx);
            cx.emit(PlaylistMetadataChanged);
            cx.notify();
        });
        let search_input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("搜索");
            state.set_editor_style(InputEditorStyle {
                selection: Theme::global(cx).tokens.colors.selection,
                ..Default::default()
            });
            state
        });
        let search_subscription = cx.subscribe(&search_input, |this, _, _: &InputEvent, cx| {
            this.measured_size.set(None);
            this.rebuild_display_order(cx);
            cx.notify();
        });
        let comments_list = comments.list().clone();
        let comment_count_subscription = cx.subscribe(
            &comments_list,
            |this, _, event: &CommentCountChanged, cx| {
                if Some(event.resource) != this.detail.read(cx).id.map(CommentResource::Playlist) {
                    return;
                }
                this.detail.update(cx, |detail, cx| {
                    if let Some(playlist) = detail.playlist.as_mut()
                        && playlist.comment_count != Some(event.total)
                    {
                        playlist.comment_count = Some(event.total);
                        cx.notify();
                    }
                });
            },
        );
        Self {
            detail,
            comments,
            _detail_subscription: detail_subscription,
            playlist_id: None,
            is_favorite_view: false,
            tabs,
            _tabs_subscription: tabs_subscription,
            _comment_count_subscription: comment_count_subscription,
            library,
            playback,
            _playback_subscription: playback_subscription,
            _library_subscription: library_subscription,
            _collect_subscription: collect_subscription,
            display_order: Vec::new(),
            song_display: Vec::new(),
            search_input,
            _search_subscription: search_subscription,
            search_keyword: SharedString::default(),
            columns: song_table_columns(0, 0.35),
            sort: None,
            album_share: 0.35,
            hovered_row: None,
            table_header_hidden: Rc::new(Cell::new(false)),
            measured_size: Rc::new(Cell::new(None)),
            playing_indicator,
        }
    }

    /// 缓存需要确定尺寸；首次布局或宽度改变时先正常测量，之后复用。
    pub fn content(view: Entity<Self>, width: Pixels, cx: &App) -> AnyElement {
        if view.read(cx).comments_active(cx) {
            return view.into_any_element();
        }
        let measured = view.read(cx).measured_size.get();
        match measured {
            Some(size) if size.width == width => view
                .cached(
                    StyleRefinement::default()
                        .w_full()
                        .h(size.height)
                        .flex_shrink(0.),
                )
                .into_any_element(),
            _ => view.into_any_element(),
        }
    }

    pub fn revalidate(&mut self, cx: &mut Context<Self>) {
        self.detail.update(cx, |detail, cx| detail.reload(cx));
        if self.comments_active(cx) {
            self.comments.refresh(cx);
        }
    }

    pub fn cover_url(&self, cx: &App) -> Option<String> {
        self.detail
            .read(cx)
            .playlist
            .as_ref()?
            .cover_img_url
            .as_ref()
            .filter(|url| !url.is_empty())
            .map(|url| thumbnail_url(url, 340))
    }

    /// 当前是否停在「评论」页签：评论列表要占满整个内容区，页面不再走文档高度缓存。
    pub fn comments_active(&self, cx: &App) -> bool {
        self.tabs.read(cx).selected_index() == PlaylistTab::Comments as usize
    }

    /// 打开一个歌单。`summary` 是调用方手上已有的歌单摘要（搜索结果里那份），
    /// 没有时才回音乐库里找。
    pub fn open(&mut self, id: Option<u64>, summary: Option<Playlist>, cx: &mut Context<Self>) {
        if self.detail.read(cx).id != id {
            self.comments.close_resource(cx);
        }
        let summary = summary.or_else(|| {
            self.library
                .read(cx)
                .playlists()
                .iter()
                .find(|playlist| Some(playlist.id) == id)
                .cloned()
        });
        self.detail
            .update(cx, |detail, cx| detail.open(id, summary, cx));
    }

    /// 记录导航意图（是否「我喜欢的音乐」页）；未登录时标题靠它。
    pub fn set_favorite_view(&mut self, favorite: bool) {
        self.is_favorite_view = favorite;
    }

    /// 显示顺序 = 命中关键词的行，按当前排序排好。
    fn rebuild_display_order(&mut self, cx: &App) {
        let sort = self.sort;
        let keyword: SharedString = self.search_input.read(cx).value().trim().into();
        let folded_keyword = keyword.to_lowercase();
        let songs = &self.detail.read(cx).songs();
        let matched = (0..songs.len())
            .filter(|&index| keyword.is_empty() || song_matches(&songs[index], &folded_keyword))
            .collect();
        self.display_order = match sort {
            Some((column, descending)) => sort_indices(matched, songs, column, descending),
            None => matched,
        };
        self.search_keyword = keyword;
        self.columns = song_table_columns(self.display_order.len(), self.album_share);
    }

    fn toggle_sort(&mut self, column: SongSort, cx: &mut Context<Self>) {
        self.sort = next_sort(self.sort, column);
        self.rebuild_display_order(cx);
        cx.notify();
    }

    pub(super) fn select_song(&mut self, song_id: u64, cx: &mut Context<Self>) {
        let detail = self.detail.read(cx);
        let playlist_id = detail.playlist.as_ref().map_or(0, |playlist| playlist.id);
        let songs = self
            .display_order
            .iter()
            .map(|&index| detail.songs()[index].clone())
            .collect();
        self.playback.update(cx, |playback, cx| {
            playback.play_list(playlist_id, songs, song_id, cx);
        });
    }

    pub(super) fn set_hovered_row(&mut self, index: u64, hovered: bool, cx: &mut Context<Self>) {
        let next = hovered_row_after(self.hovered_row, index, hovered);
        if next != self.hovered_row {
            self.hovered_row = next;
            cx.notify();
        }
    }
}

impl Render for PlaylistPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.playing_indicator.clear();
        self.table_header_hidden.set(false);
        if self.comments_active(cx) {
            return self.comments.render();
        }
        let colors = Theme::global(cx).tokens.colors;
        let has_value = !self.search_input.read(cx).value().is_empty();
        let keyword = self.search_keyword.clone();
        let expanded = self.search_input.focus_handle(cx).is_focused(window) || has_value;
        let progress = transition(
            "playlist-search",
            if expanded { 1. } else { 0. },
            Transition::new(header::SEARCH_EXPAND_DURATION).ease(ease_out_quint()),
            window,
            cx,
        );
        let border = blend_color(
            colors.border,
            white(),
            transition(
                "playlist-search-border",
                if expanded { 1. } else { 0. },
                Transition::new(header::SEARCH_BORDER_DURATION).ease(ease_out_quint()),
                window,
                cx,
            ),
        );
        let active_tab = [
            PlaylistTab::Songs,
            PlaylistTab::Comments,
            PlaylistTab::Collectors,
        ][self.tabs.read(cx).selected_index()];
        let library = self.library.read(cx);
        let detail = self.detail.read(cx);
        let error = detail
            .songs
            .error()
            .filter(|_| detail.songs.value().is_none())
            .or_else(|| {
                if detail.id.is_none() {
                    library.playlists.error()
                } else {
                    None
                }
            })
            .map(|_| "内容加载失败，请重试");
        let content = match active_tab {
            _ if detail.songs.is_loading() && detail.songs.value().is_none()
                || (detail.id.is_none()
                    && library.playlists.is_loading()
                    && library.playlists.value().is_none()) =>
            {
                div()
                    .id("playlist-loading")
                    .aria_label("加载中")
                    .w_full()
                    .py(px(36.))
                    .flex()
                    .justify_center()
                    .child(spinner(
                        "playlist-loading-animation",
                        20.,
                        colors.muted_foreground,
                    ))
                    .into_any_element()
            }
            _ if error.is_some() && detail.id.is_none() && library.user_id == 0 => {
                centered_empty("images/empty/cm_empty_wuzuopin.png", "空空如也", colors)
                    .into_any_element()
            }
            _ if error.is_some() => div()
                .text_color(colors.muted_foreground)
                .child(error.unwrap())
                .when(detail.id.is_some() || library.user_id != 0, |message| {
                    message.child(Button::new("playlist-retry").ml_2().child("重试").on_click(
                        cx.listener(|this, _, _, cx| {
                            if this.detail.read(cx).id.is_some() {
                                this.detail.update(cx, |detail, cx| detail.reload(cx));
                            } else {
                                this.library.update(cx, |library, cx| library.retry(cx));
                            }
                        }),
                    ))
                })
                .into_any_element(),
            _ if detail.id.is_none() => {
                centered_empty("images/empty/cm_empty_wuzuopin.png", "空空如也", colors)
                    .into_any_element()
            }
            PlaylistTab::Songs if self.display_order.is_empty() => {
                if keyword.is_empty() {
                    centered_empty("images/empty/cm_empty_wuzuopin.png", "空空如也", colors)
                        .into_any_element()
                } else {
                    centered_empty(
                        "images/empty/cm_empty_fall.png",
                        &format!("咱搜不到关于「{keyword}」的任何内容呀！"),
                        colors,
                    )
                    .into_any_element()
                }
            }
            PlaylistTab::Songs => self.render_song_table(colors, cx),
            _ => div()
                .text_size(px(14.))
                .text_color(colors.muted_foreground)
                .child(active_tab.content_title())
                .into_any_element(),
        };

        let measured_size = self.measured_size.clone();
        div()
            .relative()
            .child(self.playlist_metadata(colors, cx))
            .child(
                self.header_controls_row(
                    (active_tab == PlaylistTab::Songs)
                        .then(|| self.search_box(progress, has_value, border, colors, cx)),
                ),
            )
            .child(content)
            .child(
                canvas(
                    move |bounds, _, _| measured_size.set(Some(bounds.size)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
    }
}
