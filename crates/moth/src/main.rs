//! Moth: a minimal mail client.
//!
//! Layout: a sidebar (profile title, folders, mail list, profile switcher) and a
//! reader pane. Mail is shown one item per message; the reader continues with
//! the other mail from the same sender below the open one.

mod demo;
mod icons;
#[cfg(target_os = "macos")]
mod macos;
mod screenshot;
mod style;

use iced::keyboard::{self, Key, key::Named};
use iced::mouse::ScrollDelta;
use iced::widget::{
    Column, button, column, container, mouse_area, operation, row, scrollable, space, text,
    text_input,
};
use std::time::{Duration, Instant};

use iced::font::Weight;
use iced::{Alignment, Element, Length, Size, Subscription, Task, Theme, window};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use moth_core::actions::{self, Action, Change};
use moth_core::model::{Folder, Message, MessageId, from_same_sender};
use moth_core::store::Store;
use moth_core::{Account, Config, sync};

use icons::Icon;

const SIDEBAR_WIDTH: f32 = 280.0;
const SEARCH_ID: &str = "search";
/// Height of the top row (profile title on the left, actions on the right).
const TOP_BAR: f32 = 32.0;
/// Horizontal scroll distance (in pixels) that counts as a profile swipe.
const SWIPE_THRESHOLD: f32 = 140.0;
/// A pause in scroll events this long ends a swipe gesture, including its
/// momentum. One gesture switches at most one profile.
const SWIPE_END: Duration = Duration::from_millis(250);

fn main() -> iced::Result {
    iced::application(Moth::new, Moth::update, Moth::view)
        .title(Moth::title)
        .subscription(Moth::subscription)
        .theme(Theme::Dark)
        .style(|_state, _theme| iced::theme::Style {
            background_color: style::WINDOW,
            text_color: style::TEXT,
        })
        .default_font(style::BODY)
        .window(window_settings())
        .run()
}

fn window_settings() -> window::Settings {
    let settings = window::Settings {
        size: Size::new(1180.0, 760.0),
        min_size: Some(Size::new(720.0, 420.0)),
        ..window::Settings::default()
    };
    // macOS: a real window (system corners, shadow, resizing) with the title
    // bar made transparent; the traffic lights are hidden once it opens.
    #[cfg(target_os = "macos")]
    let settings = window::Settings {
        platform_specific: window::settings::PlatformSpecific {
            title_hidden: true,
            titlebar_transparent: true,
            fullsize_content_view: true,
        },
        ..settings
    };
    // Elsewhere the window manager draws the frame.
    #[cfg(not(target_os = "macos"))]
    let settings = window::Settings {
        decorations: false,
        ..settings
    };
    settings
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
    swipe: Swipe,
    /// Accounts from the config, for sync and server actions.
    configs: Vec<Account>,
    recent_days: u32,
    store_path: Option<std::path::PathBuf>,
    /// Changes waiting to be sent to the server, oldest first.
    outbox: Vec<Action>,
    /// A batch of `outbox` is on its way to the server.
    sending: bool,
}

/// Turns a stream of horizontal scroll events into at most one profile switch
/// per gesture.
#[derive(Default)]
struct Swipe {
    distance: f32,
    /// A switch already happened in this gesture.
    done: bool,
    last_event: Option<Instant>,
}

impl Swipe {
    /// Returns the profile step (-1 or 1) when this event completes a swipe.
    fn feed(&mut self, delta: ScrollDelta, now: Instant) -> Option<isize> {
        let (x, y) = match delta {
            ScrollDelta::Lines { x, y } => (x * 20.0, y * 20.0),
            ScrollDelta::Pixels { x, y } => (x, y),
        };
        let new_gesture = self
            .last_event
            .is_none_or(|last| now.duration_since(last) > SWIPE_END);
        self.last_event = Some(now);
        if new_gesture {
            self.distance = 0.0;
            self.done = false;
        }
        if self.done || x.abs() < y.abs() {
            return None;
        }
        self.distance += x;
        if self.distance.abs() < SWIPE_THRESHOLD {
            return None;
        }
        self.done = true;
        Some(if self.distance < 0.0 { 1 } else { -1 })
    }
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
    WindowOpened(window::Id),
    TrafficLightsHidden(usize),
    Synced(String, Result<(), String>),
    /// Result of sending a batch: per account, an error if it failed, and
    /// whether the batch contained deletes.
    Sent(Vec<(String, Option<String>, bool)>),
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
            swipe: Swipe::default(),
            configs: Vec::new(),
            recent_days: 0,
            store_path: None,
            outbox: Vec::new(),
            sending: false,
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
        moth.configs = config.accounts.clone();
        moth.recent_days = config.settings.recent_days;
        moth.store_path = Some(store_path.clone());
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

    /// Shows a message the user chose and marks it as read.
    fn open(&mut self, id: MessageId) -> Task<Msg> {
        self.selected = Some(id);
        match self.messages.iter().find(|m| m.id == id) {
            Some(message) if !message.seen => self.change(id, Change::Seen(true)),
            _ => Task::none(),
        }
    }

    /// Shows the first message without marking it read: Moth picked it, not
    /// the user.
    fn select_first(&mut self) {
        self.selected = self.visible().first().map(|m| m.id);
    }

    /// Applies a change locally (at once) and queues it for the server.
    fn change(&mut self, id: MessageId, change: Change) -> Task<Msg> {
        let Some(index) = self.messages.iter().position(|m| m.id == id) else {
            return Task::none();
        };
        let message = &mut self.messages[index];
        match change {
            Change::Seen(on) => message.seen = on,
            Change::Flagged(on) => message.flagged = on,
            Change::Delete if message.folder == Folder::Trash => return Task::none(),
            Change::Delete => message.folder = Folder::Trash,
        }

        // Demo mode: local only.
        let Some(store) = &mut self.store else {
            return Task::none();
        };
        let target = match store.locate(id) {
            Ok(Some(target)) => target,
            Ok(None) => return Task::none(),
            Err(e) => {
                self.status = Some(e.to_string());
                return Task::none();
            }
        };
        let stored = match change {
            Change::Seen(on) => store.set_seen(id, on),
            Change::Flagged(on) => store.set_flagged(id, on),
            // The message reappears in trash, under its new UID, with the
            // sync that follows the delete.
            Change::Delete => store.forget(id),
        };
        if let Err(e) = stored {
            self.status = Some(e.to_string());
        }
        if change == Change::Delete {
            self.messages.remove(index);
        }
        self.outbox.push(Action { target, change });
        self.send()
    }

    /// Sends the queued changes unless a batch is already on its way; changes
    /// queued meanwhile go out with the next batch.
    fn send(&mut self) -> Task<Msg> {
        if self.sending || self.outbox.is_empty() {
            return Task::none();
        }
        self.sending = true;
        let actions = std::mem::take(&mut self.outbox);
        let mut batches: Vec<(Account, Vec<Action>)> = Vec::new();
        for action in actions {
            let Some(account) = self
                .configs
                .iter()
                .find(|a| a.name == action.target.account)
            else {
                continue;
            };
            match batches.iter_mut().find(|(a, _)| a.name == account.name) {
                Some((_, list)) => list.push(action),
                None => batches.push((account.clone(), vec![action])),
            }
        }
        Task::perform(
            async move {
                let mut results = Vec::new();
                for (account, actions) in batches {
                    let deletes = actions.iter().any(|a| a.change == Change::Delete);
                    let error = actions::apply(&account, &actions)
                        .await
                        .err()
                        .map(|e| e.to_string());
                    results.push((account.name, error, deletes));
                }
                results
            },
            Msg::Sent,
        )
    }

    fn sync(&mut self, account_name: &str) -> Task<Msg> {
        let (Some(account), Some(path)) = (
            self.configs.iter().find(|a| a.name == account_name),
            &self.store_path,
        ) else {
            return Task::none();
        };
        self.syncing += 1;
        sync_task(account.clone(), self.recent_days, path.clone())
    }

    fn move_selection(&mut self, step: isize) -> Task<Msg> {
        let ids: Vec<MessageId> = self.visible().iter().map(|m| m.id).collect();
        let Some(last) = ids.len().checked_sub(1) else {
            return Task::none();
        };
        let next = match self
            .selected
            .and_then(|id| ids.iter().position(|&i| i == id))
        {
            Some(i) => i.saturating_add_signed(step).min(last),
            None => 0,
        };
        self.open(ids[next])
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
                if let Some(step) = self.swipe.feed(delta, Instant::now()) {
                    self.cycle_profile(step);
                }
            }
            Msg::Folder(folder) => {
                self.folder = folder;
                self.search = None;
                self.select_first();
            }
            Msg::Open(id) => return self.open(id),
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
                if let Some(message) = self.selected() {
                    let (id, on) = (message.id, !message.flagged);
                    return self.change(id, Change::Flagged(on));
                }
            }
            Msg::Delete => {
                // Delete moves the message to the server's trash folder; the
                // server decides when trash is emptied.
                let Some(message) = self.selected() else {
                    return Task::none();
                };
                if message.folder == Folder::Trash {
                    return Task::none();
                }
                let id = message.id;
                let next = self.neighbour_after_removal();
                let task = self.change(id, Change::Delete);
                self.selected = next;
                return task;
            }
            Msg::Sent(results) => {
                self.sending = false;
                let mut tasks = Vec::new();
                for (account, error, deletes) in results {
                    // After a failure the store may be ahead of the server, and
                    // after a delete the mail must show up in trash: re-sync.
                    if let Some(error) = &error {
                        self.status = Some(format!("{account}: {error}"));
                    }
                    if error.is_some() || deletes {
                        tasks.push(self.sync(&account));
                    }
                }
                tasks.push(self.send());
                return Task::batch(tasks);
            }
            // Compose, reply and forward will open the compose window.
            Msg::Reply | Msg::Forward | Msg::Compose => {}
            Msg::ToggleExpand => self.expanded = !self.expanded,
            Msg::DragWindow => return window::latest().and_then(window::drag),
            #[cfg(target_os = "macos")]
            Msg::WindowOpened(id) => {
                let hide =
                    window::run(id, macos::hide_traffic_lights).map(Msg::TrafficLightsHidden);
                return Task::batch([hide, screenshot::after_open(id)]);
            }
            #[cfg(not(target_os = "macos"))]
            Msg::WindowOpened(id) => return screenshot::after_open(id),
            Msg::TrafficLightsHidden(count) => {
                if count != 3 {
                    eprintln!("moth: hid {count} of 3 window buttons");
                } else if cfg!(feature = "screenshot") {
                    eprintln!("moth: window buttons hidden");
                }
            }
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
            Key::Named(Named::ArrowDown) | Key::Character("j") => return self.move_selection(1),
            Key::Named(Named::ArrowUp) | Key::Character("k") => return self.move_selection(-1),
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
        Subscription::batch([
            keyboard::listen().map(Msg::Key),
            window::open_events().map(Msg::WindowOpened),
        ])
    }

    fn view(&self) -> Element<'_, Msg> {
        let reader = column![self.toolbar(), self.reader()].spacing(4);
        let body: Element<'_, Msg> = if self.expanded {
            reader.into()
        } else {
            row![self.sidebar(), reader].spacing(10).into()
        };
        container(body)
            .padding([6, 10])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::window)
            .into()
    }

    fn sidebar(&self) -> Element<'_, Msg> {
        let header = mouse_area(
            row![
                text(self.profile_name())
                    .size(20)
                    .font(style::display(Weight::Bold)),
                space::horizontal(),
                icon_button(Icon::Compose, style::MUTED, Msg::Compose),
            ]
            .height(TOP_BAR)
            .align_y(Alignment::Center)
            .padding([0, 4]),
        )
        .on_press(Msg::DragWindow)
        .on_scroll(Msg::Swipe);

        let searching = self.search.as_ref().is_some_and(|q| !q.is_empty());
        let folders = row(Folder::ALL.map(|folder| {
            let active = !searching && folder == self.folder;
            let color = if active { style::ACCENT } else { style::MUTED };
            icon_button(folder_icon(folder), color, Msg::Folder(folder))
        }))
        .spacing(10);
        let folders = container(folders).center_x(Length::Fill);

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
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::hidden(),
            ))
            .height(Length::Fill)
            .into()
        };

        let profiles = mouse_area(
            container(
                row((0..=self.accounts.len()).map(|i| self.profile_button(i)))
                    .spacing(10)
                    .padding([4, 0]),
            )
            .center_x(Length::Fill),
        )
        .on_scroll(Msg::Swipe);

        container(sidebar.push(list).push(profiles))
            .width(SIDEBAR_WIDTH)
            .height(Length::Fill)
            .into()
    }

    fn list_item<'a>(&self, message: &'a Message) -> Element<'a, Msg> {
        let selected = self.selected == Some(message.id);
        let sender_font = style::text(if message.seen {
            Weight::Semibold
        } else {
            Weight::Bold
        });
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
                one_line(text(message.from.display()).size(14).font(sender_font)),
                text(format_date(message.date))
                    .size(12)
                    .color(style::FAINT)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            one_line(text(&message.subject).size(13).color(if message.seen {
                style::MUTED
            } else {
                style::TEXT
            })),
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
            let b = button(icons::Icon::view(icon, 16.0, color))
                .padding(5)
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
            .height(TOP_BAR)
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
                let mut page = column![message_view(message, 26.0)].spacing(20);
                let others: Vec<&Message> = from_same_sender(message, &self.messages)
                    .into_iter()
                    .filter(|m| m.folder != Folder::Trash)
                    .collect();
                if !others.is_empty() {
                    page = page.push(
                        container(
                            text(format!("More from {}", message.from.display()))
                                .size(12)
                                .font(style::text(Weight::Semibold))
                                .color(style::FAINT),
                        )
                        .padding([16, 0]),
                    );
                    for other in others {
                        page = page.push(
                            container(message_view(other, 18.0))
                                .padding(20)
                                .width(Length::Fill)
                                .style(style::card),
                        );
                    }
                }
                scrollable(container(page.padding(iced::Padding::new(28.0).top(4))).max_width(820))
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::hidden(),
                    ))
                    .height(Length::Fill)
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
        text(&message.subject)
            .size(subject_size)
            .font(if subject_size >= 20.0 {
                style::display(Weight::Bold)
            } else {
                style::text(Weight::Bold)
            }),
        row![
            text(message.from.display())
                .size(13)
                .font(style::text(Weight::Semibold))
                .color(style::MUTED)
                .wrapping(text::Wrapping::None),
            one_line(text(&message.from.email).size(13).color(style::FAINT)),
            text(format_date(message.date))
                .size(13)
                .color(style::FAINT)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(8),
        text(&message.body).size(15).line_height(1.5),
    ]
    .spacing(12)
    .into()
}

/// A single line of text that takes the remaining width and is cut off at its
/// edge instead of wrapping.
fn one_line<'a>(text: iced::widget::Text<'a>) -> Element<'a, Msg> {
    container(text.wrapping(text::Wrapping::None))
        .width(Length::Fill)
        .clip(true)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn px(x: f32) -> ScrollDelta {
        ScrollDelta::Pixels { x, y: 0.0 }
    }

    fn moth_with_store() -> Moth {
        use moth_core::config::{Folders, Security, Server};
        use moth_core::model::Address;
        use moth_core::store::NewMessage;

        let mut store = Store::open_in_memory().unwrap();
        let inbox = store
            .folder("iCloud", Folder::Inbox, "INBOX", Some(1))
            .unwrap();
        let new = |uid, subject: &str| NewMessage {
            uid,
            message_id: None,
            from: Address {
                name: None,
                email: "z@x.ch".into(),
            },
            subject: subject.into(),
            date: i64::from(uid),
            seen: false,
            flagged: false,
            body: String::new(),
        };
        store
            .insert(inbox, &[new(1, "older"), new(2, "newer")])
            .unwrap();
        let server = Server {
            host: "h".into(),
            port: 993,
            security: Security::Tls,
        };
        let account = Account {
            name: "iCloud".into(),
            address: "a@b.c".into(),
            real_name: None,
            user_name: None,
            password_command: "true".into(),
            imap: server.clone(),
            smtp: server,
            folders: Folders::default(),
        };
        let mut moth = Moth {
            accounts: vec!["iCloud".into()],
            store: Some(store),
            status: None,
            syncing: 0,
            messages: Vec::new(),
            profile: 0,
            folder: Folder::Inbox,
            selected: None,
            search: None,
            expanded: false,
            swipe: Swipe::default(),
            configs: vec![account],
            recent_days: 90,
            store_path: None,
            outbox: Vec::new(),
            sending: false,
        };
        moth.reload();
        moth.select_first();
        moth
    }

    #[test]
    fn auto_selection_does_not_mark_read() {
        let moth = moth_with_store();
        let selected = moth.selected().unwrap();
        assert_eq!(selected.subject, "newer");
        assert!(!selected.seen);
        assert!(moth.outbox.is_empty() && !moth.sending);
    }

    #[test]
    fn changes_apply_locally_and_batch_while_sending() {
        let mut moth = moth_with_store();
        let newer = moth.selected.unwrap();

        // Opening marks read and starts sending.
        let _ = moth.open(newer);
        assert!(moth.sending);
        assert!(moth.selected().unwrap().seen);

        // While that batch is out, further changes queue up.
        let _ = moth.update(Msg::ToggleFlag);
        assert!(moth.selected().unwrap().flagged);
        let _ = moth.update(Msg::Delete);
        assert_eq!(moth.outbox.len(), 2);
        assert_eq!(moth.outbox[1].change, Change::Delete);
        assert_eq!(moth.outbox[1].target.uid, 2);

        // Deleted mail leaves the list at once and the next one is shown,
        // still unread.
        let store = moth.store.as_ref().unwrap();
        assert_eq!(store.messages().unwrap().len(), 1);
        let next = moth.selected().unwrap();
        assert_eq!(next.subject, "older");
        assert!(!next.seen);

        // When the batch returns, the queued changes go out next.
        let _ = moth.update(Msg::Sent(vec![("iCloud".into(), None, false)]));
        assert!(moth.sending && moth.outbox.is_empty());
    }

    #[test]
    fn failed_send_is_reported() {
        let mut moth = moth_with_store();
        let id = moth.selected.unwrap();
        let _ = moth.open(id);
        let _ = moth.update(Msg::Sent(vec![(
            "iCloud".into(),
            Some("boom".into()),
            false,
        )]));
        assert_eq!(moth.status.as_deref(), Some("iCloud: boom"));
        assert!(!moth.sending);
    }

    #[test]
    fn one_aggressive_swipe_switches_once() {
        let mut swipe = Swipe::default();
        let start = Instant::now();
        let steps: Vec<_> = (0..40)
            .filter_map(|i| swipe.feed(px(-60.0), start + Duration::from_millis(i * 16)))
            .collect();
        assert_eq!(steps, [1]);
    }

    #[test]
    fn pause_starts_a_new_gesture() {
        let mut swipe = Swipe::default();
        let t = Instant::now();
        assert_eq!(swipe.feed(px(200.0), t), Some(-1));
        assert_eq!(swipe.feed(px(200.0), t + Duration::from_millis(100)), None);
        assert_eq!(
            swipe.feed(px(200.0), t + Duration::from_millis(500)),
            Some(-1)
        );
    }

    #[test]
    fn small_and_vertical_scrolls_are_ignored() {
        let mut swipe = Swipe::default();
        let t = Instant::now();
        assert_eq!(swipe.feed(px(-100.0), t), None);
        let vertical = ScrollDelta::Pixels { x: -50.0, y: 300.0 };
        assert_eq!(swipe.feed(vertical, t + Duration::from_millis(10)), None);
    }
}
