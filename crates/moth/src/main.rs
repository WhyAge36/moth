//! Moth: a minimal mail client.
//!
//! Layout: a sidebar (profile title, folders, mail list, profile switcher) and a
//! reader pane. Mail is shown one item per message; the reader continues with
//! the other mail from the same sender below the open one.

mod demo;
mod icons;
mod style;

use iced::keyboard::{self, Key, key::Named};
use iced::mouse::ScrollDelta;
use iced::widget::{
    Column, button, column, container, mouse_area, operation, row, scrollable, space, text,
    text_input,
};
use iced::{Alignment, Element, Font, Length, Size, Subscription, Task, Theme, font, window};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use moth_core::model::{Folder, Message, MessageId, from_same_sender};
use moth_core::store::Store;
use moth_core::{Account, Config, sync};

use icons::Icon;

const SIDEBAR_WIDTH: f32 = 280.0;
const SEARCH_ID: &str = "search";
/// Horizontal scroll distance (in pixels) that counts as a profile swipe.
const SWIPE_THRESHOLD: f32 = 80.0;

fn main() -> iced::Result {
    iced::application(Moth::new, Moth::update, Moth::view)
        .title(Moth::title)
        .subscription(Moth::subscription)
        .theme(Theme::Dark)
        .style(|_state, _theme| iced::theme::Style {
            background_color: style::WINDOW,
            text_color: style::TEXT,
        })
        .window(window::Settings {
            size: Size::new(1180.0, 760.0),
            decorations: false,
            min_size: Some(Size::new(720.0, 420.0)),
            ..window::Settings::default()
        })
        .run()
}

struct Moth {
    /// Account names from the config, in order. Profile 0 is "All", profile
    /// `i` is `accounts[i - 1]`.
    accounts: Vec<String>,
    /// Local store; `None` in demo mode (no accounts configured).
    store: Option<Store>,
    /// Shown under the folders: sync progress or the last error.
    status: Option<String>,
    syncing: usize,
    messages: Vec<Message>,
    profile: usize,
    folder: Folder,
    selected: Option<MessageId>,
    /// `Some` while the search field is visible.
    search: Option<String>,
    /// Reader takes the whole window.
    expanded: bool,
    swipe: f32,
}

#[derive(Debug, Clone)]
enum Msg {
    Key(keyboard::Event),
    Profile(usize),
    Swipe(ScrollDelta),
    Folder(Folder),
    Open(MessageId),
    SearchStart,
    SearchChanged(String),
    SearchEnd,
    ToggleFlag,
    Delete,
    Reply,
    Forward,
    Compose,
    ToggleExpand,
    DragWindow,
    Synced(String, Result<(), String>),
}

impl Moth {
    fn new() -> (Self, Task<Msg>) {
        let mut moth = Self {
            accounts: Vec::new(),
            store: None,
            status: None,
            syncing: 0,
            messages: Vec::new(),
            profile: 0,
            folder: Folder::Inbox,
            selected: None,
            search: None,
            expanded: false,
            swipe: 0.0,
        };

        // A missing config is not an error: Moth shows demo mail until accounts
        // are configured.
        let config = match Config::default_path() {
            Ok(path) if !path.exists() => None,
            Ok(path) => Config::load(&path)
                .map_err(|e| moth.status = Some(e.to_string()))
                .ok(),
            Err(e) => {
                moth.status = Some(e.to_string());
                None
            }
        };
        let config = config.filter(|c| !c.accounts.is_empty());

        let Some(config) = config else {
            moth.accounts = vec!["iCloud".into(), "cyon".into()];
            moth.messages = demo::messages(&moth.accounts);
            moth.select_first();
            return (moth, Task::none());
        };

        moth.accounts = config.accounts.iter().map(|a| a.name.clone()).collect();
        let store_path = match Store::default_path() {
            Ok(path) => path,
            Err(e) => {
                moth.status = Some(e.to_string());
                return (moth, Task::none());
            }
        };
        match Store::open(&store_path) {
            Ok(store) => moth.store = Some(store),
            Err(e) => {
                moth.status = Some(e.to_string());
                return (moth, Task::none());
            }
        }
        moth.reload();
        moth.select_first();

        let tasks = config.accounts.iter().map(|account| {
            sync_task(
                account.clone(),
                config.settings.recent_days,
                store_path.clone(),
            )
        });
        moth.syncing = config.accounts.len();
        moth.status = Some("Syncing".into());
        (moth, Task::batch(tasks))
    }

    /// Re-reads all messages from the store, keeping the selection if it
    /// still exists.
    fn reload(&mut self) {
        let Some(store) = &self.store else { return };
        match store.messages() {
            Ok(messages) => self.messages = messages,
            Err(e) => self.status = Some(e.to_string()),
        }
        if self
            .selected
            .is_some_and(|id| !self.messages.iter().any(|m| m.id == id))
        {
            self.selected = None;
        }
    }

    fn title(&self) -> String {
        "Moth".into()
    }

    fn profile_name(&self) -> &str {
        match self.profile {
            0 => "All",
            i => &self.accounts[i - 1],
        }
    }

    fn in_profile(&self, message: &Message) -> bool {
        self.profile == 0 || message.account == self.accounts[self.profile - 1]
    }

    /// The mail list for the current profile and folder, or for the search.
    fn visible(&self) -> Vec<&Message> {
        let mut list: Vec<&Message> = self
            .messages
            .iter()
            .filter(|m| self.in_profile(m))
            .filter(|m| match &self.search {
                Some(query) if !query.is_empty() => {
                    m.folder != Folder::Trash && matches_query(m, query)
                }
                _ => match self.folder {
                    Folder::Flagged => m.flagged && m.folder != Folder::Trash,
                    folder => m.folder == folder,
                },
            })
            .collect();
        list.sort_by_key(|m| std::cmp::Reverse(m.date));
        list
    }

    fn selected(&self) -> Option<&Message> {
        let id = self.selected?;
        self.messages.iter().find(|m| m.id == id)
    }

    fn selected_mut(&mut self) -> Option<&mut Message> {
        let id = self.selected?;
        self.messages.iter_mut().find(|m| m.id == id)
    }

    fn open(&mut self, id: MessageId) {
        self.selected = Some(id);
        if let Some(message) = self.selected_mut() {
            message.seen = true;
        }
    }

    fn select_first(&mut self) {
        match self.visible().first().map(|m| m.id) {
            Some(id) => self.open(id),
            None => self.selected = None,
        }
    }

    fn move_selection(&mut self, step: isize) {
        let ids: Vec<MessageId> = self.visible().iter().map(|m| m.id).collect();
        let Some(last) = ids.len().checked_sub(1) else {
            return;
        };
        let next = match self
            .selected
            .and_then(|id| ids.iter().position(|&i| i == id))
        {
            Some(i) => i.saturating_add_signed(step).min(last),
            None => 0,
        };
        self.open(ids[next]);
    }

    fn switch_profile(&mut self, profile: usize) {
        self.profile = profile.min(self.accounts.len());
        self.select_first();
    }

    fn cycle_profile(&mut self, step: isize) {
        let count = self.accounts.len() as isize + 1;
        let next = (self.profile as isize + step).rem_euclid(count);
        self.switch_profile(next as usize);
    }

    fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Key(event) => return self.key(event),
            Msg::Profile(i) => self.switch_profile(i),
            Msg::Swipe(delta) => {
                let x = match delta {
                    ScrollDelta::Lines { x, .. } => x * 20.0,
                    ScrollDelta::Pixels { x, .. } => x,
                };
                self.swipe += x;
                if self.swipe.abs() >= SWIPE_THRESHOLD {
                    self.cycle_profile(if self.swipe < 0.0 { 1 } else { -1 });
                    self.swipe = 0.0;
                }
            }
            Msg::Folder(folder) => {
                self.folder = folder;
                self.search = None;
                self.select_first();
            }
            Msg::Open(id) => self.open(id),
            Msg::SearchStart => {
                self.search.get_or_insert_default();
                return operation::focus(SEARCH_ID);
            }
            Msg::SearchChanged(query) => {
                self.search = Some(query);
                self.select_first();
            }
            Msg::SearchEnd => {
                self.search = None;
                self.select_first();
            }
            Msg::ToggleFlag => {
                if let Some(message) = self.selected_mut() {
                    message.flagged = !message.flagged;
                }
            }
            Msg::Delete => {
                // Delete moves the message to the server's trash folder; the
                // server decides when trash is emptied.
                let next = self.neighbour_after_removal();
                if let Some(message) = self.selected_mut()
                    && message.folder != Folder::Trash
                {
                    message.folder = Folder::Trash;
                    match next {
                        Some(id) => self.open(id),
                        None => self.selected = None,
                    }
                }
            }
            // Compose, reply and forward will open the compose window.
            Msg::Reply | Msg::Forward | Msg::Compose => {}
            Msg::ToggleExpand => self.expanded = !self.expanded,
            Msg::DragWindow => return window::latest().and_then(window::drag),
            Msg::Synced(account, result) => {
                self.syncing = self.syncing.saturating_sub(1);
                match result {
                    Ok(()) => {
                        if self.syncing == 0 {
                            self.status = None;
                        }
                    }
                    Err(e) => self.status = Some(format!("{account}: {e}")),
                }
                self.reload();
                if self.selected.is_none() {
                    self.select_first();
                }
            }
        }
        Task::none()
    }

    /// The message to select after the selected one leaves the list.
    fn neighbour_after_removal(&self) -> Option<MessageId> {
        let ids: Vec<MessageId> = self.visible().iter().map(|m| m.id).collect();
        let i = ids.iter().position(|&id| Some(id) == self.selected)?;
        ids.get(i + 1)
            .or_else(|| i.checked_sub(1).and_then(|j| ids.get(j)))
            .copied()
    }

    fn key(&mut self, event: keyboard::Event) -> Task<Msg> {
        let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
            return Task::none();
        };
        if modifiers.command() || modifiers.alt() {
            return Task::none();
        }
        let msg = match key.as_ref() {
            Key::Named(Named::Escape) if self.search.is_some() => Msg::SearchEnd,
            Key::Named(Named::Escape) if self.expanded => Msg::ToggleExpand,
            Key::Named(Named::ArrowDown) | Key::Character("j") => {
                self.move_selection(1);
                return Task::none();
            }
            Key::Named(Named::ArrowUp) | Key::Character("k") => {
                self.move_selection(-1);
                return Task::none();
            }
            Key::Named(Named::Delete | Named::Backspace) | Key::Character("d") => Msg::Delete,
            Key::Character("/") => Msg::SearchStart,
            Key::Character("s") => Msg::ToggleFlag,
            Key::Character("r") => Msg::Reply,
            Key::Character("f") => Msg::Forward,
            Key::Character("c") => Msg::Compose,
            Key::Character("e") => Msg::ToggleExpand,
            Key::Character("1") => Msg::Folder(Folder::Inbox),
            Key::Character("2") => Msg::Folder(Folder::Sent),
            Key::Character("3") => Msg::Folder(Folder::Flagged),
            Key::Character("4") => Msg::Folder(Folder::Trash),
            Key::Character("[") => {
                self.cycle_profile(-1);
                return Task::none();
            }
            Key::Character("]") => {
                self.cycle_profile(1);
                return Task::none();
            }
            _ => return Task::none(),
        };
        self.update(msg)
    }

    fn subscription(&self) -> Subscription<Msg> {
        keyboard::listen().map(Msg::Key)
    }

    fn view(&self) -> Element<'_, Msg> {
        let reader = column![self.toolbar(), self.reader()].spacing(6);
        let body: Element<'_, Msg> = if self.expanded {
            reader.into()
        } else {
            row![self.sidebar(), reader].spacing(10).into()
        };
        container(body)
            .padding(10)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::window)
            .into()
    }

    fn sidebar(&self) -> Element<'_, Msg> {
        let header = mouse_area(
            row![
                text(self.profile_name()).size(22),
                space::horizontal(),
                icon_button(Icon::Compose, style::MUTED, Msg::Compose),
            ]
            .align_y(Alignment::Center)
            .padding([6, 4]),
        )
        .on_press(Msg::DragWindow)
        .on_scroll(Msg::Swipe);

        let searching = self.search.as_ref().is_some_and(|q| !q.is_empty());
        let folders = row(Folder::ALL.map(|folder| {
            let active = !searching && folder == self.folder;
            let color = if active { style::ACCENT } else { style::MUTED };
            icon_button(folder_icon(folder), color, Msg::Folder(folder))
        }))
        .spacing(6);

        let mut sidebar = column![header, folders].spacing(10);

        if let Some(query) = &self.search {
            sidebar = sidebar.push(
                text_input("Search", query)
                    .id(SEARCH_ID)
                    .on_input(Msg::SearchChanged)
                    .padding([6, 10])
                    .size(14)
                    .style(style::search),
            );
        }

        if let Some(status) = &self.status {
            sidebar = sidebar.push(text(status).size(12).color(style::FAINT));
        }

        let list = self.visible();
        let list: Element<'_, Msg> = if list.is_empty() {
            container(text("Nothing here").size(13).color(style::FAINT))
                .padding([12, 8])
                .height(Length::Fill)
                .into()
        } else {
            scrollable(
                Column::with_children(list.into_iter().map(|m| self.list_item(m))).spacing(2),
            )
            .height(Length::Fill)
            .style(style::scroll)
            .into()
        };

        let profiles = mouse_area(
            row((0..=self.accounts.len()).map(|i| self.profile_button(i)))
                .spacing(6)
                .padding([4, 0]),
        )
        .on_scroll(Msg::Swipe);

        container(sidebar.push(list).push(profiles))
            .width(SIDEBAR_WIDTH)
            .height(Length::Fill)
            .into()
    }

    fn list_item<'a>(&self, message: &'a Message) -> Element<'a, Msg> {
        let selected = self.selected == Some(message.id);
        let sender_font = if message.seen {
            Font::DEFAULT
        } else {
            Font {
                weight: font::Weight::Semibold,
                ..Font::DEFAULT
            }
        };
        let dot = container(space())
            .width(6)
            .height(6)
            .style(move |_theme: &Theme| container::Style {
                background: (!message.seen).then_some(style::ACCENT.into()),
                border: iced::Border::default().rounded(3),
                ..container::Style::default()
            });
        let content = column![
            row![
                text(message.from.display())
                    .size(14)
                    .font(sender_font)
                    .wrapping(text::Wrapping::None),
                space::horizontal(),
                text(format_date(message.date)).size(12).color(style::FAINT),
            ]
            .spacing(8),
            text(&message.subject)
                .size(13)
                .color(if message.seen {
                    style::MUTED
                } else {
                    style::TEXT
                })
                .wrapping(text::Wrapping::None),
        ]
        .spacing(2);

        button(row![dot, content].spacing(8).align_y(Alignment::Center))
            .on_press(Msg::Open(message.id))
            .padding([8, 10])
            .width(Length::Fill)
            .style(style::list_item(selected))
            .into()
    }

    fn profile_button(&self, i: usize) -> Element<'_, Msg> {
        let active = i == self.profile;
        let color = if active { style::TEXT } else { style::FAINT };
        let label: Element<'_, Msg> = match i {
            0 => Icon::All.view(16.0, color).into(),
            i => text(initial(&self.accounts[i - 1]))
                .size(12)
                .color(color)
                .into(),
        };
        button(
            container(label)
                .center(24)
                .style(move |_theme: &Theme| container::Style {
                    border: iced::Border {
                        color,
                        width: if i == 0 { 0.0 } else { 1.2 },
                        radius: 12.0.into(),
                    },
                    ..container::Style::default()
                }),
        )
        .on_press(Msg::Profile(i))
        .padding(3)
        .style(style::ghost)
        .into()
    }

    fn toolbar(&self) -> Element<'_, Msg> {
        let has_selection = self.selected.is_some();
        let flagged = self.selected().is_some_and(|m| m.flagged);
        let action = |icon, color, msg| {
            let b = button(icons::Icon::view(icon, 18.0, color))
                .padding(6)
                .style(style::ghost);
            if has_selection { b.on_press(msg) } else { b }
        };
        mouse_area(
            row![
                space::horizontal(),
                action(
                    Icon::Flag,
                    if flagged { style::ACCENT } else { style::MUTED },
                    Msg::ToggleFlag
                ),
                action(Icon::Reply, style::MUTED, Msg::Reply),
                action(Icon::Forward, style::MUTED, Msg::Forward),
                action(Icon::Trash, style::MUTED, Msg::Delete),
            ]
            .spacing(4)
            .height(40)
            .align_y(Alignment::Center),
        )
        .on_press(Msg::DragWindow)
        .into()
    }

    fn reader(&self) -> Element<'_, Msg> {
        let expand = row![
            space::horizontal(),
            icon_button(Icon::Expand, style::FAINT, Msg::ToggleExpand)
        ];
        let content: Element<'_, Msg> = match self.selected() {
            None => container(text("No message selected").color(style::FAINT))
                .center(Length::Fill)
                .into(),
            Some(message) => {
                let mut page = column![message_view(message, 26.0)].spacing(36);
                let others: Vec<&Message> = from_same_sender(message, &self.messages)
                    .into_iter()
                    .filter(|m| m.folder != Folder::Trash)
                    .collect();
                if !others.is_empty() {
                    page = page.push(
                        text(format!("More from {}", message.from.display()))
                            .size(12)
                            .color(style::FAINT),
                    );
                    for other in others {
                        page = page.push(message_view(other, 18.0));
                    }
                }
                scrollable(container(page.padding([4, 28])).max_width(820))
                    .height(Length::Fill)
                    .style(style::scroll)
                    .into()
            }
        };
        container(column![expand, content])
            .padding(10)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::pane)
            .into()
    }
}

fn sync_task(account: Account, recent_days: u32, store_path: std::path::PathBuf) -> Task<Msg> {
    let name = account.name.clone();
    Task::perform(
        async move {
            let mut store = Store::open(&store_path).map_err(|e| e.to_string())?;
            sync::sync_account(&account, &mut store, recent_days)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
        move |result| Msg::Synced(name.clone(), result),
    )
}

fn message_view(message: &Message, subject_size: f32) -> Element<'_, Msg> {
    column![
        text(&message.subject).size(subject_size),
        row![
            text(message.from.display()).size(13).color(style::MUTED),
            text(&message.from.email).size(13).color(style::FAINT),
            space::horizontal(),
            text(format_date(message.date)).size(13).color(style::FAINT),
        ]
        .spacing(8),
        text(&message.body).size(15).line_height(1.5),
    ]
    .spacing(12)
    .into()
}

fn icon_button<'a>(icon: Icon, color: iced::Color, msg: Msg) -> Element<'a, Msg> {
    button(icon.view(20.0, color))
        .on_press(msg)
        .padding(6)
        .style(style::ghost)
        .into()
}

fn folder_icon(folder: Folder) -> Icon {
    match folder {
        Folder::Inbox => Icon::Inbox,
        Folder::Sent => Icon::Sent,
        Folder::Flagged => Icon::Flag,
        Folder::Trash => Icon::Trash,
    }
}

fn initial(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

fn matches_query(message: &Message, query: &str) -> bool {
    let query = query.to_lowercase();
    [
        message.subject.as_str(),
        message.from.display(),
        message.from.email.as_str(),
        message.body.as_str(),
    ]
    .iter()
    .any(|field| field.to_lowercase().contains(&query))
}

/// Time for today's mail, day and month for this year, full date otherwise.
fn format_date(seconds: i64) -> String {
    let Ok(timestamp) = Timestamp::from_second(seconds) else {
        return String::new();
    };
    let tz = TimeZone::system();
    let date = timestamp.to_zoned_datetime(tz.clone());
    let now = ZonedDateTime::now().with_time_zone(tz);
    let format = if date.date() == now.date() {
        "%H:%M"
    } else if date.year() == now.year() {
        "%-d %b"
    } else {
        "%-d %b %Y"
    };
    date.strftime(format).to_string()
}
