//! 网页 `orpheus://` 深度链接解析与播放跳转。

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use gpui::*;

use super::{playback, show_window};
use crate::api::MusicApi;
use crate::playback::PlaybackController;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OrpheusTarget {
    Song(u64),
    Playlist(u64),
}

/// 解析 orpheus:// 唤起链接。官方网页把参数 JSON 编成 base64 放在 orpheus:// 后面。
fn parse_orpheus_url(url: &str) -> Option<OrpheusTarget> {
    let payload = url.strip_prefix("orpheus://")?.trim();
    let mut payload = payload.to_string();
    while payload.len() % 4 != 0 {
        payload.push('=');
    }
    let json = BASE64.decode(payload.as_bytes()).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&json).ok()?;
    let id = match &value["id"] {
        serde_json::Value::String(id) => id.parse().ok()?,
        serde_json::Value::Number(id) => id.as_u64()?,
        _ => return None,
    };
    match value["type"].as_str()? {
        "song" => Some(OrpheusTarget::Song(id)),
        "playlist" => Some(OrpheusTarget::Playlist(id)),
        _ => None,
    }
}

/// 处理系统转来的 orpheus:// 唤起：解析出目标，后台取回数据后立即播放，并把窗口带回前台。
pub fn handle_open_urls(urls: Vec<String>, cx: &mut App) {
    let mut targets = Vec::new();
    for url in urls {
        match parse_orpheus_url(&url) {
            Some(target) => targets.push(target),
            None => log::warn!("忽略无法识别的唤起链接"),
        }
    }
    if targets.is_empty() {
        return;
    }
    show_window(cx);
    let Some(playback) = playback(cx) else {
        return;
    };
    for target in targets {
        play_orpheus_target(target, playback.clone(), cx);
    }
}

fn play_orpheus_target(target: OrpheusTarget, playback: Entity<PlaybackController>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let fetched = match target {
            OrpheusTarget::Song(id) => {
                let request = cx.update(|cx| {
                    let api = MusicApi::global(cx);
                    api.runtime
                        .spawn(MusicApi::song_detail(api.client.clone(), id))
                });
                request
                    .await
                    .unwrap_or_else(|_| Err("歌曲详情请求任务失败".into()))
                    .map(|song| vec![song])
            }
            OrpheusTarget::Playlist(id) => {
                let request = cx.update(|cx| {
                    let api = MusicApi::global(cx);
                    api.runtime
                        .spawn(MusicApi::playlist(api.client.clone(), id))
                });
                request
                    .await
                    .unwrap_or_else(|_| Err("歌单请求任务失败".into()))
                    .map(|(_, songs)| songs)
            }
        };
        let songs = match fetched {
            Ok(songs) => songs,
            Err(error) => {
                log::warn!("打开网页唤起的内容失败：{error}");
                return;
            }
        };
        playback.update(cx, |playback, cx| match target {
            OrpheusTarget::Song(id) => playback.play_list(0, songs, id, cx),
            OrpheusTarget::Playlist(id) => playback.play_list_from_start(id, songs, cx),
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::{BASE64, OrpheusTarget, parse_orpheus_url};
    use base64::Engine as _;

    #[test]
    fn parses_song_url_from_web_page() {
        let url = "orpheus://eyJ0eXBlIjoic29uZyIsImlkIjoiMjE5NDgwNzciLCJjbWQiOiJwbGF5In0=";
        assert_eq!(parse_orpheus_url(url), Some(OrpheusTarget::Song(21948077)));
    }

    #[test]
    fn parses_playlist_and_tolerates_missing_padding() {
        let url = "orpheus://eyJ0eXBlIjoicGxheWxpc3QiLCJpZCI6IjM3Nzg2NzgiLCJjbWQiOiJwbGF5In0";
        assert_eq!(
            parse_orpheus_url(url),
            Some(OrpheusTarget::Playlist(3778678))
        );
    }

    #[test]
    fn rejects_unrelated_payloads() {
        assert_eq!(parse_orpheus_url("orpheus://aGVsbG8="), None);
        assert_eq!(parse_orpheus_url("https://music.163.com/song?id=1"), None);
        assert_eq!(parse_orpheus_url("orpheus://"), None);
        let encoded = BASE64.encode(br#"{"type":"album","id":"1"}"#);
        assert_eq!(parse_orpheus_url(&format!("orpheus://{encoded}")), None);
    }
}
