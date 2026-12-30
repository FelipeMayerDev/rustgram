//! Everything Rustgram does that does not depend on a window toolkit: the
//! MTProto connection and login (grammers), the SQLite cache, chats,
//! messages, media and live updates. The native window (`native/`) is a thin
//! front end over this crate.

pub mod actions;
pub mod chats;
pub mod chatlists;
pub mod config;
pub mod error;
pub mod forums;
pub mod groups;
pub mod i18n;
pub mod login;
pub mod markdown;
pub mod markup;
pub mod media;
pub mod map;
pub mod mem;
pub mod prefetch;
pub mod profile_photos;
pub mod proxy;
mod proxy_http;
mod proxy_ws;
pub mod privacy;
pub mod saved_messages;
pub mod service;
pub mod store;
pub mod tg;
pub mod timing;
pub mod themes;
pub mod update;
pub mod updates;
pub mod voice_call;
pub mod vault;
pub mod wallpapers;
