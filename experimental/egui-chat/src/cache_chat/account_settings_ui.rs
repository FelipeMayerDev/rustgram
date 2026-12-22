//! Settings > My Account, laid out like Telegram Desktop's page: the photo
//! with the name below it, the bio, then one row per detail. A row opens its
//! own box; the bio is edited in place.

use super::{AccountProfile, CacheChat, Request, format_account_name, media_grid, menu_scroll_area, settings_text};
use crate::{appearance, icons::Icon};
use eframe::egui::{self, Align2, Color32, Rect, Ui, pos2, vec2};

const PHOTO: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AccountEditField {
    Name,
    Username,
    Bio,
    Birthday,
}

#[derive(Clone, Debug)]
pub(super) struct MyAccountEdit {
    pub(super) field: AccountEditField,
    pub(super) value: String,
    pub(super) last_name: String,
    /// Day, month, year; year 0 keeps the year private.
    pub(super) birthday: (i32, i32, i32),
    bio_limit: usize,
    pub(super) waiting: bool,
    pub(super) error: Option<String>,
}

fn bio_limit(profile: &AccountProfile) -> usize {
    if profile.premium { 140 } else { 70 }
}

/// Reads the peer info's "dd.mm" or "dd.mm.yyyy".
fn parse_birthday(text: &str) -> Option<(i32, i32, i32)> {
    let mut parts = text.split('.').map(|part| part.parse().ok());
    Some((parts.next()??, parts.next()??, parts.next().flatten().unwrap_or(0)))
}

pub(super) fn birthday_text((day, month, year): (i32, i32, Option<i32>)) -> String {
    match year {
        Some(year) => format!("{day:02}.{month:02}.{year}"),
        None => format!("{day:02}.{month:02}"),
    }
}

/// Center square of an image file, as the JPEG Telegram takes for a profile photo.
// ponytail: no crop box; add one when the center square is not enough.
pub(super) fn square_photo(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use image::ImageDecoder;
    let read = || -> image::ImageResult<image::DynamicImage> {
        let mut decoder =
            image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?.into_decoder()?;
        let orientation = decoder.orientation()?;
        let mut photo = image::DynamicImage::from_decoder(decoder)?;
        photo.apply_orientation(orientation);
        Ok(photo)
    };
    let photo = read().map_err(|_| "This file is not an image Rustgram can read.".to_owned())?;
    let side = photo.width().min(photo.height());
    let photo = photo.crop_imm((photo.width() - side) / 2, (photo.height() - side) / 2, side, side);
    // Telegram refuses photos that are too small.
    let size = side.clamp(320, 1280);
    let photo = photo.resize_exact(size, size, image::imageops::FilterType::Triangle).into_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&photo)
        .map_err(|error| error.to_string())?;
    Ok(jpeg)
}

impl MyAccountEdit {
    pub(super) fn for_field(field: AccountEditField, profile: &AccountProfile) -> Self {
        Self {
            field,
            value: match field {
                AccountEditField::Name => profile.first_name.clone(),
                AccountEditField::Username => profile.username.clone().unwrap_or_default(),
                AccountEditField::Bio => profile.bio.clone().unwrap_or_default(),
                AccountEditField::Birthday => String::new(),
            },
            last_name: profile.last_name.clone(),
            birthday: profile.birthday.as_deref().and_then(parse_birthday).unwrap_or((1, 1, 0)),
            bio_limit: bio_limit(profile),
            waiting: false,
            error: None,
        }
    }

    fn username(&self) -> &str {
        self.value.trim().trim_start_matches('@')
    }

    pub(super) fn has_changes(&self, profile: &AccountProfile) -> bool {
        match self.field {
            AccountEditField::Name => {
                self.value.trim() != profile.first_name.trim()
                    || self.last_name.trim() != profile.last_name.trim()
            }
            AccountEditField::Username => self.username() != profile.username.as_deref().unwrap_or(""),
            AccountEditField::Bio => self.value.trim() != profile.bio.as_deref().unwrap_or("").trim(),
            AccountEditField::Birthday => {
                profile.birthday.as_deref().and_then(parse_birthday) != Some(self.birthday)
            }
        }
    }

    pub(super) fn validation_error(&self) -> Option<&'static str> {
        match self.field {
            AccountEditField::Name => {
                if self.value.trim().is_empty() {
                    Some("First name cannot be empty.")
                } else if self.value.trim().chars().count() > 64 {
                    Some("First name can be at most 64 characters.")
                } else if self.last_name.trim().chars().count() > 64 {
                    Some("Last name can be at most 64 characters.")
                } else {
                    None
                }
            }
            AccountEditField::Username => {
                let name = self.username();
                let valid = name.is_empty()
                    || (5..=32).contains(&name.len())
                        && name.as_bytes()[0].is_ascii_alphabetic()
                        && !name.ends_with('_')
                        && !name.contains("__")
                        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
                (!valid).then_some("Use 5–32 letters, numbers, or underscores, starting with a letter.")
            }
            AccountEditField::Bio => (self.value.trim().chars().count() > self.bio_limit)
                .then_some("Bio is longer than your account allows."),
            AccountEditField::Birthday => {
                let (day, month, year) = self.birthday;
                // Without a year, February 29 is a valid date.
                let year = if year == 0 { 2000 } else { year };
                let date = chrono::NaiveDate::from_ymd_opt(year, month as u32, day as u32);
                date.is_none_or(|date| date > chrono::Local::now().date_naive())
                    .then_some("This date does not exist.")
            }
        }
    }

    pub(super) fn to_request(&self) -> Request {
        let (mut first_name, mut last_name, mut bio, mut username) = (None, None, None, None);
        match self.field {
            AccountEditField::Name => {
                first_name = Some(self.value.trim().to_owned());
                last_name = Some(self.last_name.trim().to_owned());
            }
            AccountEditField::Username => username = Some(self.username().to_owned()),
            AccountEditField::Bio => bio = Some(self.value.trim().to_owned()),
            AccountEditField::Birthday => {
                let (day, month, year) = self.birthday;
                return Request::SetAccountBirthday(Some((day, month, (year != 0).then_some(year))));
            }
        }
        Request::UpdateAccountProfile { first_name, last_name, bio, username }
    }
}

/// tdesktop's settings button: icon, label and the value at the right.
fn detail_row(ui: &mut Ui, id: &'static str, icon: Icon, label: &str, value: &str, enabled: bool) -> egui::Response {
    let response = super::drawer_row(ui, id, icon, label, enabled, None, false, 1.0, None);
    let rect = response.rect;
    let font = appearance::themed_font(ui.ctx(), appearance::STYLE_MENU);
    let label_width = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE).size().x;
    let color = crate::theme::current(ui.ctx()).colors.window_active_text_fg;
    let mut job = egui::text::LayoutJob::simple_singleline(value.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - label_width - 77.0).max(0.0));
    let galley = ui.painter().layout_job(job);
    let at = pos2(rect.right() - 13.0 - galley.size().x, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(at, galley, color);
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

impl CacheChat {
    pub(super) fn account_edit_failed(&mut self, error: String) {
        if let Some(edit) = self.my_account_edit.as_mut() {
            edit.waiting = false;
            edit.error = Some(error.clone());
        }
        self.notify(settings_text(&error, &self.language));
    }

    /// Sends the open edit. One without changes just closes; an invalid one stays.
    pub(super) fn submit_account_edit(&mut self) {
        let (Some(edit), Some(profile)) = (self.my_account_edit.as_mut(), self.my_account.as_ref()) else {
            return;
        };
        if edit.waiting || edit.validation_error().is_some() {
            return;
        }
        if !edit.has_changes(profile) {
            self.my_account_edit = None;
        } else if self.my_account_fixture || !self.live || !self.connected {
            edit.error = Some("Connect to Telegram to save changes.".into());
        } else {
            match self.request.send(edit.to_request()) {
                Ok(()) => {
                    edit.waiting = true;
                    edit.error = None;
                }
                Err(error) => edit.error = Some(error.to_string()),
            }
        }
    }

    pub(super) fn account_page(
        &mut self,
        ui: &mut Ui,
        profile: Option<&AccountProfile>,
        avatar: Option<&egui::TextureHandle>,
    ) {
        let theme = crate::theme::current(ui.ctx());
        let colors = theme.colors;
        let language = self.language.clone();
        let tr = |source: &str| settings_text(source, &language);
        let Some(profile) = profile else {
            if let Some(error) = self.my_account_error.clone() {
                ui.strong(tr("Could not load account details"));
                ui.add_space(4.0);
                ui.label(egui::RichText::new(tr(&error)).color(colors.dialogs_text_fg));
                ui.add_space(12.0);
                if ui.button(tr("Retry")).clicked() {
                    self.my_account_requested = false;
                    self.my_account_error = None;
                }
            } else if self.connected {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("Loading account details…"));
                });
            } else {
                ui.label(egui::RichText::new(tr("Sign in to view your account details.")).color(colors.dialogs_text_fg));
            }
            return;
        };
        let busy = self.my_account_edit.as_ref().is_some_and(|edit| edit.waiting);
        let radius = if crate::theme::is_visual_v2(ui.ctx()) { 18 } else { 10 };
        let card = || egui::Frame::new().fill(colors.window_bg).corner_radius(radius);
        let about = |ui: &mut Ui, text: &str| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.add(egui::Label::new(egui::RichText::new(tr(text)).small().color(colors.window_sub_text_fg)).wrap());
            });
            ui.add_space(14.0);
        };
        menu_scroll_area(ui)
            .id_salt("settings-account-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.account_cover(ui, profile, avatar);

                card().inner_margin(egui::Margin::symmetric(14, 12)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let limit = bio_limit(profile);
                    let editing = self.my_account_edit.as_ref().filter(|edit| edit.field == AccountEditField::Bio);
                    let mut bio = editing.map_or_else(
                        || profile.bio.clone().unwrap_or_default(),
                        |edit| edit.value.clone(),
                    );
                    let error = editing.and_then(|edit| edit.error.clone().or(edit.validation_error().map(str::to_owned)));
                    let left = limit as i64 - bio.chars().count() as i64;
                    let (field, enter) = ui.horizontal_top(|ui| {
                        let field = ui.add_enabled(
                            !busy,
                            egui::TextEdit::multiline(&mut bio)
                                .id_salt("account-bio")
                                .frame(egui::Frame::NONE)
                                .hint_text(tr("Bio"))
                                .desired_rows(1)
                                .return_key(None)
                                .desired_width(ui.available_width() - 40.0),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            let color = if left < 0 { colors.attention_button_fg } else { colors.window_sub_text_fg };
                            ui.label(egui::RichText::new(left.to_string()).color(color));
                        });
                        let enter = field.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                        (field, enter)
                    }).inner;
                    if field.changed() {
                        let mut edit = MyAccountEdit::for_field(AccountEditField::Bio, profile);
                        // A pasted line break would be refused by the server.
                        edit.value = bio.replace(['\n', '\r'], " ");
                        self.my_account_edit = Some(edit);
                    }
                    if let Some(error) = error {
                        ui.add_space(6.0);
                        ui.colored_label(colors.attention_button_fg, tr(&error));
                    }
                    if (enter || field.lost_focus())
                        && self.my_account_edit.as_ref().is_some_and(|edit| edit.field == AccountEditField::Bio)
                    {
                        self.submit_account_edit();
                    }
                });
                about(ui, "Any details such as age, occupation or city.\nExample: 23 y.o. designer from San Francisco");

                let name = format_account_name(&profile.first_name, &profile.last_name);
                let phone = profile.phone.as_deref().filter(|phone| !phone.trim().is_empty()).map(|phone| {
                    if phone.starts_with('+') { phone.to_owned() } else { format!("+{phone}") }
                });
                let username = profile.username.as_deref().map(|username| format!("@{username}"));
                let rows = [
                    ("account-name", Icon::Contact, "Name", Some(name), "Not set", "Copy name", Some(AccountEditField::Name)),
                    // Changing the number is not supported; the row copies it.
                    ("account-phone", Icon::Call, "Phone number", phone, "Not set", "Copy phone number", None),
                    ("account-username", Icon::MentionAt, "Username", username, "Add username", "Copy username", Some(AccountEditField::Username)),
                ];
                card().inner_margin(egui::Margin::symmetric(4, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (id, icon, label, value, empty, copy, field) in rows {
                        let shown = value.clone().unwrap_or_else(|| tr(empty));
                        let row = detail_row(ui, id, icon, &tr(label), &shown, !busy);
                        let mut copied = row.clicked() && field.is_none();
                        if row.clicked() && let Some(field) = field {
                            self.my_account_edit = Some(MyAccountEdit::for_field(field, profile));
                        }
                        if value.is_some() {
                            row.context_menu(|ui| {
                                if ui.button(tr(copy)).clicked() {
                                    copied = true;
                                    ui.close();
                                }
                            });
                        }
                        if copied && let Some(value) = value {
                            ui.ctx().copy_text(value);
                            self.notify(tr("Copied to clipboard."));
                        }
                    }
                });
                about(ui, "Username lets people contact you on Telegram without needing your phone number.");

                card().inner_margin(egui::Margin::symmetric(4, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let shown = profile.birthday.clone().unwrap_or_else(|| tr("Add"));
                    if detail_row(ui, "account-birthday", Icon::Birthday, &tr("Date of Birth"), &shown, !busy).clicked() {
                        self.my_account_edit = Some(MyAccountEdit::for_field(AccountEditField::Birthday, profile));
                    }
                });
                about(ui, "Choose who can see your birthday in Privacy & Security.");
            });
    }

    /// The photo with its camera button, the name and the online status, centered.
    fn account_cover(&mut self, ui: &mut Ui, profile: &AccountProfile, avatar: Option<&egui::TextureHandle>) {
        let colors = crate::theme::current(ui.ctx()).colors;
        let (cover, _) = ui.allocate_exact_size(vec2(ui.available_width(), PHOTO + 74.0), egui::Sense::hover());
        let photo = Rect::from_center_size(pos2(cover.center().x, cover.top() + PHOTO * 0.5), vec2(PHOTO, PHOTO));
        match avatar {
            Some(avatar) => egui::Image::new((avatar.id(), photo.size())).corner_radius((PHOTO * 0.5) as u8).paint_at(ui, photo),
            None => appearance::draw_initials_avatar(ui.painter(), photo.center(), PHOTO * 0.5, profile.id, &profile.name),
        }
        let button = Rect::from_center_size(photo.right_bottom() - vec2(16.0, 16.0), vec2(34.0, 34.0));
        let enabled = self.live && self.connected && !self.my_account_fixture && !self.my_account_photo_busy;
        let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
        let label = settings_text("Change photo", &self.language);
        let response = ui.interact(button.union(photo), ui.id().with("account-photo"), sense).on_hover_text(&label);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, &label));
        let painter = ui.painter();
        painter.circle_filled(button.center(), 19.0, colors.filter_input_inactive_bg);
        painter.circle_filled(button.center(), 16.0, colors.active_button_bg);
        if self.my_account_photo_busy {
            egui::Spinner::new().color(colors.active_button_fg).paint_at(ui, button.shrink(9.0));
        } else {
            crate::icons::draw(painter, button.center(), Icon::Camera, 18.0, colors.active_button_fg);
        }
        if enabled && response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            self.my_account_photo_busy = self.request.send(Request::SetAccountPhoto).is_ok();
        }
        let mut job = egui::text::LayoutJob::simple_singleline(
            profile.name.clone(),
            appearance::themed_font(ui.ctx(), appearance::STYLE_HEADING),
            colors.window_fg,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(cover.width());
        let name = ui.painter().layout_job(job);
        ui.painter().galley(pos2(cover.center().x - name.size().x * 0.5, photo.bottom() + 12.0), name, colors.window_fg);
        let (status, color) = if self.connected || self.my_account_fixture {
            ("online", colors.window_active_text_fg)
        } else {
            ("connecting…", colors.window_sub_text_fg)
        };
        ui.painter().text(
            pos2(cover.center().x, photo.bottom() + 46.0),
            Align2::CENTER_CENTER,
            settings_text(status, &self.language),
            appearance::themed_font(ui.ctx(), appearance::STYLE_SMALL),
            color,
        );
    }

    /// The box a row of the page opens: name, username or date of birth.
    pub(super) fn account_edit_box(&mut self, ctx: &egui::Context) {
        let language = self.language.clone();
        let tr = |source: &str| settings_text(source, &language);
        let colors = crate::theme::current(ctx).colors;
        let had_birthday = self.my_account.as_ref().is_some_and(|profile| profile.birthday.is_some());
        let Some(edit) = self.my_account_edit.as_mut().filter(|edit| edit.field != AccountEditField::Bio) else {
            return;
        };
        let (mut save, mut cancel, mut remove) = (false, false, false);
        let opened = egui::Id::unique("account-edit-opened");
        let field = edit.field;
        let first_frame = ctx.data_mut(|data| data.get_temp_mut_or_default::<Option<AccountEditField>>(opened).replace(field)) != Some(field);
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(18);
        let modal = egui::Modal::new(egui::Id::unique("account-edit-box")).frame(frame).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading(tr(match field {
                AccountEditField::Name => "Edit your name",
                AccountEditField::Username => "Username",
                _ => "Date of Birth",
            }));
            ui.add_space(12.0);
            let line = |ui: &mut Ui, value: &mut String, hint: &str, limit: usize| {
                let field = ui.add(
                    egui::TextEdit::singleline(value)
                        .hint_text(hint)
                        .char_limit(limit)
                        .margin(egui::Margin::symmetric(8, 6))
                        .desired_width(f32::INFINITY),
                );
                (field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)), field)
            };
            ui.add_enabled_ui(!edit.waiting, |ui| match field {
                AccountEditField::Name => {
                    let (enter, first) = line(ui, &mut edit.value, &tr("First name"), 64);
                    ui.add_space(8.0);
                    let (enter_last, _) = line(ui, &mut edit.last_name, &tr("Last name"), 64);
                    save = enter || enter_last;
                    if first_frame { first.request_focus(); }
                }
                AccountEditField::Username => {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("@").color(colors.window_sub_text_fg));
                        let (enter, name) = line(ui, &mut edit.value, "username", 33);
                        save = enter;
                        if first_frame { name.request_focus(); }
                    });
                    ui.add_space(10.0);
                    for text in [
                        "Username lets people contact you on Telegram without needing your phone number.",
                        "You can use a–z, 0–9 and underscores.\nMinimum length is 5 characters.",
                    ] {
                        ui.label(egui::RichText::new(tr(text)).small().color(colors.window_sub_text_fg));
                        ui.add_space(6.0);
                    }
                }
                _ => {
                    let (day, month, year) = &mut edit.birthday;
                    let month_name = |month: i32| {
                        if crate::rich_text::language_is_english(&language) {
                            ["January", "February", "March", "April", "May", "June", "July", "August",
                                "September", "October", "November", "December"][(month.clamp(1, 12) - 1) as usize]
                        } else {
                            media_grid::month_name(month as u32)
                        }
                    };
                    let this_year = chrono::Datelike::year(&chrono::Local::now());
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("birthday-day").width(60.0).selected_text(day.to_string()).show_ui(ui, |ui| {
                            for value in 1..=31 { ui.selectable_value(day, value, value.to_string()); }
                        }).response.on_hover_text(tr("Day"));
                        egui::ComboBox::from_id_salt("birthday-month").width(110.0).selected_text(month_name(*month)).show_ui(ui, |ui| {
                            for value in 1..=12 { ui.selectable_value(month, value, month_name(value)); }
                        }).response.on_hover_text(tr("Month"));
                        let year_text = |year: i32| if year == 0 { "—".to_owned() } else { year.to_string() };
                        egui::ComboBox::from_id_salt("birthday-year").width(70.0).selected_text(year_text(*year)).show_ui(ui, |ui| {
                            for value in std::iter::once(0).chain((this_year - 130..=this_year).rev()) {
                                ui.selectable_value(year, value, year_text(value));
                            }
                        }).response.on_hover_text(tr("Year"));
                    });
                }
            });
            let error = edit.validation_error().map(str::to_owned).or(edit.error.clone());
            if let Some(error) = &error {
                ui.add_space(6.0);
                ui.colored_label(colors.attention_button_fg, tr(error));
            }
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = tr(if edit.waiting { "Saving…" } else { "Save" });
                let button = egui::Button::new(egui::RichText::new(label).color(colors.active_button_fg)).fill(colors.active_button_bg);
                save |= ui.add_enabled(!edit.waiting && edit.validation_error().is_none(), button).clicked();
                cancel = ui.button(tr("Cancel")).clicked();
                if field == AccountEditField::Birthday && had_birthday {
                    remove = ui.add_enabled(!edit.waiting, egui::Button::new(tr("Remove"))).clicked();
                }
            });
        });
        if save {
            self.submit_account_edit();
        } else if remove && self.request.send(Request::SetAccountBirthday(None)).is_ok() {
            edit.waiting = true;
        } else if (cancel || modal.should_close()) && !edit.waiting {
            self.my_account_edit = None;
        }
        if self.my_account_edit.is_none() {
            ctx.data_mut(|data| data.remove_temp::<Option<AccountEditField>>(opened));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_validate_and_track_changes() {
        let mut profile = AccountProfile::synthetic();
        let edit = |field, profile: &AccountProfile| MyAccountEdit::for_field(field, profile);

        let mut name = edit(AccountEditField::Name, &profile);
        assert!(!name.has_changes(&profile));
        name.value = "   ".into();
        assert!(name.validation_error().is_some());
        name.value = " Jordan ".into();
        name.last_name.clear();
        assert!(name.validation_error().is_none() && name.has_changes(&profile));
        assert!(matches!(name.to_request(), Request::UpdateAccountProfile {
            first_name: Some(first), last_name: Some(last), bio: None, username: None,
        } if first == "Jordan" && last.is_empty()));

        let mut username = edit(AccountEditField::Username, &profile);
        username.value = "@alex_sample_demo".into();
        assert!(!username.has_changes(&profile));
        for (value, valid) in [("123", false), ("1abcde", false), ("abc__de", false), ("abcde_", false), ("New_Handle", true), ("", true)] {
            username.value = value.into();
            assert_eq!(username.validation_error().is_none(), valid, "{value}");
        }

        profile.premium = false;
        let mut bio = edit(AccountEditField::Bio, &profile);
        bio.value = "a".repeat(71);
        assert!(bio.validation_error().is_some());
        profile.premium = true;
        let mut bio = edit(AccountEditField::Bio, &profile);
        bio.value = "a".repeat(140);
        assert!(bio.validation_error().is_none());

        profile.birthday = Some("29.02".into());
        let mut birthday = edit(AccountEditField::Birthday, &profile);
        assert_eq!(birthday.birthday, (29, 2, 0));
        assert!(birthday.validation_error().is_none() && !birthday.has_changes(&profile));
        birthday.birthday.2 = 2001;
        assert!(birthday.validation_error().is_some());
        birthday.birthday = (5, 3, 1990);
        assert!(matches!(birthday.to_request(), Request::SetAccountBirthday(Some((5, 3, Some(1990))))));
        assert_eq!(parse_birthday(&birthday_text((5, 3, Some(1990)))), Some((5, 3, 1990)));
    }

    #[test]
    fn a_profile_photo_is_the_center_square() {
        // Red, green, blue thirds: only the green middle stays.
        let wide = image::RgbImage::from_fn(1200, 400, |x, _| image::Rgb(match x / 400 {
            0 => [255, 0, 0],
            1 => [0, 255, 0],
            _ => [0, 0, 255],
        }));
        let mut png = Vec::new();
        image::DynamicImage::from(wide).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let photo = image::load_from_memory(&square_photo(&png).unwrap()).unwrap().into_rgb8();
        assert_eq!(photo.dimensions(), (400, 400));
        for x in [20, 200, 380] {
            let [red, green, blue] = photo.get_pixel(x, 200).0;
            assert!(green > 200 && red < 60 && blue < 60, "{x}: {red} {green} {blue}");
        }
        assert!(square_photo(b"not an image").is_err());
    }
}
