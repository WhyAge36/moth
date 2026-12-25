//! The compose window: one per message being written.

use iced::font::Weight;
use iced::keyboard::{Key, key::Named};
use iced::widget::{
    button, column, container, mouse_area, row, rule, space, text, text_editor, text_input,
};
use iced::{Alignment, Element, Length, Size, window};
use moth_core::send::Draft;

use crate::{Msg, style};

pub struct Composer {
    pub draft: Draft,
    pub body: text_editor::Content,
    pub show_cc: bool,
    pub sending: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Field {
    To(String),
    Cc(String),
    Subject(String),
    Body(text_editor::Action),
}

impl Composer {
    pub fn new(draft: Draft) -> Self {
        Self {
            body: text_editor::Content::with_text(&draft.body),
            show_cc: !draft.cc.is_empty(),
            draft,
            sending: false,
            error: None,
        }
    }

    pub fn edit(&mut self, field: Field) {
        match field {
            Field::To(v) => self.draft.to = v,
            Field::Cc(v) => self.draft.cc = v,
            Field::Subject(v) => self.draft.subject = v,
            Field::Body(action) => self.body.perform(action),
        }
        self.error = None;
    }

    /// The draft with the current body text.
    pub fn draft(&self) -> Draft {
        Draft {
            body: self.body.text(),
            ..self.draft.clone()
        }
    }

    /// Which field gets the cursor when the window opens: the body for a
    /// reply (the recipient is already filled in), else the recipient.
    pub fn first_field(&self, id: window::Id) -> String {
        if self.draft.to.is_empty() {
            field_id(id, "to")
        } else {
            field_id(id, "body")
        }
    }

    pub fn view(&self, id: window::Id, can_switch_account: bool) -> Element<'_, Msg> {
        let from = button(
            text(format!("From {}", self.draft.account))
                .size(13)
                .font(style::text(Weight::Semibold))
                .color(style::MUTED),
        )
        .padding([4, 8])
        .style(style::ghost)
        .on_press_maybe(can_switch_account.then_some(Msg::ComposerAccount(id)));

        let send = button(
            row![
                crate::icons::Icon::Sent.view(14.0, style::WINDOW),
                text(if self.sending { "Sending" } else { "Send" })
                    .size(13)
                    .font(style::text(Weight::Bold))
                    .color(style::WINDOW),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([5, 12])
        .style(style::primary)
        .on_press_maybe((!self.sending).then_some(Msg::Send(id)));

        let top = mouse_area(
            row![from, space::horizontal(), send]
                .height(crate::TOP_BAR)
                .align_y(Alignment::Center),
        )
        .on_press(Msg::DragWindow(id));

        let line =
            |label: &'static str, value: &str, key: &'static str, on: fn(String) -> Field| {
                row![
                    text(label).size(13).color(style::FAINT).width(64),
                    text_input("", value)
                        .id(field_id(id, key))
                        .on_input(move |v| Msg::ComposerEdit(id, on(v)))
                        .size(14)
                        .padding([8, 0])
                        .style(style::bare_input),
                ]
                .align_y(Alignment::Center)
            };

        let mut to_row = line("To", &self.draft.to, "to", Field::To);
        if !self.show_cc {
            to_row = to_row.push(
                button(text("Cc").size(12).color(style::FAINT))
                    .padding([2, 6])
                    .style(style::ghost)
                    .on_press(Msg::ComposerShowCc(id)),
            );
        }
        let mut fields = column![to_row, rule::horizontal(1).style(style::divider)];
        if self.show_cc {
            fields = fields
                .push(line("Cc", &self.draft.cc, "cc", Field::Cc))
                .push(rule::horizontal(1).style(style::divider));
        }
        fields = fields
            .push(line(
                "Subject",
                &self.draft.subject,
                "subject",
                Field::Subject,
            ))
            .push(rule::horizontal(1).style(style::divider));

        let body = text_editor(&self.body)
            .id(field_id(id, "body"))
            .placeholder("Write here. Markdown works: **bold**, *italic*, lists, links.")
            .on_action(move |a| Msg::ComposerEdit(id, Field::Body(a)))
            .key_binding(move |press| {
                let command = press.modifiers.command();
                match press.key.as_ref() {
                    Key::Named(Named::Enter) if command => {
                        Some(text_editor::Binding::Custom(Msg::Send(id)))
                    }
                    Key::Named(Named::Escape) => {
                        Some(text_editor::Binding::Custom(Msg::CloseComposer(id)))
                    }
                    _ => text_editor::Binding::from_key_press(press),
                }
            })
            .height(Length::Fill)
            .size(15)
            .line_height(1.5)
            .padding([16, 0])
            .style(style::bare_editor);

        let mut sheet = column![fields, body];
        if let Some(error) = &self.error {
            sheet = sheet.push(text(error).size(12).color(style::ERROR));
        }
        let sheet = container(sheet)
            .padding(iced::Padding::new(20.0).top(8).bottom(12))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::pane);

        container(column![top, sheet].spacing(4))
            .padding([6, 10])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::window)
            .into()
    }
}

pub fn field_id(window: window::Id, field: &str) -> String {
    format!("compose-{window:?}-{field}")
}

pub fn window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(720.0, 640.0),
        min_size: Some(Size::new(420.0, 320.0)),
        ..crate::window_settings()
    }
}
