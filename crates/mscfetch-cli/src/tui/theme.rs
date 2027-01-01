use ratatui::style::{Color, Modifier, Style};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub no_color: bool,
    pub cyan: Color,
    pub violet: Color,
    pub emerald: Color,
    pub amber: Color,
    pub rose: Color,
    pub muted: Color,
    pub text: Color,
    pub border: Color,
    pub border_focus: Color,
    pub highlight_bg: Color,
}

impl Theme {
    pub fn detect() -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some();
        if no_color {
            Self {
                no_color: true,
                cyan: Color::Reset,
                violet: Color::Reset,
                emerald: Color::Reset,
                amber: Color::Reset,
                rose: Color::Reset,
                muted: Color::Reset,
                text: Color::Reset,
                border: Color::Reset,
                border_focus: Color::Reset,
                highlight_bg: Color::Reset,
            }
        } else {
            Self {
                no_color: false,
                cyan: Color::Rgb(56, 189, 248),    // #38bdf8
                violet: Color::Rgb(167, 139, 250), // #a78bfa
                emerald: Color::Rgb(16, 185, 129), // #10b981
                amber: Color::Rgb(250, 204, 21),   // #facc15
                rose: Color::Rgb(244, 63, 94),     // #f43f5e
                muted: Color::Rgb(148, 163, 184),  // #94a3b8
                text: Color::Rgb(241, 245, 249),   // #f1f5f9
                border: Color::Rgb(51, 65, 85),    // #334155
                border_focus: Color::Rgb(56, 189, 248),
                highlight_bg: Color::Rgb(30, 41, 59), // #1e293b
            }
        }
    }

    pub fn title(&self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(self.cyan).add_modifier(Modifier::BOLD)
        }
    }

    pub fn accent(&self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(self.violet)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn border_style(&self, focused: bool) -> Style {
        if self.no_color {
            if focused {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            }
        } else if focused {
            Style::default().fg(self.border_focus)
        } else {
            Style::default().fg(self.border)
        }
    }

    pub fn selected_row(&self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default()
                .bg(self.highlight_bg)
                .fg(self.text)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn badge_ok(&self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(self.emerald)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn badge_warn(&self) -> Style {
        if self.no_color {
            Style::default()
        } else {
            Style::default().fg(self.amber).add_modifier(Modifier::BOLD)
        }
    }

    pub fn badge_err(&self) -> Style {
        if self.no_color {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(self.rose).add_modifier(Modifier::BOLD)
        }
    }

    pub fn muted_style(&self) -> Style {
        if self.no_color {
            Style::default()
        } else {
            Style::default().fg(self.muted)
        }
    }
}
