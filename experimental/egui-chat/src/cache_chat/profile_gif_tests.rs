//! `@gif` in the composer, the GIF search and the profile photo viewer.

use super::*;
use rustgram_core::profile_photos::preview_photo;

struct Window {
    ctx: egui::Context,
    app: CacheChat,
    requests: mpsc::Receiver<Request>,
    time: f64,
}

impl Window {
    fn new(v2: bool) -> Self {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut app = super::tests::make_visual_v2_test_app(&ctx, v2, true);
        app.dialogs = vec![folder_fixture_dialog(7, "user", "Ana", 0, false, false, true, 0)];
        app.peer = Some(7);
        app.live = true;
        app.connected = true;
        let (request, requests) = mpsc::channel();
        app.request = request;
        Self { ctx, app, requests, time: 0.0 }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, Rect)> {
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
            events,
            time: Some(self.time),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| app.conversation(ui, false, true));
            app.profile_photo_viewer(ui.ctx());
        });
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => {
                    Some((text.galley.text().to_owned(), Rect::from_min_size(text.pos, text.galley.size())))
                }
                _ => None,
            })
            .collect()
    }

    fn key(&mut self, key: egui::Key) {
        for pressed in [true, false] {
            let modifiers = egui::Modifiers::NONE;
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
        self.frame(vec![]);
    }

    fn click(&mut self, pos: Pos2) {
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let (button, modifiers) = (egui::PointerButton::Primary, egui::Modifiers::NONE);
            self.frame(vec![egui::Event::PointerButton { pos, button, pressed, modifiers }]);
        }
        self.frame(vec![]);
    }

    fn click_text(&mut self, label: &str) {
        let texts = self.frame(vec![]);
        let at = texts.iter().find(|(text, _)| text == label).unwrap_or_else(|| panic!("no {label}: {texts:?}")).1;
        self.click(at.center());
    }
}

fn gifs(ids: std::ops::Range<i64>) -> Vec<Arc<actions::ComposerMedia>> {
    ids.map(|id| Arc::new(actions::preview_sticker(id, "gif"))).collect()
}

#[test]
fn only_a_leading_gif_bot_starts_the_inline_search() {
    for (text, query) in [
        ("@gif cats", Some("cats")),
        ("@gifs  dois gatos ", Some("dois gatos")),
        ("@GIF ", Some("")),
        ("@gif", None),
        ("@gifted cats", None),
        ("oi @gif cats", None),
    ] {
        assert_eq!(inline_gif_query(text), query, "{text}");
    }
}

#[test]
fn gif_answers_page_and_ignore_older_queries() {
    let ctx = egui::Context::default();
    let (request, requests) = mpsc::channel();
    let mut search = GifSearch::default();
    search.follow(&ctx, &request, "ca");
    assert!(matches!(requests.try_recv(), Ok(Request::SearchGifs { query, offset }) if query == "ca" && offset.is_empty()));
    // Typing on waits, and the answer to the old text is dropped.
    search.follow(&ctx, &request, "cat");
    search.follow(&ctx, &request, "cats");
    assert!(requests.try_recv().is_err());
    search.receive("ca".into(), String::new(), Ok((gifs(0..3), "3".into())));
    assert!(search.found.is_empty() && search.pending);
    std::thread::sleep(GIF_SEARCH_DELAY);
    search.follow(&ctx, &request, "cats");
    search.follow(&ctx, &request, "cats");
    assert!(matches!(requests.try_recv(), Ok(Request::SearchGifs { query, .. }) if query == "cats"));
    assert!(requests.try_recv().is_err(), "asked once");
    search.receive("cats".into(), String::new(), Ok((gifs(0..3), "3".into())));
    search.receive("cats".into(), "3".into(), Ok((gifs(2..5), "5".into())));
    assert_eq!((search.found.len(), search.next.as_str()), (5, "5"));
    // A page with nothing new ends the list.
    search.receive("cats".into(), "5".into(), Ok((gifs(2..5), "9".into())));
    assert_eq!((search.found.len(), search.next.as_str()), (5, ""));
}

#[test]
fn at_gif_searches_and_a_click_sends_in_both_layouts() {
    for v2 in [false, true] {
        let mut w = Window::new(v2);
        w.app.send_on_enter = true;
        let peer = w.app.peer.unwrap();
        w.frame(vec![]);
        w.app.composer_focus_pending = true;
        for _ in 0..3 {
            w.frame(vec![]);
        }
        w.frame(vec![egui::Event::Text("@gifs gato".into())]);
        w.frame(vec![]);
        assert!(w.requests.try_iter().any(|r| matches!(r, Request::SearchGifs { query, .. } if query == "gato")), "v2={v2}");
        w.app.picker.gifs.receive("gato".into(), String::new(), Ok((gifs(0..4), String::new())));
        // Enter keeps the search text to itself.
        w.key(egui::Key::Enter);
        assert_eq!(w.app.drafts[&peer].text, "@gifs gato");
        let area = w.ctx.memory(|m| m.area_rect(egui::Id::unique("composer-inline-gifs"))).expect("panel");
        w.click(area.min + vec2(40.0, 40.0));
        let sent = w.requests.try_iter().filter(|r| matches!(r, Request::SendPickerMedia { .. } | Request::Send { .. })).collect::<Vec<_>>();
        assert!(matches!(sent.as_slice(), [Request::SendPickerMedia { media, .. }] if media.id == 0), "v2={v2}");
        assert!(w.app.drafts.get(&peer).is_none_or(|draft| draft.text.is_empty()));

        // Escape closes the panel; the text can then be sent as it is.
        w.app.sending = None;
        w.app.composer_focus_pending = true;
        w.frame(vec![]);
        w.frame(vec![egui::Event::Text("@gif oi".into())]);
        w.frame(vec![]);
        w.key(egui::Key::Escape);
        w.key(egui::Key::Enter);
        assert!(w.requests.try_iter().any(|r| matches!(r, Request::Send { text, .. } if text == "@gif oi")), "v2={v2}");
    }
}

#[test]
fn picker_search_text_is_centered_in_its_field() {
    for v2 in [false, true] {
        let mut w = Window::new(v2);
        w.app.picker_fixture_popup = true;
        for _ in 0..3 {
            w.frame(vec![]);
        }
        let texts = w.frame(vec![]);
        let hint = texts.iter().find(|(text, _)| text == "Buscar emoji").expect("hint").1;
        // The field fills its row, so the text shares its center.
        let field = w.ctx.viewport(|v| {
            v.prev_pass.widgets.layers().flat_map(|(_, rects)| rects.iter()).filter(|r| {
                r.rect.contains(hint.center()) && r.sense.is_focusable() && r.rect.height() < 45.0
            }).map(|r| r.rect).min_by(|a, b| a.area().total_cmp(&b.area()))
        }).expect("field");
        assert!((field.center().y - hint.center().y).abs() < 2.0 && field.height() > hint.height() + 4.0, "v2={v2}: {field:?} {hint:?}");
    }
}

#[test]
fn own_profile_photos_can_be_restored_and_deleted() {
    let mut w = Window::new(false);
    let account = AccountProfile::synthetic();
    let own = account.id;
    w.app.my_account = Some(account);
    let page = |ids: std::ops::Range<i64>| ids.map(|id| preview_photo(id, 1_700_000_000)).collect::<Vec<_>>();
    w.app.open_profile_photos(own, "Eu".into(), None);
    assert!(matches!(w.requests.try_recv(), Ok(Request::ProfilePhotos { offset: 0, .. })));
    w.app.profile_photos_loaded(own, 0, Ok((page(10..13), 3)));
    assert_eq!(w.app.my_account.as_ref().unwrap().photo_id.as_deref(), Some("10"));
    // A modal measures itself on its first frame.
    w.frame(vec![]);
    let texts = w.frame(vec![]);
    assert!(texts.iter().any(|(text, _)| text == "Foto 1 de 3"), "{texts:?}");

    let more = pos2(1250.0, 768.0);
    // The current photo cannot be made the main one again.
    w.click(more);
    assert!(!w.frame(vec![]).iter().any(|(text, _)| text == "Definir como foto principal"));
    w.key(egui::Key::Escape);
    w.key(egui::Key::ArrowRight);
    w.requests.try_iter().for_each(drop);
    w.click(more);
    w.click_text("Definir como foto principal");
    assert!(w.requests.try_iter().any(|r| matches!(r, Request::SetCurrentProfilePhoto { photo, .. } if photo.id == 11)));
    w.app.profile_photo_changed(own, true, Ok(()));
    let mut photos = page(10..13);
    photos.swap(0, 1);
    w.app.profile_photos_loaded(own, 0, Ok((photos, 3)));
    assert_eq!(w.app.my_account.as_ref().unwrap().photo_id.as_deref(), Some("11"));

    // Deleting asks first.
    w.requests.try_iter().for_each(drop);
    w.click(more);
    w.click_text("Apagar foto");
    assert!(!w.requests.try_iter().any(|r| matches!(r, Request::DeleteProfilePhoto { .. })));
    w.click_text("Apagar");
    assert!(w.requests.try_iter().any(|r| matches!(r, Request::DeleteProfilePhoto { photo, current: true, .. } if photo.id == 11)));
    w.app.profile_photo_changed(own, true, Ok(()));
    w.app.profile_photos_loaded(own, 0, Ok((Vec::new(), 0)));
    assert!(w.app.profile_viewer.is_none() && w.app.my_account.as_ref().unwrap().photo_id.is_none());
}

#[test]
fn other_profiles_only_show_their_photos() {
    let mut w = Window::new(true);
    w.app.my_account = Some(AccountProfile::synthetic());
    let peer = w.app.my_account.as_ref().unwrap().id + 1;
    w.app.open_profile_photos(peer, "Ana".into(), None);
    w.app.profile_photos_loaded(peer, 0, Ok(((0..50).map(|id| preview_photo(id, 0)).collect(), 60)));
    w.frame(vec![]);
    // The bottom-right button saves nothing and opens no menu: it rotates.
    w.click(pos2(1250.0, 768.0));
    assert!(!w.frame(vec![]).iter().any(|(text, _)| text == "Apagar foto"));
    for _ in 0..45 {
        w.key(egui::Key::ArrowRight);
    }
    let pages = w.requests.try_iter().filter(|r| matches!(r, Request::ProfilePhotos { offset: 50, .. })).count();
    assert_eq!(pages, 1, "the next page is asked for once");
    w.key(egui::Key::Escape);
    assert!(w.app.profile_viewer.is_none());
}

#[test]
fn a_cursor_before_the_marker_completes_nothing() {
    for (text, cursor) in [("@ana", 0), ("oi #tag", 3), (":smile", 0), ("/start", 0), ("", 0)] {
        assert_eq!(autocomplete_token(text, (cursor, cursor)), None, "{text}");
    }
    assert_eq!(autocomplete_token("@ana", (1, 1)).unwrap().query, "");
}

#[test]
fn sticker_packs_load_ahead_and_stay_while_refreshing() {
    let mut w = Window::new(false);
    let (updates, receiver) = mpsc::channel();
    w.app.updates = receiver;
    let asked = |w: &Window| w.requests.try_iter().filter(|r| matches!(r, Request::PickerStickerSets)).count();
    let packs = || {
        (0..3)
            .map(|pack| PickerStickerSet {
                title: Some(format!("Pacote {pack}")),
                short_name: format!("pack{pack}"),
                archived: false,
                items: gifs(pack * 100..pack * 100 + 60),
            })
            .collect::<Vec<_>>()
    };
    let dialogs = w.app.dialogs.clone();
    for _ in 0..2 {
        updates.send(Update::Dialogs(Ok(dialogs.clone()))).unwrap();
        w.app.receive(&w.ctx.clone());
    }
    assert_eq!(asked(&w), 1, "asked once, before the panel opens");
    updates.send(Update::PickerStickerSets(Ok(packs()))).unwrap();
    w.app.receive(&w.ctx.clone());

    // Every icon of the bar is asked for, also of packs far below.
    w.app.picker.tab = PickerTab::Stickers;
    w.app.picker_fixture_popup = true;
    for _ in 0..4 {
        w.frame(vec![]);
    }
    let icons: HashSet<i64> = w.requests.try_iter().filter_map(|r| match r {
        Request::PickerThumbnail(asset, false) => Some(asset.id),
        _ => None,
    }).collect();
    assert!([0, 100, 200].iter().all(|id| icons.contains(id)), "{icons:?}");
    assert!(!icons.contains(&259), "tiles out of view wait");

    // Sending refreshes the recent ones without emptying the panel, and a
    // refresh that fails changes nothing.
    w.app.picker.sent_tab = Some(PickerTab::Stickers);
    let mut row = w.app.history.first().cloned().expect("fixture message");
    row.peer_id = 7;
    row.id = 900_000;
    updates.send(Update::Sent { peer: 7, reply: None, result: Ok(row) }).unwrap();
    w.app.receive(&w.ctx.clone());
    assert_eq!(asked(&w), 1);
    assert!(w.app.picker.sticker_sets.is_some());
    updates.send(Update::PickerStickerSets(Err("sem rede".into()))).unwrap();
    w.app.receive(&w.ctx.clone());
    assert_eq!(w.app.picker.sticker_sets.as_ref().map(Vec::len), Some(3));
    assert!(!w.app.picker.sets_pending && w.app.picker.pending.is_empty());
}
