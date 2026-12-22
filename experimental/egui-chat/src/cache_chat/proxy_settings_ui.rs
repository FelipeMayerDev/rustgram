use super::{CacheChat, Profile, ProxyConfig, Request};
use super::settings_text;
use eframe::egui::{self, Color32, Ui, vec2};

fn supported_proxy_kind(kind: &str) -> bool {
    matches!(kind, "socks5" | "http" | "websocket")
}

fn same_proxy_route(left: &ProxyConfig, right: &ProxyConfig) -> bool {
    left.kind == right.kind
        && left.host == right.host
        && left.port == right.port
        && left.username == right.username
        && left.password == right.password
}

pub(super) fn initial_proxy_settings(
    preferences: &crate::layout::Preferences,
    fixture: bool,
) -> (Vec<ProxyConfig>, Option<usize>) {
    if fixture {
        return (
            vec![
                ProxyConfig {
                    kind: "socks5".into(),
                    host: "socks5.preview.invalid".into(),
                    port: 1080,
                    ..Default::default()
                },
                ProxyConfig {
                    kind: "http".into(),
                    host: "http.preview.invalid".into(),
                    port: 8080,
                    ..Default::default()
                },
            ],
            Some(1),
        );
    }

    let mut entries = preferences
        .proxies
        .iter()
        .filter(|proxy| supported_proxy_kind(&proxy.kind))
        .cloned()
        .collect::<Vec<_>>();
    for proxy in &mut entries {
        proxy.enabled = false;
    }
    let core_proxy = Profile::locate()
        .ok()
        .and_then(|profile| rustgram_core::proxy::load(&profile.config));
    let active = match core_proxy {
        Some(current) if supported_proxy_kind(&current.kind) => {
            let index = entries
                .iter()
                .position(|saved| same_proxy_route(saved, &current))
                .unwrap_or_else(|| {
                    entries.push(ProxyConfig {
                        enabled: false,
                        ..current.clone()
                    });
                    entries.len() - 1
                });
            current.enabled.then_some(index)
        }
        _ => None,
    };

    (entries, active)
}

fn proxy_kind_label(kind: &str) -> &'static str {
    match kind {
        "socks5" => "SOCKS5",
        "http" => "HTTP",
        "websocket" => "WebSocket bypass",
        "mtproto" => "MTProto",
        _ => "Proxy",
    }
}

fn valid_proxy_host(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty()
        || value.chars().any(char::is_whitespace)
        || value.contains('/')
        || value.contains('\\')
    {
        return false;
    }
    let (host, bracketed) = if value.starts_with('[') && value.ends_with(']') {
        (&value[1..value.len() - 1], true)
    } else if value.contains('[') || value.contains(']') {
        return false;
    } else {
        (value, false)
    };
    if let Ok(address) = host.parse::<std::net::IpAddr>() {
        return !bracketed || address.is_ipv6();
    }
    if bracketed || host.contains(':') {
        return false;
    }
    let hostname = host.strip_suffix('.').unwrap_or(host);
    !hostname.is_empty()
        && hostname.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

impl CacheChat {
    pub(super) fn open_proxy_settings(&mut self) {
        self.settings_account = false;
        self.settings_general = false;
        self.settings_data_storage = false;
        self.settings_proxy = true;
        self.settings_notifications = false;
        self.settings_search.clear();
    }

    pub(super) fn proxy_settings_contents(&mut self, ui: &mut Ui) {
        let theme = crate::theme::current(ui.ctx());
        let colors = theme.colors;
        let mut selection = None;
        let mut remove = None;
        let mut save_draft = false;
        let mut cancel_draft = false;

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(settings_text("Proxy list", &self.language)).size(15.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !self.proxy_add_open && !self.proxy_apply_pending,
                        egui::Button::new(settings_text("＋ Add Proxy", &self.language)),
                    )
                    .clicked()
                {
                    self.proxy_add_open = true;
                    self.proxy_validation_error = None;
                    self.proxy_message = None;
                }
            });
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(
                settings_text("Select a saved proxy for new connections. Connection status is not checked here.", &self.language),
            )
            .color(colors.dialogs_text_fg),
        );
        if self.proxy_settings_fixture {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(
                    "Synthetic preview only · placeholder addresses · no network requests",
                )
                .color(colors.window_active_text_fg),
            );
        }
        if let Some((message, success)) = &self.proxy_message {
            ui.add_space(8.0);
            ui.colored_label(
                if *success {
                    colors.window_active_text_fg
                } else {
                    Color32::LIGHT_RED
                },
                message,
            );
        }
        if self.proxy_apply_pending {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(settings_text("Saving proxy settings…", &self.language));
            });
        }
        ui.add_space(14.0);

        if self.proxy_entries.is_empty() {
            egui::Frame::new()
                .fill(colors.filter_input_inactive_bg)
                .stroke(egui::Stroke::new(1.0, colors.border))
                .corner_radius(9)
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.label(settings_text("No saved proxies", &self.language));
                    ui.add_space(3.0);
                    ui.label(
                        egui::RichText::new(settings_text("Add a SOCKS5 or HTTP proxy to get started.", &self.language))
                            .color(colors.dialogs_text_fg),
                    );
                });
        }

        for (index, proxy) in self.proxy_entries.iter().enumerate() {
            let is_selected = self.active_proxy == Some(index);
            egui::Frame::new()
                .fill(colors.filter_input_inactive_bg)
                .stroke(egui::Stroke::new(
                    if is_selected { 1.5 } else { 1.0 },
                    if is_selected {
                        colors.window_active_text_fg
                    } else {
                        colors.border
                    },
                ))
                .corner_radius(9)
                .inner_margin(egui::Margin::same(13))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                egui::RichText::new(proxy_kind_label(&proxy.kind))
                                    .size(14.0)
                                    .strong(),
                            );
                            let address = if proxy.kind == "websocket" {
                                settings_text("Telegram WebSocket endpoints", &self.language)
                            } else {
                                format!("{}:{}", proxy.host, proxy.port)
                            };
                            ui.label(egui::RichText::new(address).color(colors.window_fg));
                            if !proxy.username.is_empty() {
                                ui.label(
                                    egui::RichText::new(settings_text("Authentication configured", &self.language))
                                        .small()
                                        .color(colors.dialogs_text_fg),
                                );
                            }
                            ui.label(
                                egui::RichText::new(if is_selected {
                                    settings_text("Selected · not checked", &self.language)
                                } else {
                                    settings_text("Not checked", &self.language)
                                })
                                .small()
                                .color(if is_selected {
                                    colors.window_active_text_fg
                                } else {
                                    colors.dialogs_text_fg
                                }),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(!self.proxy_apply_pending, egui::Button::new(settings_text("Remove", &self.language)))
                                .clicked()
                            {
                                remove = Some(index);
                            }
                            if !is_selected
                                && ui
                                    .add_enabled(
                                        !self.proxy_apply_pending,
                                        egui::Button::new(settings_text("Use proxy", &self.language)),
                                    )
                                    .clicked()
                            {
                                selection = Some(index);
                            }
                        });
                    });
                });
            ui.add_space(8.0);
        }

        if self.proxy_settings_fixture {
            egui::Frame::new()
                .fill(colors.filter_input_inactive_bg)
                .stroke(egui::Stroke::new(1.0, colors.border))
                .corner_radius(9)
                .inner_margin(egui::Margin::same(13))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new("MTProto").size(14.0).strong());
                            ui.label("mtproto.preview.invalid:443");
                            ui.label(
                                egui::RichText::new("Not supported by core · preview only")
                                    .small()
                                    .color(colors.dialogs_text_fg),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_enabled(false, egui::Button::new("Unsupported"));
                        });
                    });
                });
        } else {
            egui::Frame::new()
                    .fill(colors.filter_input_inactive_bg)
                    .stroke(egui::Stroke::new(1.0, colors.border))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::same(13))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new("MTProto").size(14.0).strong());
                        ui.add_space(3.0);
                        ui.label(
                            egui::RichText::new(
                                settings_text("Not supported by core yet. MTProto entries cannot be added or activated.", &self.language),
                            )
                            .color(colors.dialogs_text_fg),
                        );
                    });
        }

        if self.proxy_add_open {
            ui.add_space(12.0);
            egui::Frame::new()
                .fill(colors.filter_input_inactive_bg)
                .stroke(egui::Stroke::new(1.0, colors.border))
                .corner_radius(9)
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(settings_text("Add proxy", &self.language)).size(15.0).strong());
                    ui.add_space(10.0);
                    egui::ComboBox::from_id_salt("proxy-draft-kind")
                        .selected_text(proxy_kind_label(&self.proxy_draft_kind))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.proxy_draft_kind,
                                "socks5".into(),
                                "SOCKS5",
                            );
                            ui.selectable_value(&mut self.proxy_draft_kind, "http".into(), "HTTP");
                            ui.add_enabled_ui(false, |ui| {
                                let _ = ui.selectable_label(false, settings_text("MTProto · not supported", &self.language));
                            });
                        });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(settings_text("Host", &self.language));
                        ui.add_sized(
                            vec2((ui.available_width() - 76.0).max(120.0), 32.0),
                            egui::TextEdit::singleline(&mut self.proxy_draft_host)
                                .hint_text("proxy.example.com"),
                        );
                        ui.label(settings_text("Port", &self.language));
                        ui.add_sized(
                            vec2(72.0, 32.0),
                            egui::TextEdit::singleline(&mut self.proxy_draft_port)
                                .hint_text("1080"),
                        );
                    });
                    egui::CollapsingHeader::new(settings_text("Authentication (optional)", &self.language))
                        .id_salt("proxy-authentication")
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(settings_text("Username", &self.language));
                                ui.add_sized(
                                    vec2(ui.available_width(), 30.0),
                                    egui::TextEdit::singleline(&mut self.proxy_draft_username)
                                        .hint_text(settings_text("Username", &self.language)),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.label(settings_text("Password", &self.language));
                                ui.add_sized(
                                    vec2(ui.available_width(), 30.0),
                                    egui::TextEdit::singleline(&mut self.proxy_draft_password)
                                        .password(true)
                                        .hint_text(settings_text("Password", &self.language)),
                                );
                            });
                        });
                    if let Some(error) = &self.proxy_validation_error {
                        ui.add_space(4.0);
                        ui.colored_label(Color32::LIGHT_RED, error);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!self.proxy_apply_pending, egui::Button::new(settings_text("Save proxy", &self.language)))
                            .clicked()
                        {
                            save_draft = true;
                        }
                        if ui.button(settings_text("Cancel", &self.language)).clicked() {
                            cancel_draft = true;
                        }
                    });
                });
        }

        if self.active_proxy.is_some() {
            ui.add_space(8.0);
            let disable = egui::Button::new(settings_text("Disable proxy", &self.language));
            if ui.add_enabled(!self.proxy_apply_pending, disable).clicked() {
                selection = Some(usize::MAX);
            }
        }

        if cancel_draft {
            self.proxy_add_open = false;
            self.proxy_validation_error = None;
            self.proxy_draft_host.clear();
            self.proxy_draft_port.clear();
            self.proxy_draft_username.clear();
            self.proxy_draft_password.clear();
        }
        if save_draft {
            match self.proxy_draft_config() {
                Ok(config) => {
                    self.proxy_entries.push(config);
                    self.proxy_add_open = false;
                    self.proxy_validation_error = None;
                    self.proxy_message = Some((
                        settings_text("Proxy added to the list. Connection has not been checked.", &self.language),
                        true,
                    ));
                    self.proxy_draft_host.clear();
                    self.proxy_draft_port.clear();
                    self.proxy_draft_username.clear();
                    self.proxy_draft_password.clear();
                }
                Err(error) => self.proxy_validation_error = Some(error),
            }
        }
        if let Some(index) = remove {
            self.remove_proxy_entry(index);
        }
        if let Some(index) = selection {
            if index == usize::MAX {
                self.apply_proxy_selection(None, None);
            } else {
                self.apply_proxy_selection(Some(index), None);
            }
        }
    }

    fn proxy_draft_config(&self) -> Result<ProxyConfig, String> {
        let host = self.proxy_draft_host.trim();
        if !valid_proxy_host(host) {
            return Err(settings_text("Enter a valid host name, IPv4 address, or IPv6 address.", &self.language));
        }
        let port = self
            .proxy_draft_port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .ok_or_else(|| settings_text("Port must be a number from 1 to 65535.", &self.language))?;
        if !self.proxy_draft_password.is_empty() && self.proxy_draft_username.trim().is_empty() {
            return Err(settings_text("Enter a username when setting a password.", &self.language));
        }
        let mut config = ProxyConfig {
            enabled: true,
            kind: self.proxy_draft_kind.clone(),
            host: host.to_owned(),
            port,
            username: self.proxy_draft_username.trim().to_owned(),
            password: self.proxy_draft_password.clone(),
        };
        config
            .validate()
            .map_err(|error| match error.code.as_str() {
                "PROXY_HOST_INVALID" => {
                    settings_text("Enter a valid host name, IPv4 address, or IPv6 address.", &self.language)
                }
                "PROXY_PORT_INVALID" => settings_text("Port must be a number from 1 to 65535.", &self.language),
                _ => error.message,
            })?;
        config.enabled = false;
        Ok(config)
    }

    fn remove_proxy_entry(&mut self, index: usize) {
        if index >= self.proxy_entries.len() || self.proxy_apply_pending {
            return;
        }
        self.proxy_message = None;
        if self.proxy_settings_fixture {
            if self.active_proxy == Some(index) {
                self.finish_proxy_change(None, Some(index));
                self.proxy_message = Some((
                    "Preview entry removed. No proxy connection was made.".into(),
                    true,
                ));
            } else {
                self.proxy_entries.remove(index);
                if self.active_proxy.is_some_and(|active| active > index) {
                    self.active_proxy = self.active_proxy.map(|active| active - 1);
                }
            }
            return;
        }
        let current_matches = Profile::locate()
            .ok()
            .and_then(|profile| rustgram_core::proxy::load(&profile.config))
            .is_some_and(|current| same_proxy_route(&current, &self.proxy_entries[index]));
        if self.active_proxy == Some(index) || current_matches {
            self.apply_proxy_selection(None, Some(index));
            return;
        }
        self.proxy_entries.remove(index);
        if self.active_proxy.is_some_and(|active| active > index) {
            self.active_proxy = self.active_proxy.map(|active| active - 1);
        }
    }

    fn apply_proxy_selection(&mut self, selection: Option<usize>, remove: Option<usize>) {
        if self.proxy_apply_pending {
            return;
        }
        if let Some(index) = selection
            && index >= self.proxy_entries.len()
        {
            return;
        }
        let mut config = if selection.is_none() && remove.is_some() {
            ProxyConfig::default()
        } else {
            selection
                .and_then(|index| self.proxy_entries.get(index).cloned())
                .or_else(|| {
                    self.active_proxy
                        .and_then(|index| self.proxy_entries.get(index).cloned())
                })
                .unwrap_or_else(|| ProxyConfig {
                    kind: "socks5".into(),
                    ..Default::default()
                })
        };
        config.enabled = selection.is_some();
        if let Err(error) = config.validate() {
            self.proxy_message = Some((error.message, false));
            return;
        }
        self.proxy_message = None;
        if self.proxy_settings_fixture {
            self.finish_proxy_change(selection, remove);
            self.proxy_message = Some((
                "Preview selection only. No proxy connection was made.".into(),
                true,
            ));
        } else if self.live {
            self.proxy_apply_pending = true;
            self.proxy_pending_selection = Some(selection);
            self.proxy_pending_remove = remove;
            if self.request.send(Request::SetProxy(config)).is_err() {
                self.proxy_apply_pending = false;
                self.proxy_pending_selection = None;
                self.proxy_pending_remove = None;
                self.proxy_message = Some((settings_text("Could not save proxy settings.", &self.language), false));
            }
        } else {
            let result = Profile::locate()
                .map_err(std::io::Error::other)
                .and_then(|profile| rustgram_core::proxy::save(&profile.config, &config));
            match result {
                Ok(()) => {
                    self.finish_proxy_change(selection, remove);
                    self.proxy_message = Some((
                        if selection.is_some() {
                            settings_text("Saved for future connections. Connection was not checked.", &self.language)
                        } else {
                            settings_text("Proxy disabled. Connection was not checked.", &self.language)
                        },
                        true,
                    ));
                }
                Err(error) => {
                    self.proxy_message =
                        Some((format!("Could not save proxy settings: {error}"), false));
                }
            }
        }
    }

    pub(super) fn finish_proxy_change(&mut self, selection: Option<usize>, remove: Option<usize>) {
        self.active_proxy = selection;
        if let Some(index) = remove
            && index < self.proxy_entries.len()
        {
            self.proxy_entries.remove(index);
            if self.active_proxy.is_some_and(|active| active > index) {
                self.active_proxy = self.active_proxy.map(|active| active - 1);
            }
        }
    }
}
