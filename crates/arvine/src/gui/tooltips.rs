//! Hover tooltip views shared across menubar controls and compact Overview section headers.
use gpui::{div, prelude::*, px, AnyView, App, Context, SharedString, Window};

use crate::theme::{Radius, Space, Theme};

struct TipView {
    text: SharedString,
    shortcut: Option<SharedString>,
    theme: Theme,
}

impl Render for TipView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        div()
            .px(Space::sm())
            .py(px(3.))
            .rounded(Radius::sm())
            .bg(t.bg_dropdown())
            .shadow_lg()
            .border_1()
            .border_color(t.border_focus())
            .flex()
            .flex_row()
            .items_center()
            .gap(Space::sm())
            .child(
                div()
                    .text_xs()
                    .text_color(t.text_primary())
                    .child(self.text.clone()),
            )
            .when_some(self.shortcut.clone(), |el, sc| {
                el.child(
                    div()
                        .text_size(px(10.))
                        .text_color(t.text_muted())
                        .child(sc),
                )
            })
    }
}

/// Builder for `.tooltip(..)`: shows plain text in the app theme.
pub(super) fn tip(theme: Theme, text: String) -> impl Fn(&mut Window, &mut App) -> AnyView {
    tip_shortcut(theme, text, None)
}

/// Builder for `.tooltip(..)`: shows `text` beside an unparenthesized, muted, smaller `shortcut`.
pub(super) fn tip_shortcut(
    theme: Theme,
    text: impl Into<String>,
    shortcut: Option<String>,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_, cx| {
        let text = SharedString::from(text.clone());
        let shortcut = shortcut.clone().map(SharedString::from);
        cx.new(|_| TipView {
            text,
            shortcut,
            theme,
        })
        .into()
    }
}
