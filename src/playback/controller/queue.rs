//! 纯播放队列数据结构：与异步加载、设备和 UI 无关，支持 `Arc` 零深拷贝落盘。

use std::collections::HashSet;
use std::sync::Arc;

use rand::seq::SliceRandom;

use super::HeartSession;
use crate::models::{AudioQualityLevel, PlayMode, Song};
use crate::persistence::PlaybackState;

#[derive(Default)]
pub(super) struct PlaybackQueue {
    /// 写时复制：播放中每 5 秒落盘只需 `Arc::clone`，不复制整份歌曲数组。
    songs: Arc<Vec<Song>>,
    /// 每个队列项在未洗牌列表中的位置；重复歌曲也有独立位置。
    order: Arc<Vec<usize>>,
    /// 当前歌曲在 `songs` 中的位置；支持重复歌曲。
    cursor: Option<usize>,
    /// 列表来源歌单，只用于显示「来自哪个歌单」。
    source: Option<u64>,
}

impl PlaybackQueue {
    pub fn songs(&self) -> &[Song] {
        &self.songs
    }

    pub fn songs_arc(&self) -> Arc<Vec<Song>> {
        Arc::clone(&self.songs)
    }

    pub fn order_arc(&self) -> Arc<Vec<usize>> {
        Arc::clone(&self.order)
    }

    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    pub fn set_cursor(&mut self, cursor: Option<usize>) {
        self.cursor = cursor;
    }

    pub fn source(&self) -> Option<u64> {
        self.source
    }

    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.songs.len()
    }

    pub fn current(&self) -> Option<Song> {
        let cursor = self.cursor?;
        self.songs.get(cursor).cloned()
    }

    pub fn set_list(
        &mut self,
        source: Option<u64>,
        songs: Vec<Song>,
        song_id: Option<u64>,
    ) -> Option<Song> {
        self.source = source;
        self.order = Arc::new((0..songs.len()).collect());
        self.songs = Arc::new(songs);
        self.cursor = song_id.and_then(|id| self.songs.iter().position(|song| song.id == id));
        self.current()
    }

    pub fn clear(&mut self) {
        self.songs = Arc::new(Vec::new());
        self.order = Arc::new(Vec::new());
        self.cursor = None;
        self.source = None;
    }

    /// 自动续播与预加载共用的规则；单曲循环复用当前音源，不另加载一份。
    pub fn next_auto(&self, mode: PlayMode) -> Option<&Song> {
        if mode.repeats_current() {
            return None;
        }
        let next = self.cursor? + 1;
        self.songs
            .get(next)
            .or_else(|| mode.wraps().then(|| self.songs.first()).flatten())
    }

    /// 手动切歌：`direction` 只取符号，`mode.wraps()` 决定能否越过两端。
    pub fn step(&mut self, direction: isize, mode: PlayMode) -> Option<Song> {
        let len = self.songs.len();
        if len == 0 {
            return None;
        }
        let cursor = self.cursor? as isize + direction.signum();
        let cursor = if mode.wraps() {
            cursor.rem_euclid(len as isize)
        } else if (0..len as isize).contains(&cursor) {
            cursor
        } else {
            return None;
        };
        self.cursor = Some(cursor as usize);
        self.current()
    }

    /// 调整队列顺序但保留当前具体队列项。
    pub fn apply_mode(&mut self, mode: PlayMode) {
        let current = self
            .cursor
            .and_then(|cursor| self.order.get(cursor).copied());
        let order_mut = Arc::make_mut(&mut self.order);
        let songs_mut = Arc::make_mut(&mut self.songs);
        let mut entries: Vec<_> = order_mut.drain(..).zip(songs_mut.drain(..)).collect();
        if mode.shuffles() {
            entries.shuffle(&mut rand::rng());
        } else {
            entries.sort_by_key(|(order, _)| *order);
        }
        self.cursor =
            current.and_then(|current| entries.iter().position(|(order, _)| *order == current));
        (*order_mut, *songs_mut) = entries.into_iter().unzip();
    }

    pub fn insert_next(&mut self, song: Song) {
        let index = self.cursor.map_or(0, |cursor| cursor + 1);
        let order = self.cursor.map_or(0, |cursor| self.order[cursor] + 1);
        let order_mut = Arc::make_mut(&mut self.order);
        for existing in order_mut.iter_mut() {
            if *existing >= order {
                *existing += 1;
            }
        }
        Arc::make_mut(&mut self.songs).insert(index, song);
        order_mut.insert(index, order);
    }

    pub fn truncate_after_cursor(&mut self) -> Option<usize> {
        let cursor = self.cursor?;
        Arc::make_mut(&mut self.songs).truncate(cursor + 1);
        Some(cursor)
    }

    pub fn reset_order(&mut self) {
        self.order = Arc::new((0..self.songs.len()).collect());
    }

    pub fn append_heart_songs(
        &mut self,
        songs: Vec<Song>,
        recent_songs: usize,
        keep_history: usize,
    ) -> bool {
        let cursor = self.cursor.unwrap_or(0);
        // 保留待播歌曲与最近听过的歌曲，远期历史可再次出现，避免红心歌单最终被全部排除。
        let mut seen: HashSet<_> = self
            .songs
            .iter()
            .skip(cursor.saturating_sub(recent_songs))
            .map(|song| song.id)
            .collect();
        let songs: Vec<_> = songs
            .into_iter()
            .filter(|song| song.id != 0 && seen.insert(song.id))
            .collect();
        if songs.is_empty() {
            return false;
        }
        let remove = cursor.saturating_sub(keep_history);
        let songs_mut = Arc::make_mut(&mut self.songs);
        songs_mut.drain(..remove);
        self.cursor = Some(cursor - remove);
        songs_mut.extend(songs);
        self.reset_order();
        true
    }

    pub fn restore(
        &mut self,
        cache: PlaybackState,
    ) -> (PlayMode, AudioQualityLevel, Option<HeartSession>) {
        let cursor = cache.queue_cursor.filter(|&cursor| {
            cache
                .queue
                .get(cursor)
                .is_some_and(|song| song.id == cache.song_id)
        });
        let songs = Arc::try_unwrap(cache.queue).unwrap_or_else(|arc| (*arc).clone());
        let saved_order = cache.queue_order;
        self.set_list(Some(cache.playlist_id), songs, Some(cache.song_id));
        let mut sorted = (*saved_order).clone();
        sorted.sort_unstable();
        if sorted.iter().copied().eq(0..self.songs.len()) {
            self.order = saved_order;
        }
        if cursor.is_some() {
            self.cursor = cursor;
        }
        let mut mode = cache.mode;
        let heart = if let Some(session) = cache.heart
            && session.user_id != 0
            && session.playlist_id == cache.playlist_id
            && !self.songs.is_empty()
        {
            // 兼容旧缓存：旧版心动会话的 mode 是 Sequential。
            mode = PlayMode::Heart;
            self.reset_order();
            Some(session)
        } else {
            if mode == PlayMode::Heart {
                mode = PlayMode::Sequential;
            }
            None
        };
        (mode, cache.quality, heart)
    }

    #[cfg(test)]
    pub fn songs_mut_for_test(&mut self) -> &mut Vec<Song> {
        Arc::make_mut(&mut self.songs)
    }

    #[cfg(test)]
    pub fn order(&self) -> &[usize] {
        &self.order
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn queue_with(ids: &[u64], song_id: u64) -> PlaybackQueue {
        let mut queue = PlaybackQueue::default();
        let songs: Vec<Song> = ids
            .iter()
            .map(|&id| Song {
                id,
                ..Default::default()
            })
            .collect();
        queue.set_list(Some(7), songs, Some(song_id));
        queue
    }

    fn ids(queue: &PlaybackQueue) -> Vec<u64> {
        queue.songs().iter().map(|song| song.id).collect()
    }

    fn snapshot(queue: &PlaybackQueue, mode: PlayMode) -> PlaybackState {
        PlaybackState {
            playlist_id: queue.source().unwrap_or(0),
            heart: None,
            queue: queue.songs_arc(),
            queue_order: queue.order_arc(),
            song_id: queue.current().map_or(0, |song| song.id),
            queue_cursor: queue.cursor(),
            position: Duration::from_secs(9),
            mode,
            quality: AudioQualityLevel::Standard,
        }
    }

    #[test]
    fn advancing_uses_the_cursor_not_the_song_id() {
        let mut queue = queue_with(&[1, 2, 1, 3], 1);
        assert_eq!(queue.cursor(), Some(0));
        assert_eq!(queue.step(1, PlayMode::Sequential).unwrap().id, 2);
        assert_eq!(queue.step(1, PlayMode::Sequential).unwrap().id, 1);
        assert_eq!(queue.cursor(), Some(2));
    }

    #[test]
    fn replacement_cursor_and_shuffle_keep_queue_consistent() {
        let mut queue = queue_with(&[1, 2, 1, 3], 1);
        queue.step(1, PlayMode::Sequential);
        queue.step(1, PlayMode::Sequential);
        assert_eq!(queue.cursor(), Some(2));
        queue.apply_mode(PlayMode::Shuffle);
        assert_eq!(queue.songs()[queue.cursor().unwrap()].id, 1);
        queue.set_list(Some(7), vec![], None);
        assert!(queue.is_empty());
        assert_eq!(queue.cursor(), None);
        assert!(queue.step(1, PlayMode::Sequential).is_none());
    }

    #[test]
    fn manual_switching_follows_the_selected_mode() {
        let mut sequential = queue_with(&[1, 2, 3], 1);
        assert!(sequential.step(-1, PlayMode::Sequential).is_none());
        assert_eq!(sequential.step(1, PlayMode::Sequential).unwrap().id, 2);
        assert_eq!(sequential.step(1, PlayMode::Sequential).unwrap().id, 3);
        assert!(sequential.step(1, PlayMode::Sequential).is_none());

        let mut last = queue_with(&[1, 2, 3], 3);
        assert_eq!(last.step(1, PlayMode::RepeatAll).unwrap().id, 1);
        let mut first = queue_with(&[1, 2, 3], 1);
        assert_eq!(first.step(-1, PlayMode::RepeatAll).unwrap().id, 3);

        let mut repeat_one = queue_with(&[1, 2, 3], 2);
        assert_eq!(repeat_one.step(1, PlayMode::RepeatOne).unwrap().id, 3);
    }

    #[test]
    fn shuffle_rewrites_the_list_order_and_keeps_the_current_song() {
        let mut queue = queue_with(&[1, 2, 3, 4, 5], 3);
        let before = ids(&queue);
        queue.apply_mode(PlayMode::Shuffle);
        assert_eq!(queue.current().unwrap().id, 3);

        let mut played = vec![queue.current().unwrap().id];
        while played.len() < queue.len() {
            played.push(queue.step(1, PlayMode::RepeatAll).unwrap().id);
        }
        played.sort_unstable();
        assert_eq!(played, before);
    }

    #[test]
    fn shuffle_preserves_the_specific_duplicate_queue_entry() {
        let mut queue = queue_with(&[1; 8], 1);
        for (index, song) in queue.songs_mut_for_test().iter_mut().enumerate() {
            song.name = format!("版本 {index}");
            song.al.pic_url = Some(format!("https://example.com/{index}.png"));
        }
        queue.set_cursor(Some(5));
        let current = serde_json::to_value(queue.current()).unwrap();
        for _ in 0..32 {
            queue.apply_mode(PlayMode::Shuffle);
            assert_eq!(serde_json::to_value(queue.current()).unwrap(), current);
            let mut names: Vec<_> = queue.songs().iter().map(|song| song.name.clone()).collect();
            names.sort();
            assert_eq!(
                names,
                (0..8)
                    .map(|index| format!("版本 {index}"))
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn leaving_shuffle_restores_order_and_exact_current_entry_after_restore() {
        for mode in [
            PlayMode::Sequential,
            PlayMode::RepeatAll,
            PlayMode::RepeatOne,
        ] {
            let mut queue = queue_with(&[1, 2, 1, 3], 1);
            queue.songs_mut_for_test()[2].name = "第二个版本".into();
            queue.set_cursor(Some(2));
            queue.apply_mode(PlayMode::Shuffle);
            queue.insert_next(Song {
                id: 4,
                ..Default::default()
            });
            let cache = snapshot(&queue, PlayMode::Shuffle);
            let mut restored = PlaybackQueue::default();
            restored.restore(cache);
            restored.apply_mode(mode);
            assert_eq!(ids(&restored), vec![1, 2, 1, 4, 3]);
            assert_eq!(restored.cursor(), Some(2));
            assert_eq!(restored.current().unwrap().name, "第二个版本");
            assert_eq!(restored.step(1, mode).unwrap().id, 4);
        }
    }

    #[test]
    fn invalid_saved_order_falls_back_to_saved_queue_order() {
        let queue = queue_with(&[1, 2, 3], 2);
        for order in [vec![], vec![0, 0, 2], vec![0, 1, 9]] {
            let mut cache = snapshot(&queue, PlayMode::Shuffle);
            cache.queue_order = Arc::new(order);
            let mut restored = PlaybackQueue::default();
            restored.restore(cache);
            restored.apply_mode(PlayMode::Sequential);
            assert_eq!(ids(&restored), vec![1, 2, 3]);
            assert_eq!(restored.cursor(), Some(1));
        }
    }

    #[test]
    fn restoring_duplicate_songs_validates_cursor_and_falls_back_to_id() {
        let mut queue = queue_with(&[1, 2, 1, 3], 1);
        queue.songs_mut_for_test()[0].name = "第一个版本".into();
        queue.songs_mut_for_test()[2].name = "第二个版本".into();
        queue.set_cursor(Some(2));
        for (saved_cursor, expected_cursor) in [
            (Some(2), Some(2)),
            (None, Some(0)),
            (Some(1), Some(0)),
            (Some(99), Some(0)),
        ] {
            let mut cache = snapshot(&queue, PlayMode::Shuffle);
            cache.queue_cursor = saved_cursor;
            let mut restored = PlaybackQueue::default();
            let (mode, _, _) = restored.restore(cache);
            assert_eq!(restored.cursor(), expected_cursor);
            assert_eq!(mode, PlayMode::Shuffle);
            if saved_cursor == Some(2) {
                assert_eq!(restored.current().unwrap().name, "第二个版本");
                assert_eq!(restored.step(1, mode).unwrap().id, 3);
            } else {
                assert_eq!(restored.current().unwrap().name, "第一个版本");
            }
        }
        let mut cache = snapshot(&queue, PlayMode::Shuffle);
        cache.song_id = 99;
        let mut restored = PlaybackQueue::default();
        restored.restore(cache);
        assert!(restored.current().is_none());
    }

    #[test]
    fn preload_candidate_matches_automatic_queue_advance_without_moving_cursor() {
        for mode in [
            PlayMode::Sequential,
            PlayMode::RepeatOne,
            PlayMode::RepeatAll,
            PlayMode::Shuffle,
        ] {
            let mut queue = queue_with(&[1, 2, 3], 1);
            assert_eq!(
                queue.next_auto(mode).map(|song| song.id),
                if mode.repeats_current() {
                    None
                } else {
                    Some(2)
                }
            );
            assert_eq!(queue.cursor(), Some(0));
            queue.set_cursor(Some(2));
            assert_eq!(
                queue.next_auto(mode).map(|song| song.id),
                if !mode.repeats_current() && mode.wraps() {
                    Some(1)
                } else {
                    None
                }
            );
            assert_eq!(queue.cursor(), Some(2));
        }
    }
}
