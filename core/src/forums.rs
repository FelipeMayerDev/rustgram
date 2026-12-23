//! Forum (topics) support for megagroups with topics enabled.

use grammers_client::peer::Peer;
use grammers_client::tl;
use serde::Serialize;

use crate::chats::{self, resolve_peer};
use crate::error::UiError;
use crate::tg::Telegram;

/// One forum topic, as shown in the topics list.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForumTopicRow {
    pub id: i32,
    pub title: String,
    pub icon_color: i32,
    pub icon_emoji_id: Option<i64>,
    pub pinned: bool,
    pub closed: bool,
    pub unread_count: i32,
    pub top_message: i32,
    pub draft: Option<crate::store::chats::CloudDraft>,
}

/// The topics of one forum peer: whether the peer is a forum at all, the
/// server-reported total and the first page of topics (pinned first).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForumTopicsPage {
    pub forum: bool,
    pub count: i32,
    pub topics: Vec<ForumTopicRow>,
    pub next_offset_topic: i32,
    pub has_more: bool,
}

pub fn merge_topic_pages(mut current: ForumTopicsPage, next: ForumTopicsPage) -> ForumTopicsPage {
    if !next.forum { return current; }
    let mut seen: std::collections::HashSet<i32> = current.topics.iter().map(|row| row.id).collect();
    current.topics.extend(next.topics.into_iter().filter(|row| seen.insert(row.id)));
    current.count = next.count;
    current.next_offset_topic = next.next_offset_topic;
    current.has_more = next.has_more;
    current
}

pub async fn forum_topics(tg: &Telegram, peer_id: i64) -> Result<ForumTopicsPage, UiError> {
    forum_topics_page(tg, peer_id, 0, 0).await
}

/// Loads one page of topics. `loaded` is the number of non-deleted topics
/// already shown; the server cursor is the last topic ID from that page.
pub async fn forum_topics_page(
    tg: &Telegram,
    peer_id: i64,
    offset_topic: i32,
    loaded: i32,
) -> Result<ForumTopicsPage, UiError> {
    let handles = tg.handles().await?;
    let peer_ref = resolve_peer(&handles, peer_id).await?;
    // The forum flag lives on the channel peer itself; `channelFull` has none.
    let peer = handles
        .client
        .resolve_peer(peer_ref.clone())
        .await
        .map_err(UiError::internal)?;
    let is_forum = match &peer {
        Peer::Group(group) => {
            matches!(&group.raw, tl::enums::Chat::Channel(channel) if channel.forum)
        }
        _ => false,
    };
    if !is_forum {
        return Ok(ForumTopicsPage {
            forum: false,
            count: 0,
            topics: Vec::new(),
            next_offset_topic: 0,
            has_more: false,
        });
    }
    let request = tl::functions::messages::GetForumTopics {
        peer: peer_ref.into(),
        q: None,
        offset_date: 0,
        offset_id: 0,
        offset_topic,
        limit: 100,
    };
    let found = handles.client.invoke(&request).await?;
    // `messages.ForumTopics` has a single constructor today; revisit when
    // Telegram ships a `NotModified`-style variant.
    let tl::enums::messages::ForumTopics::Topics(result) = found;
    let topics: Vec<_> = result
        .topics
        .into_iter()
        .filter_map(|topic| match topic {
            tl::enums::ForumTopic::Topic(topic) => Some(ForumTopicRow {
                id: topic.id,
                title: topic.title,
                icon_color: topic.icon_color,
                icon_emoji_id: topic.icon_emoji_id,
                pinned: topic.pinned,
                closed: topic.closed,
                unread_count: topic.unread_count,
                top_message: topic.top_message,
                draft: topic.draft.as_ref().map(chats::cloud_draft),
            }),
            tl::enums::ForumTopic::Deleted(_) => None,
        })
        .collect();
    let next_offset_topic = topics.last().map_or(offset_topic, |topic| topic.id);
    let has_more = topic_page_has_more(loaded, result.count, topics.len(), offset_topic, next_offset_topic);
    Ok(ForumTopicsPage {
        forum: true,
        count: result.count,
        topics,
        next_offset_topic,
        has_more,
    })
}

fn topic_page_has_more(loaded: i32, count: i32, returned: usize, previous: i32, next: i32) -> bool {
    loaded.saturating_add(returned as i32) < count && next != previous
}

/// Fetches a page from one forum thread, oldest-to-newest for the UI.
/// The thread root is the topic ID, and Telegram's replies endpoint keeps the
/// request scoped to that thread on the server.
pub async fn topic_history(
    tg: &Telegram,
    peer_id: i64,
    topic_id: i32,
    before_id: Option<i32>,
    limit: usize,
) -> Result<Vec<crate::store::chats::MessageRow>, UiError> {
    if topic_id <= 0 {
        return Err(UiError::new("FORUM_TOPIC_INVALID", "invalid forum topic"));
    }
    let handles = tg.handles().await?;
    let peer_ref = resolve_peer(&handles, peer_id).await?;
    let limit = limit.clamp(1, 100) as i32;
    let found = handles.client.invoke(&tl::functions::messages::GetReplies {
        peer: peer_ref.into(),
        msg_id: topic_id,
        offset_id: before_id.unwrap_or_default(),
        offset_date: 0,
        add_offset: 0,
        limit,
        max_id: 0,
        min_id: 0,
        hash: 0,
    }).await?;
    let ids = match found {
        tl::enums::messages::Messages::Messages(messages) => messages.messages,
        tl::enums::messages::Messages::Slice(messages) => messages.messages,
        tl::enums::messages::Messages::ChannelMessages(messages) => messages.messages,
        tl::enums::messages::Messages::NotModified(_) => Vec::new(),
    }.into_iter().filter_map(|message| match message {
        tl::enums::Message::Message(message) => Some(message.id),
        tl::enums::Message::Service(message) => Some(message.id),
        tl::enums::Message::Empty(_) => None,
    }).collect::<Vec<_>>();
    let mut rows = chats::messages_by_id(tg, peer_id, &ids).await?
        .into_iter().filter_map(|(_, row)| row).collect::<Vec<_>>();
    rows.sort_by_key(|row| row.id);
    Ok(rows)
}

/// Marks only the selected forum thread read, never the main conversation.
pub async fn mark_topic_read(tg: &Telegram, peer_id: i64, topic_id: i32, read_max_id: i32) -> Result<(), UiError> {
    if crate::chats::ghost_mode() {
        return Ok(());
    }
    let handles = tg.handles().await?;
    let peer = resolve_peer(&handles, peer_id).await?;
    handles.client.invoke(&tl::functions::messages::ReadDiscussion {
        peer: (&peer).into(),
        msg_id: topic_id,
        read_max_id,
    }).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{ForumTopicRow, ForumTopicsPage, merge_topic_pages, topic_page_has_more};

    fn topic(id: i32, title: &str) -> ForumTopicRow {
        ForumTopicRow { id, title: title.into(), icon_color: 0, icon_emoji_id: None, pinned: false, closed: false, unread_count: 0, top_message: id, draft: None }
    }

    #[test]
    fn pagination_cursor_advances_and_stops_when_server_cursor_does_not() {
        assert!(topic_page_has_more(50, 125, 50, 0, 50));
        assert!(!topic_page_has_more(100, 125, 25, 50, 50));
        assert!(!topic_page_has_more(50, 125, 50, 50, 50));
    }

    #[test]
    fn page_merge_deduplicates_topics_and_keeps_cursor_for_next_page() {
        let merged = merge_topic_pages(
            ForumTopicsPage { forum: true, count: 5, topics: vec![topic(10, "A"), topic(9, "B")], next_offset_topic: 9, has_more: true },
            ForumTopicsPage { forum: true, count: 5, topics: vec![topic(9, "B atualizado"), topic(8, "C")], next_offset_topic: 8, has_more: true },
        );
        assert_eq!(merged.topics.iter().map(|row| row.id).collect::<Vec<_>>(), [10, 9, 8]);
        assert_eq!(merged.topics[1].title, "B");
        assert_eq!(merged.next_offset_topic, 8);
        assert!(merged.has_more);
    }
}
