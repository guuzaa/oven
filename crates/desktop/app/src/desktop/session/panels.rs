#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Panel {
    Session,
    Providers,
    Setup,
    Models,
    Files,
    Patch,
    Trace,
}

pub(in crate::desktop) struct PanelNavigation {
    current: Panel,
    // The first entry is the panel beneath settings, followed by nested pages.
    settings_path: Vec<Panel>,
}

impl PanelNavigation {
    pub fn new(current: Panel) -> Self {
        Self {
            current,
            settings_path: Vec::new(),
        }
    }
    pub fn current(&self) -> Panel {
        self.current
    }
    pub fn in_settings(&self) -> bool {
        !self.settings_path.is_empty()
    }
    pub fn background(&self) -> Panel {
        match self.settings_path.first() {
            // A form's input entities can only be mounted in one place.
            Some(Panel::Models | Panel::Providers | Panel::Setup) => Panel::Session,
            Some(origin) => *origin,
            None => self.current,
        }
    }
    pub fn push_settings(&mut self, panel: Panel) {
        self.settings_path.push(self.current);
        self.current = panel;
    }
    // True when the settings home page should be shown again.
    pub fn back_in_settings(&mut self) -> bool {
        let Some(previous) = self.settings_path.pop() else {
            return false;
        };
        self.current = previous;
        !self.in_settings()
    }
    pub fn leave_settings(&mut self) {
        if let Some(&origin) = self.settings_path.first() {
            self.current = origin;
            self.settings_path.clear();
        }
    }
    // Return the displaced panel so the controller can release its resources.
    pub fn switch(&mut self, panel: Panel) -> Panel {
        if !matches!(panel, Panel::Providers | Panel::Models | Panel::Setup) {
            self.leave_settings();
        }
        std::mem::replace(&mut self.current, panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_back_returns_to_settings_then_restores_origin() {
        let mut nav = PanelNavigation::new(Panel::Files);
        nav.push_settings(Panel::Providers);
        nav.push_settings(Panel::Setup);
        assert_eq!(nav.background(), Panel::Files);
        assert!(!nav.back_in_settings());
        assert_eq!(nav.current(), Panel::Providers);
        assert!(nav.back_in_settings());
        assert_eq!(nav.current(), Panel::Files);
        assert!(!nav.in_settings());
    }
    #[test]
    fn close_restores_form_without_mounting_it_twice() {
        let mut nav = PanelNavigation::new(Panel::Models);
        nav.push_settings(Panel::Providers);
        nav.push_settings(Panel::Setup);
        assert_eq!(nav.background(), Panel::Session);
        nav.leave_settings();
        assert_eq!(nav.current(), Panel::Models);
        assert!(!nav.in_settings());
    }
    #[test]
    fn leaving_settings_for_session_releases_background_patch() {
        let mut nav = PanelNavigation::new(Panel::Patch);
        nav.push_settings(Panel::Models);
        assert_eq!(nav.switch(Panel::Session), Panel::Patch);
        assert_eq!(nav.current(), Panel::Session);
        assert!(!nav.in_settings());
    }
}
