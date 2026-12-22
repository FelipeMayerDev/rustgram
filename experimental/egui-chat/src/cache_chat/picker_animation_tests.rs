//! The composer picker animates by itself: no pointer event is ever sent here.

use super::*;

struct Picker {
    ctx: egui::Context,
    app: CacheChat,
    _requests: mpsc::Receiver<Request>,
    due: Arc<Mutex<Instant>>,
    started: Instant,
    /// Textures uploaded per pass: id and bytes.
    uploads: Vec<(egui::TextureId, usize)>,
}

impl Picker {
    fn new(v2: bool, tab: PickerTab) -> Self {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut app = super::tests::make_visual_v2_test_app(&ctx, v2, true);
        app.dialogs = vec![folder_fixture_dialog(7, "user", "Ana", 0, false, false, true, 0)];
        app.peer = Some(7);
        // No animated history behind the popup: the workers counted are its own.
        app.history.clear();
        app.live = true;
        app.connected = true;
        let (request, _requests) = mpsc::channel();
        app.request = request;
        app.picker.tab = tab;
        app.picker.fixture_connected = true;
        app.picker.sticker_sets = Some(vec![PickerStickerSet {
            title: Some("Pacote".into()),
            short_name: "pacote".into(),
            archived: false,
            items: (0..200)
                .map(|id| Arc::new(actions::preview_sticker(5_000 + id, "Sol")))
                .collect(),
        }]);
        app.picker_fixture_popup = true;
        let due = Arc::new(Mutex::new(Instant::now()));
        let wake = due.clone();
        ctx.set_request_repaint_callback(move |info| {
            let at = Instant::now() + info.delay.min(Duration::from_secs(60));
            let mut due = wake.lock().unwrap();
            *due = (*due).min(at);
        });
        Self { ctx, app, _requests, due, started: Instant::now(), uploads: Vec::new() }
    }

    fn pass(&mut self) -> egui::FullOutput {
        *self.due.lock().unwrap() = Instant::now() + Duration::from_secs(60);
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 900.0))),
            time: Some(self.started.elapsed().as_secs_f64()),
            ..Default::default()
        };
        let app = &mut self.app;
        let mut output = self.ctx.run_ui(input, |ui| {
            eframe::App::ui(app, ui, &mut eframe::Frame::_new_kittest());
        });
        self.uploads = std::mem::take(&mut output.textures_delta.set)
            .into_iter()
            .map(|(id, deltas)| {
                (id, deltas.iter().map(|delta| delta.image.width() * delta.image.height() * 4).sum())
            })
            .collect();
        output.textures_delta.clear();
        output
    }

    /// Runs passes only when egui asked for one, like the real event loop at
    /// 60 Hz, for `time`.
    fn run(&mut self, time: Duration, mut each: impl FnMut(&Self, Duration)) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            let due = *self.due.lock().unwrap();
            if Instant::now() < due {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            let pass = Instant::now();
            let output = self.pass();
            let _ = self.ctx.tessellate(output.shapes, output.pixels_per_point);
            let took = pass.elapsed();
            each(self, took);
            std::thread::sleep(Duration::from_micros(16_600).saturating_sub(took));
        }
    }
}

fn cpu_ms() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<&str> = stat.rsplit(')').next().unwrap().split_whitespace().collect();
    (fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()) * 10
}

/// Run alone, with `RUSTGRAM_STICKER_FIXTURE_TGS`/`_WEBM` naming a real file.
#[test]
#[ignore = "measurement"]
fn measure_open_picker() {
    for v2 in [false, true] {
        // Offline, the emoji tab is the static grid it was before.
        for (tab, animated) in [
            (PickerTab::Emoji, false),
            (PickerTab::Emoji, true),
            (PickerTab::Stickers, true),
        ] {
            let mut picker = Picker::new(v2, tab);
            picker.app.picker.fixture_connected = animated;
            picker.app.connected = animated;
            for (label, seconds) in [("open", 2), ("steady", 5)] {
                let cpu = cpu_ms();
                let mut times = Vec::new();
                let mut bytes = 0;
                let mut moving = HashSet::new();
                picker.run(Duration::from_secs(seconds), |picker, took| {
                    times.push(took.as_secs_f64() * 1000.0);
                    for (id, size) in &picker.uploads {
                        bytes += size;
                        moving.insert(*id);
                    }
                });
                times.sort_by(f64::total_cmp);
                let at = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
                println!(
                    "v2={v2} {tab:?} animated={animated} {label}: {:.0} passes/s, ui p50 {:.2} p95 {:.2} max {:.2} ms, cpu {:.1}% of a core, {} textures touched, {:.1} MB/s uploaded, workers {}",
                    times.len() as f64 / seconds as f64, at(0.5), at(0.95), at(1.0),
                    (cpu_ms() - cpu) as f64 / (seconds as f64 * 10.0),
                    moving.len(), bytes as f64 / 1e6 / seconds as f64,
                    crate::sticker_anim::active_worker_count(),
                );
            }
            crate::sticker_anim::tests::forget_players();
        }
    }
}

/// The players are process-wide: one of these tests at a time.
static ALONE: Mutex<()> = Mutex::new(());

fn use_fixture(tab: PickerTab) {
    let path = if tab == PickerTab::Stickers {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/sticker-joy.webm"))
    } else {
        let path = std::env::temp_dir().join(format!("rustgram-picker-{}.tgs", std::process::id()));
        std::fs::write(&path, crate::sticker_anim::tests::tgs_bytes()).unwrap();
        path
    };
    crate::sticker_anim::TEST_FIXTURE.set(Some(path));
    crate::sticker_anim::tests::forget_players();
}

/// How many pictures changed at least twice in `time`.
fn moving(picker: &mut Picker, time: Duration) -> usize {
    let mut changes: HashMap<egui::TextureId, usize> = HashMap::new();
    picker.run(time, |picker, _| {
        for (id, _) in &picker.uploads {
            // The font atlas is texture 0.
            if *id != egui::TextureId::default() {
                *changes.entry(*id).or_default() += 1;
            }
        }
    });
    changes.values().filter(|count| **count > 1).count()
}

/// Waits (the machine may be busy) until the whole visible grid plays.
fn wait_until_playing(picker: &mut Picker, tiles: usize) -> usize {
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        let rendered = crate::sticker_anim::perf_totals().0;
        let playing = moving(picker, Duration::from_millis(600));
        // Nothing rendered meanwhile: every visible loop is complete.
        if playing >= tiles
            && crate::sticker_anim::perf_totals().0 == rendered
            && crate::sticker_anim::active_worker_count() == 0
        {
            return playing;
        }
        assert!(Instant::now() < deadline, "only {playing} of {tiles} tiles play");
        // The six workers are process-wide: one freed by another test wakes
        // that test's window, not this one.
        picker.ctx.request_repaint();
    }
}

#[test]
fn an_open_picker_plays_every_visible_tile_without_a_pointer() {
    let _alone = ALONE.lock().unwrap_or_else(|error| error.into_inner());
    // Whole visible rows: 8 emoji of 40 px, 5 stickers of 68 px per row.
    for (v2, tab, tiles, all) in [
        (false, PickerTab::Emoji, 64, 120),
        (true, PickerTab::Emoji, 40, 80),
        (false, PickerTab::Stickers, 25, 60),
        (true, PickerTab::Stickers, 15, 40),
    ] {
        if tab == PickerTab::Stickers && !cfg!(feature = "webm-stickers") {
            continue;
        }
        use_fixture(tab);
        let mut picker = Picker::new(v2, tab);
        let playing = wait_until_playing(&mut picker, tiles);
        assert!(playing <= all, "v2={v2} {tab:?}: hidden tiles play ({playing})");

        // Closing stops everything: no frame, no repaint, no worker.
        egui::Popup::close_all(&picker.ctx);
        moving(&mut picker, Duration::from_millis(300));
        let playing = moving(&mut picker, Duration::from_millis(500));
        assert_eq!((playing, crate::sticker_anim::active_worker_count()), (0, 0), "v2={v2} {tab:?}");

        // Reopening plays from memory: nothing renders again.
        let rendered = crate::sticker_anim::perf_totals().0;
        picker.app.picker_fixture_popup = true;
        picker.ctx.request_repaint();
        let playing = moving(&mut picker, Duration::from_millis(600));
        assert!(playing >= tiles, "v2={v2} {tab:?}: {playing} tiles after reopening");
        assert_eq!(crate::sticker_anim::perf_totals().0, rendered, "v2={v2} {tab:?}");
    }
}

#[test]
fn power_saving_and_a_hidden_window_keep_the_picker_static() {
    let _alone = ALONE.lock().unwrap_or_else(|error| error.into_inner());
    for v2 in [false, true] {
        for hidden in [false, true] {
            use_fixture(PickerTab::Emoji);
            let mut picker = Picker::new(v2, PickerTab::Emoji);
            wait_until_playing(&mut picker, 40);
            picker.app.power_saving.enabled = !hidden;
            let ctx = picker.ctx.clone();
            picker.app.apply_power_settings_change(&ctx);
            picker.app.update_window_power_state(&ctx, !hidden, hidden, false);
            moving(&mut picker, Duration::from_millis(100));
            let playing = moving(&mut picker, Duration::from_millis(500));
            assert_eq!((playing, crate::sticker_anim::active_worker_count()), (0, 0), "v2={v2} hidden={hidden}");

            picker.app.power_saving.enabled = false;
            picker.app.apply_power_settings_change(&ctx);
            picker.app.update_window_power_state(&ctx, true, false, false);
            // A hidden window draws nothing, which closes the popup.
            picker.app.picker_fixture_popup = true;
            picker.ctx.request_repaint();
            assert!(moving(&mut picker, Duration::from_millis(600)) >= 40, "v2={v2}: resumes");
        }
    }
}

#[test]
fn reaction_pickers_play_without_a_pointer() {
    let _alone = ALONE.lock().unwrap_or_else(|error| error.into_inner());
    for v2 in [false, true] {
        use_fixture(PickerTab::Emoji);
        let ctx = egui::Context::default();
        let mut changes: HashMap<egui::TextureId, usize> = HashMap::new();
        let deadline = Instant::now() + Duration::from_secs(40);
        while changes.values().filter(|count| **count > 1).count() < 7 {
            assert!(Instant::now() < deadline, "v2={v2}: {changes:?}");
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let style = crate::theme::current(ui.ctx()).photo_menu;
                ui.horizontal(|ui| {
                    for emoji in ["❤", "👍", "👎", "🔥", "🥰", "👏", "😁"] {
                        if v2 {
                            photo_menu::reaction_button(ui, emoji, &[], style.reaction_size);
                        } else {
                            photo_menu::v1_pill_reaction_button(ui, emoji, &[], style, 1.0);
                        }
                    }
                });
            });
            for (id, _) in std::mem::take(&mut output.textures_delta.set) {
                if id != egui::TextureId::default() {
                    *changes.entry(id).or_default() += 1;
                }
            }
            output.textures_delta.clear();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
