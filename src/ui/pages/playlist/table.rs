//! 歌单歌曲表格、列宽分界线与排序表头。

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use gpui_kit::base::{Button, ColorTokens};

use super::PlaylistPage;
use super::song_order::{SongSort, sort_label};
use crate::ui::components::{
    CELL_PADDING, COLUMN_GAP, HEADER_HEIGHT, ResizeDragPreview, SongRowIds, SongRowProps,
    VirtualTable, song_row_cells, song_table_columns,
};

const PLAYLIST_ROW_IDS: SongRowIds = SongRowIds {
    play_wrap: "playlist-select-song",
    play_icon: "playlist-song-play",
    pause_wrap: "playlist-pause-song",
    pause_icon: "playlist-song-pause",
    download: "playlist-song-download",
    collect: "playlist-song-collect",
    comment: "playlist-song-comment",
    more: "playlist-song-more",
    like: "playlist-song-like",
};

/// 标题、专辑按剩余宽度的比例分配；拖动后保留该比例。
const ALBUM_SHARE_MIN: f32 = 0.1;
const ALBUM_SHARE_MAX: f32 = 0.8;

/// 分界线的元素 id，同时用作它作为 hover group 的名字。
const DIVIDER_ID: &str = "playlist-title-divider";

/// 起拖时的鼠标 x、专辑占比、两列可用宽度。
type DividerDragAnchor = Rc<Cell<(Pixels, f32, Pixels)>>;

fn resized_album_share(start: f32, movement: f32, available: f32) -> f32 {
    if available <= 0. {
        return start;
    }
    (start - movement / available).clamp(ALBUM_SHARE_MIN, ALBUM_SHARE_MAX)
}

impl PlaylistPage {
    pub(super) fn render_song_table(
        &mut self,
        colors: ColorTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let header_layout = Rc::new(Cell::new([Bounds::default(); 2]));
        let view = cx.entity();
        let sort = self.sort;
        let layout = header_layout.clone();
        let table = VirtualTable::new(
            cx.entity(),
            "playlist-songs",
            self.columns.clone(),
            self.display_order.len(),
            |this, index, _, cx| this.song_cells(index, cx),
            |this, index, cx| this.detail.read(cx).songs()[this.display_order[index]].id,
            cx,
        )
        .header(move |column, index| {
            let key = match index {
                1 => Some(SongSort::Title),
                2 => Some(SongSort::Album),
                _ => None,
            };
            if let Some(key) = key {
                let view = view.clone();
                let group = if index == 1 {
                    "playlist-title-header"
                } else {
                    "playlist-album-header"
                };
                let (icon, label) = sort_label(sort, key);
                Button::new(("playlist-sort", index))
                    .group(group)
                    .w_full()
                    .h(px(30.))
                    .px(CELL_PADDING)
                    .rounded(px(8.))
                    .hover(|style| style.bg(colors.muted))
                    .justify_start()
                    .gap(px(12.))
                    .text_color(colors.muted_foreground)
                    .child(column.title.clone())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when(label == "默认排序", |label| {
                                label
                                    .opacity(0.)
                                    .group_hover(group, |style| style.opacity(1.))
                            })
                            .child(
                                svg()
                                    .path(icon)
                                    .size(px(16.))
                                    .flex_none()
                                    .text_color(colors.muted_foreground),
                            )
                            .child(label),
                    )
                    .on_click(move |_, _, cx| view.update(cx, |this, cx| this.toggle_sort(key, cx)))
                    .into_any_element()
            } else {
                div()
                    .px(CELL_PADDING)
                    .child(column.title.clone())
                    .into_any_element()
            }
        })
        .on_header_layout(move |columns| layout.set([columns[1], columns[2]]))
        .on_row_hover(|this, index, hovered, cx| this.set_hovered_row(index, hovered, cx))
        .on_row_double_click(|this, key, cx| this.select_song(key, cx))
        .on_row_aux_click(|this, key, position, window, cx| {
            let Some(song) = this
                .detail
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
        .into_any_element();

        div()
            .relative()
            .child(table)
            .on_children_prepainted({
                let hidden = self.table_header_hidden.clone();
                move |bounds, window, _| {
                    hidden
                        .set(bounds[0].top() + HEADER_HEIGHT <= window.content_mask().bounds.top());
                }
            })
            .child(self.title_divider(colors, header_layout, cx))
            .into_any_element()
    }

    /// 布局后用实际宽度定位分界线，不保存会随窗口变化的像素宽度。
    fn title_divider(
        &self,
        colors: ColorTokens,
        layout: Rc<Cell<[Bounds<Pixels>; 2]>>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let share = self.album_share;
        let view = cx.entity();
        canvas(
            move |bounds, window, cx| {
                let [title, album] = layout.get();
                let available =
                    (title.size.width + album.size.width - CELL_PADDING * 4.).max(px(0.));
                let anchor: DividerDragAnchor = Rc::new(Cell::new((px(0.), share, available)));
                let mut divider = div()
                    .id(DIVIDER_ID)
                    .group(DIVIDER_ID)
                    .w(COLUMN_GAP)
                    .h(HEADER_HEIGHT)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_col_resize()
                    .child(
                        div()
                            .w(px(3.))
                            .h(px(16.))
                            .rounded(px(1.5))
                            .group_hover(DIVIDER_ID, |style| style.bg(colors.border)),
                    )
                    .on_drag(anchor.clone(), move |_, _, window, cx| {
                        let (_, share, width) = anchor.get();
                        anchor.set((window.mouse_position().x, share, width));
                        cx.new(|_| ResizeDragPreview)
                    })
                    .on_drag_move(move |event: &DragMoveEvent<DividerDragAnchor>, _, cx| {
                        let (start_x, start_share, width) = event.drag(cx).get();
                        let share = resized_album_share(
                            start_share,
                            f32::from(event.event.position.x - start_x),
                            f32::from(width),
                        );
                        view.update(cx, |this, cx| {
                            if this.album_share != share {
                                this.album_share = share;
                                this.columns = song_table_columns(this.display_order.len(), share);
                                cx.notify();
                            }
                        });
                    })
                    .into_any_element();
                divider.layout_as_root(
                    size(
                        AvailableSpace::Definite(COLUMN_GAP),
                        AvailableSpace::Definite(HEADER_HEIGHT),
                    ),
                    window,
                    cx,
                );
                divider.prepaint_at(point(title.right(), bounds.top()), window, cx);
                divider
            },
            |_, mut divider, window, cx| divider.paint(window, cx),
        )
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(HEADER_HEIGHT)
        .into_any_element()
    }

    fn song_cells(&self, index: usize, cx: &Context<Self>) -> Vec<AnyElement> {
        let original = self.display_order[index];
        let detail = self.detail.read(cx);
        let song = &detail.songs()[original];
        let display = &self.song_display[original];
        let hovered = self.hovered_row == Some(song.id);
        song_row_cells(
            SongRowProps {
                ids: PLAYLIST_ROW_IDS,
                index,
                song,
                display,
                hovered,
                keyword: &self.search_keyword,
                playing_indicator: &self.playing_indicator,
                playback: &self.playback,
                library: &self.library,
            },
            |this: &mut Self, song_id, cx| this.select_song(song_id, cx),
            cx,
        )
    }
}
