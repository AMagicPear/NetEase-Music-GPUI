//! macOS Dock 右键菜单：播放控制、喜欢开关、播放方式。

use gpui::*;

use crate::models::PlayMode;
use crate::playback::{PlaybackController, PlaybackEvent};
use crate::state::library::MusicLibrary;

mod dock_actions {
    use gpui::actions;

    actions!(
        netease_music,
        [
            TogglePlayback,
            NextTrack,
            PreviousTrack,
            ToggleLike,
            RepeatOff,
            RepeatOneTrack,
            RepeatAllTracks,
            ShufflePlayback,
            HeartMode,
        ]
    );
}

/// Dock 菜单是原生 NSMenu，内容在创建时固定，因此在播放状态变化时重建整份菜单。
pub(super) fn install_dock_menu(
    playback: Entity<PlaybackController>,
    library: Entity<MusicLibrary>,
    cx: &mut App,
) -> Vec<Subscription> {
    use dock_actions::*;

    cx.on_action({
        let playback = playback.clone();
        move |_: &TogglePlayback, cx: &mut App| playback.update(cx, |p, cx| p.toggle(cx))
    });
    cx.on_action({
        let playback = playback.clone();
        move |_: &NextTrack, cx: &mut App| playback.update(cx, |p, cx| p.next(cx))
    });
    cx.on_action({
        let playback = playback.clone();
        move |_: &PreviousTrack, cx: &mut App| playback.update(cx, |p, cx| p.previous(cx))
    });
    cx.on_action({
        let playback = playback.clone();
        let library = library.clone();
        move |_: &ToggleLike, cx: &mut App| {
            let Some(song) = playback.read(cx).snapshot().current_song.clone() else {
                return;
            };
            library.update(cx, |library, cx| library.toggle_like(song, cx));
        }
    });
    cx.on_action({
        let playback = playback.clone();
        move |_: &RepeatOff, cx: &mut App| {
            playback.update(cx, |p, cx| p.set_mode(PlayMode::Sequential, cx))
        }
    });
    cx.on_action({
        let playback = playback.clone();
        move |_: &RepeatOneTrack, cx: &mut App| {
            playback.update(cx, |p, cx| p.set_mode(PlayMode::RepeatOne, cx))
        }
    });
    cx.on_action({
        let playback = playback.clone();
        move |_: &RepeatAllTracks, cx: &mut App| {
            playback.update(cx, |p, cx| p.set_mode(PlayMode::RepeatAll, cx))
        }
    });
    cx.on_action({
        let playback = playback.clone();
        move |_: &ShufflePlayback, cx: &mut App| {
            playback.update(cx, |p, cx| p.set_mode(PlayMode::Shuffle, cx))
        }
    });
    cx.on_action({
        let playback = playback.clone();
        move |_: &HeartMode, cx: &mut App| {
            playback.update(cx, |p, cx| {
                if p.snapshot().mode == PlayMode::Heart {
                    p.exit_heart_mode(cx);
                } else {
                    p.set_mode(PlayMode::Heart, cx);
                }
            });
        }
    });

    let last_state = std::rc::Rc::new(std::cell::RefCell::new(None));
    let apply = {
        let playback = playback.clone();
        let library = library.clone();
        let last_state = last_state.clone();
        move |cx: &mut App| {
            let state = dock_menu_state(&playback, &library, cx);
            if last_state.replace(Some(state)) != Some(state) {
                cx.set_dock_menu(build_dock_menu(state));
            }
        }
    };
    apply(cx);
    vec![
        cx.subscribe(&playback, {
            let apply = apply.clone();
            move |_, event: &PlaybackEvent, cx| {
                if matches!(event, PlaybackEvent::SnapshotChanged) {
                    apply(cx);
                }
            }
        }),
        cx.observe(&library, move |_, cx| apply(cx)),
    ]
}

#[derive(Clone, Copy, PartialEq)]
struct DockMenuState {
    playing: bool,
    mode: PlayMode,
    liked: bool,
    heart_reachable: bool,
}

fn dock_menu_state(
    playback: &Entity<PlaybackController>,
    library: &Entity<MusicLibrary>,
    cx: &App,
) -> DockMenuState {
    let player = playback.read(cx);
    DockMenuState {
        playing: player.is_play_requested(),
        mode: player.snapshot().mode,
        liked: player
            .snapshot()
            .current_song
            .as_ref()
            .is_some_and(|song| library.read(cx).is_liked(song.id)),
        heart_reachable: player.heart_reachable(),
    }
}

fn build_dock_menu(state: DockMenuState) -> Vec<gpui::MenuItem> {
    let DockMenuState {
        playing,
        mode,
        liked,
        heart_reachable,
    } = state;
    let mut items = vec![
        gpui::MenuItem::action(
            if playing { "暂停" } else { "播放" },
            dock_actions::TogglePlayback,
        ),
        gpui::MenuItem::action("下一个", dock_actions::NextTrack),
        gpui::MenuItem::action("上一个", dock_actions::PreviousTrack),
        gpui::MenuItem::action(
            if liked { "取消喜欢" } else { "喜欢" },
            dock_actions::ToggleLike,
        ),
        gpui::MenuItem::submenu(
            gpui::Menu::new("循环播放").items([
                gpui::MenuItem::action("关", dock_actions::RepeatOff)
                    .checked(mode == PlayMode::Sequential),
                gpui::MenuItem::action("单曲", dock_actions::RepeatOneTrack)
                    .checked(mode == PlayMode::RepeatOne),
                gpui::MenuItem::action("全部", dock_actions::RepeatAllTracks)
                    .checked(mode == PlayMode::RepeatAll),
            ]),
        ),
        gpui::MenuItem::action("随机播放", dock_actions::ShufflePlayback)
            .checked(mode == PlayMode::Shuffle),
    ];
    if heart_reachable {
        items.push(
            gpui::MenuItem::action("心动模式", dock_actions::HeartMode)
                .checked(mode == PlayMode::Heart),
        );
    }
    items
}
