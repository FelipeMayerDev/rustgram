//! Converts the native system theme supplied by eframe into a local palette mode.

pub fn mode(theme: Option<egui::Theme>) -> Option<bool> {
    theme.map(|theme| theme == egui::Theme::Dark)
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_eframe_theme_maps_dark_light_and_unknown() {
        assert_eq!(super::mode(Some(egui::Theme::Dark)), Some(true));
        assert_eq!(super::mode(Some(egui::Theme::Light)), Some(false));
        assert_eq!(super::mode(None), None);
    }
}
