//! The compose window: one per message being written.

use iced::font::Weight;
use iced::keyboard::{Key, key::Named};
use iced::widget::{
    button, column, container, mouse_area, row, rule, space, text, text_editor, text_input,
};
use iced::{Alignment, Element, Length, Size, window};
use moth_core::model::{Address, MessageId, suggest};
use moth_core::send::Draft;
use moth_core::send::format_addresses;
use moth_core::store::ServerRef;

use crate::icons::Icon;

use crate::Msg;
use moth_ui::style;

pub struct Composer {
    pub draft: Draft,
    pub body: text_editor::Content,
    pub show_cc: bool,
    pub sending: bool,
    /// The original's attachments are being fetched (forwarding).
    pub loading_attachments: bool,
    pub error: Option<String>,
    /// The saved draft this window was opened from, replaced on save and
    /// removed once sent.
    pub source: Option<DraftSource>,
    /// The draft as it was when the window opened, to tell whether there is
    /// anything worth saving on close.
    initial: Draft,
    /// Sent or discarded: nothing to save on close.
    pub done: bool,
    /// The address field being typed in, for completion.
    completing: Option<Recipients>,
}

/// The saved draft a compose window was opened from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftSource {
    /// Its row in the store, to tell whether it is open already.
    pub id: MessageId,
    /// Where it is on the server, resolved once when the window opened, so
    /// saving or sending later replaces exactly that copy. `None` in demo
    /// mode.
    pub server: Option<ServerRef>,
}

/// What the compose window shows that the main window knows.
pub struct Look {
    /// The sending account as people see it: the real name or address.
    pub from: String,
    /// × was pressed with something written: ask whether to keep it.
    pub asking: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recipients {
    To,
    Cc,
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
        let mut composer = Self {
            body: text_editor::Content::with_text(&draft.body),
            show_cc: !draft.cc.is_empty(),
            initial: Draft::default(),
            draft,
            sending: false,
            loading_attachments: false,
            error: None,
            source: None,
            done: false,
            completing: None,
        };
        // Read back through the editor so its normalisation is no change.
        composer.initial = composer.draft();
        composer
    }

    /// When attachments arrive after opening, they are part of the starting
    /// point, not an edit.
    pub fn attachments_loaded(&mut self, attachments: Vec<moth_core::send::Attachment>) {
        let untouched = self.draft() == self.initial;
        self.draft.attachments.extend(attachments);
        if untouched {
            self.initial = self.draft();
        }
    }

    pub fn edit(&mut self, field: Field) {
        match field {
            Field::To(v) => {
                self.draft.to = v;
                self.completing = Some(Recipients::To);
            }
            Field::Cc(v) => {
                self.draft.cc = v;
                self.completing = Some(Recipients::Cc);
            }
            Field::Subject(v) => {
                self.draft.subject = v;
                self.completing = None;
            }
            Field::Body(action) => {
                if action.is_edit() {
                    self.completing = None;
                }
                self.body.perform(action);
            }
        }
        self.error = None;
    }

    fn recipients(&self, which: Recipients) -> &str {
        match which {
            Recipients::To => &self.draft.to,
            Recipients::Cc => &self.draft.cc,
        }
    }

    /// Contacts matching the address being typed, without those already in
    /// the field.
    pub fn suggestions<'a>(&self, contacts: &'a [Address]) -> Vec<&'a Address> {
        let Some(which) = self.completing else {
            return Vec::new();
        };
        let value = self.recipients(which);
        let typed = value.rsplit([',', ';']).next().unwrap_or_default();
        let present = value.to_lowercase();
        suggest(contacts, typed, 8)
            .into_iter()
            .filter(|c| !present.contains(&format!("{}>", c.email.to_lowercase())))
            .take(4)
            .collect()
    }

    /// Replaces the address being typed with `address`. Returns the field,
    /// so the cursor can be put at its end.
    pub fn complete(&mut self, address: &Address) -> Option<Recipients> {
        let which = self.completing.take()?;
        let value = match which {
            Recipients::To => &mut self.draft.to,
            Recipients::Cc => &mut self.draft.cc,
        };
        let keep = value.rfind([',', ';']).map_or(0, |i| i + 1);
        value.truncate(keep);
        if keep > 0 {
            value.push(' ');
        }
        value.push_str(&format_addresses(std::slice::from_ref(address)));
        value.push_str(", ");
        Some(which)
    }

    /// The draft with the current body text.
    pub fn draft(&self) -> Draft {
        Draft {
            body: self.body.text(),
            ..self.draft.clone()
        }
    }

    /// For a draft that came back after it could not be sent or saved: it
    /// is unsaved as it is, so closing the window saves it again.
    pub fn mark_unsaved(&mut self) {
        self.initial = Draft::default();
    }

    /// The draft to save when the window closes, if it changed and has
    /// anything in it.
    pub fn unsaved(&self) -> Option<Draft> {
        if self.done || self.sending {
            return None;
        }
        let draft = self.draft();
        let empty = draft.to.trim().is_empty()
            && draft.cc.trim().is_empty()
            && draft.subject.trim().is_empty()
            && draft.body.trim().is_empty()
            && draft.attachments.is_empty();
        let changed = draft != self.initial;
        (changed && !empty).then_some(draft)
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

    pub fn view<'a>(
        &'a self,
        id: window::Id,
        can_switch_account: bool,
        contacts: &'a [Address],
        look: Look,
    ) -> Element<'a, Msg> {
        let from = button(
            iced::widget::rich_text::<(), _, _, _>([
                iced::widget::span("From  "),
                iced::widget::span(look.from).font(style::text(Weight::Semibold)),
            ])
            .size(13)
            .color(style::muted()),
        )
        .padding([4, 8])
        .style(style::ghost)
        .on_press_maybe(can_switch_account.then_some(Msg::ComposerAccount(id)));

        let send = button(
            row![
                crate::icons::Icon::Sent.view(14.0, style::palette().window),
                text(if self.sending { "Sending" } else { "Send" })
                    .size(13)
                    .font(style::text(Weight::Bold))
                    .color(style::palette().window),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([5, 12])
        .style(style::primary)
        .on_press_maybe((!self.sending && !self.loading_attachments).then_some(Msg::Send(id)));
        #[cfg(target_os = "macos")]
        const SEND_KEY: &str = "\u{2318} \u{21a9}";
        #[cfg(not(target_os = "macos"))]
        const SEND_KEY: &str = "Ctrl+Enter";
        let send = moth_ui::widget::hint(
            send,
            "Send",
            Some(SEND_KEY),
            iced::widget::tooltip::Position::Bottom,
        );

        let attach = moth_ui::widget::hint(
            button(Icon::Attach.view(16.0, style::muted()))
                .padding(6)
                .style(style::ghost)
                .on_press(Msg::ComposerAttach(id)),
            "Attach files",
            None,
            iced::widget::tooltip::Position::Bottom,
        );

        // × closes. With something written it first asks whether to keep
        // it as a draft; × again changes its mind.
        let close = moth_ui::widget::hint(
            button(Icon::Close.view(14.0, style::muted()))
                .padding(7)
                .style(style::ghost)
                .on_press(Msg::CloseRequested(id)),
            "Close",
            Some("esc"),
            iced::widget::tooltip::Position::Bottom,
        );
        let choice = |label: &'static str, colour: iced::Color, msg: Msg| {
            button(
                text(label)
                    .size(13)
                    .font(style::text(Weight::Semibold))
                    .color(colour),
            )
            .padding([5, 10])
            .style(style::ghost)
            .on_press(msg)
        };
        let left: Element<'a, Msg> = if look.asking {
            row![
                close,
                choice("Save draft", style::accent(), Msg::CloseSave(id)),
                choice("Discard", style::error(), Msg::DiscardDraft(id)),
            ]
            .spacing(2)
            .align_y(Alignment::Center)
            .into()
        } else {
            row![close, from]
                .spacing(2)
                .align_y(Alignment::Center)
                .into()
        };

        let top = mouse_area(
            row![left, space::horizontal(), attach, send]
                .spacing(6)
                .height(crate::TOP_BAR)
                .align_y(Alignment::Center),
        )
        .on_press(Msg::DragWindow(id));

        let line =
            |label: &'static str, value: &str, key: &'static str, on: fn(String) -> Field| {
                row![
                    text(label).size(13).color(style::muted()).width(64),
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
                button(text("Cc").size(12).color(style::muted()))
                    .padding([2, 6])
                    .style(style::ghost)
                    .on_press(Msg::ComposerShowCc(id)),
            );
        }
        let suggestions = self.suggestions(contacts);
        let completion = |which: Recipients| -> Option<Element<'a, Msg>> {
            if self.completing != Some(which) || suggestions.is_empty() {
                return None;
            }
            let rows = suggestions.iter().enumerate().map(|(i, c)| {
                let label = row![
                    text(c.display().to_owned())
                        .size(13)
                        .font(style::text(Weight::Semibold)),
                    text(c.email.clone()).size(13).color(style::muted()),
                    space::horizontal(),
                    text(if i == 0 { "Tab" } else { "" })
                        .size(11)
                        .color(style::muted()),
                ]
                .spacing(8)
                .align_y(Alignment::Center);
                button(label)
                    .padding([5, 8])
                    .width(Length::Fill)
                    .style(style::ghost)
                    .on_press(Msg::ComposerComplete(id, i))
                    .into()
            });
            Some(
                container(column(rows))
                    .padding(iced::Padding::new(0.0).left(56).bottom(6))
                    .into(),
            )
        };

        let mut fields = column![to_row];
        if let Some(list) = completion(Recipients::To) {
            fields = fields.push(list);
        }
        fields = fields.push(rule::horizontal(1).style(style::divider));
        if self.show_cc {
            fields = fields.push(line("Cc", &self.draft.cc, "cc", Field::Cc));
            if let Some(list) = completion(Recipients::Cc) {
                fields = fields.push(list);
            }
            fields = fields.push(rule::horizontal(1).style(style::divider));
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
                    _ => text_editor::Binding::from_key_press(press),
                }
            })
            .height(Length::Fill)
            .size(16)
            .line_height(1.6)
            .padding([16, 0])
            .style(style::bare_editor);

        let mut sheet = column![fields];
        if self.loading_attachments || !self.draft.attachments.is_empty() {
            let mut chips = row![].spacing(6);
            for (i, attachment) in self.draft.attachments.iter().enumerate() {
                chips = chips.push(attachment_chip(
                    &attachment.name,
                    attachment.data.len(),
                    Some(Msg::ComposerRemoveAttachment(id, i)),
                ));
            }
            if self.loading_attachments {
                chips = chips.push(text("Loading attachments").size(12).color(style::muted()));
            }
            sheet = sheet.push(
                container(chips.wrap().vertical_spacing(6))
                    .padding([10, 0])
                    .width(Length::Fill),
            );
            sheet = sheet.push(rule::horizontal(1).style(style::divider));
        }
        let mut sheet = sheet.push(body);
        if let Some(error) = &self.error {
            sheet = sheet.push(text(error).size(12).color(style::error()));
        }
        // Written in a column as wide as the reader's, so lines break where
        // they will be read.
        let sheet = container(container(sheet).max_width(crate::TEXT_WIDTH))
            .padding(iced::Padding::new(20.0).top(8).bottom(12))
            .center_x(Length::Fill)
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

/// A rounded label for an attachment, with a remove button when `remove` is set.
pub fn attachment_chip<'a>(name: &str, size: usize, remove: Option<Msg>) -> Element<'a, Msg> {
    let mut chip = row![
        Icon::Attach.view(12.0, style::muted()),
        text(name.to_owned()).size(12).color(style::text_color()),
        text(human_size(size)).size(12).color(style::muted()),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if let Some(msg) = remove {
        chip = chip.push(
            button(Icon::Close.view(10.0, style::muted()))
                .padding(2)
                .style(style::ghost)
                .on_press(msg),
        );
    }
    container(chip).padding([4, 10]).style(style::card).into()
}

pub fn human_size(bytes: usize) -> String {
    match bytes {
        0 => String::new(),
        b if b < 1024 => format!("{b} B"),
        b if b < 1024 * 1024 => format!("{} KB", b.div_ceil(1024)),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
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
