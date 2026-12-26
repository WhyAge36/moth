//! Moth: a minimal mail client.
//!
//! Layout: a sidebar (profile title, folders, mail list, profile switcher) and a
//! reader pane. Mail is shown one item per message; the reader continues with
//! the other mail from the same sender below the open one.

mod compose;
mod demo;
mod icons;
mod letter;
mod links;
#[cfg(target_os = "macos")]
mod macos;
mod screenshot;
mod style;

use iced::keyboard::{self, Key, key::Named};
use iced::mouse::ScrollDelta;
use iced::widget::{
    Column, Space, button, column, container, mouse_area, operation, responsive, rich_text, row,
    rule, scrollable, space, span, text, text_input,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

use iced::event;
use iced::font::Weight;
use iced::{Alignment, Element, Length, Size, Subscription, Task, Theme, window};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use moth_core::actions::{self, Action, Change};
use moth_core::drafts;
use moth_core::model::{Folder, Message, MessageId, from_same_sender};
use moth_core::send::{self, Attachment, Draft};
use moth_core::store::Store;
use moth_core::{Account, Config, sync};

use compose::{Composer, DraftSource, Field};
use icons::Icon;

const SIDEBAR_WIDTH: f32 = 280.0;
const SEARCH_ID: &str = "search";
/// Height of the top row (profile title on the left, actions on the right).
pub(crate) const TOP_BAR: f32 = 32.0;
/// Horizontal scroll distance (in pixels) that counts as a profile swipe.
const SWIPE_THRESHOLD: f32 = 140.0;
/// A pause in scroll events this long ends a swipe gesture, including its
/// momentum. One gesture switches at most one profile.
const SWIPE_END: Duration = Duration::from_millis(250);

fn main() -> iced::Result {
    iced::daemon(Moth::new, Moth::update, Moth::view)
        .title(Moth::title)
        .subscription(Moth::subscription)
        .theme(Theme::Dark)
        .style(|_state, _theme| iced::theme::Style {
            background_color: style::palette().window,
            text_color: style::text_color(),
        })
        .default_font(style::BODY)
        .run()
}

pub(crate) fn window_settings() -> window::Settings {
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
    // Matches the desktop entry, so the dock shows Moth's icon.
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_os = "openbsd"))]
    let settings = window::Settings {
        platform_specific: window::settings::PlatformSpecific {
            application_id: "moth".into(),
            ..Default::default()
        },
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
    /// Accounts being synced right now. Per account, so one that hangs
    /// cannot hold up the others.
    syncing: BTreeSet<String>,
    messages: Vec<Message>,
    profile: usize,
    folder: Folder,
    selected: Option<MessageId>,
    /// `Some` while the search field is visible.
    search: Option<String>,
    swipe: Swipe,
    /// Accounts from the config, for sync and server actions.
    configs: Vec<Account>,
    recent_days: u32,
    store_path: Option<std::path::PathBuf>,
    /// Changes waiting to be sent to the server, oldest first.
    outbox: Vec<Action>,
    /// A batch of `outbox` is on its way to the server.
    sending: bool,
    main_window: window::Id,
    composers: BTreeMap<window::Id, Composer>,
    /// Compose windows closed while their mail was being sent, kept until
    /// the send is done: a failed send must not lose the mail.
    closed_sending: BTreeMap<window::Id, Composer>,
    /// When the open mail was opened, while its animation runs.
    opened_at: Option<Instant>,
    /// A short confirmation at the bottom, and when it appeared.
    toast: Option<(Toast, Instant)>,
    /// The latest animation frame; only advances while something moves.
    now: Instant,
    /// Addresses to complete in compose, best first.
    contacts: Vec<moth_core::model::Address>,
    /// The last deleted mail, for undo.
    last_delete: Option<Deleted>,
    /// Undo was pressed before the bin's copy was synced: do it then.
    undo_waiting: bool,
    /// Accounts to sync again once their running sync is done: the server
    /// reported changes meanwhile, which that sync may have missed.
    remote_pending: BTreeSet<String>,
    /// Caches and small state that only the view uses.
    view: ViewState,
}

/// What undo needs to find a deleted mail in the bin again.
#[derive(Debug, Clone)]
struct Deleted {
    account: String,
    message_id: String,
    folder: Folder,
    /// To tell copies with the same Message-ID apart.
    subject: String,
    date: i64,
}

/// A draft that could not be saved, to open again.
#[derive(Debug, Clone)]
struct SaveFailure {
    error: String,
    draft: Draft,
    source: Option<DraftSource>,
}

/// What only drawing needs: parsed letters and search text, cached so a
/// frame does not redo them, and the state of the list and animations.
#[derive(Default)]
struct ViewState {
    /// Each body as drawn, parsed once per message.
    letters: RefCell<HashMap<MessageId, Rc<Vec<letter::Shown>>>>,
    /// Each message's searchable text, lowercased and without accents.
    folded: RefCell<HashMap<MessageId, Rc<str>>>,
    /// When the selection last changed, to skip the open animation while
    /// stepping through the list.
    last_open: Option<Instant>,
    /// Since when a sync has been running without a pause.
    syncing_since: Option<Instant>,
    /// The sender's other mail under the pointer, lifted a little.
    hovered_sheet: Option<MessageId>,
    /// Compose windows asking whether to save or discard.
    asking: std::collections::HashSet<window::Id>,
    /// The list row under the pointer, so its faded edge matches.
    hovered: Option<MessageId>,
    /// How far the mail list is scrolled, and how tall it shows, once known.
    list_offset: f32,
    list_height: Option<f32>,
}

impl ViewState {
    /// Forgets the caches; the messages were read again.
    fn invalidate(&self) {
        self.letters.borrow_mut().clear();
        self.folded.borrow_mut().clear();
    }

    fn letter(&self, message: &Message) -> Rc<Vec<letter::Shown>> {
        self.letters
            .borrow_mut()
            .entry(message.id)
            .or_insert_with(|| Rc::new(letter::letter(&message.body, &message.subject)))
            .clone()
    }

    fn folded(&self, message: &Message) -> Rc<str> {
        self.folded
            .borrow_mut()
            .entry(message.id)
            .or_insert_with(|| searchable(message).into())
            .clone()
    }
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
    Key(window::Id, keyboard::Event),
    Profile(usize),
    Swipe(ScrollDelta),
    Folder(Folder),
    Open(MessageId),
    SearchStart,
    SearchChanged(String),
    /// Enter in the search field: open the first result.
    SearchSubmit,
    SearchEnd,
    ToggleFlag,
    Delete,
    Reply,
    ReplyAll,
    Forward,
    Compose,
    DragWindow(window::Id),
    WindowOpened(window::Id),
    WindowClosed(window::Id),
    ComposerEdit(window::Id, Field),
    ComposerShowCc(window::Id),
    /// Switch the sending account to the next one.
    ComposerAccount(window::Id),
    Send(window::Id),
    /// Ok carries the error from saving the copy to Sent, if that failed.
    SendDone(window::Id, Result<Option<String>, String>),
    /// Open the file picker for this compose window.
    ComposerAttach(window::Id),
    ComposerRemoveAttachment(window::Id, usize),
    Attached(window::Id, Result<Vec<Attachment>, String>),
    FileDropped(window::Id, std::path::PathBuf),
    /// Close the compose window without saving, and delete its saved draft.
    DiscardDraft(window::Id),
    /// A draft was saved to this account, or could not be and comes back.
    DraftSaved(String, Result<(), Box<SaveFailure>>),
    /// A draft was deleted on the server, or could not be.
    DraftDiscarded(String, Result<(), String>),
    /// The pointer is over one of the sender's other mails (or left it).
    HoverSheet(Option<MessageId>),
    /// The compose window's ×: closes at once when nothing would be lost,
    /// else asks to save or discard (pressed again, it stops asking).
    CloseRequested(window::Id),
    /// Close the compose window and keep what was written as a draft.
    CloseSave(window::Id),
    /// Take the nth address suggestion in this compose window.
    ComposerComplete(window::Id, usize),
    /// An animation frame (only subscribed to while something moves).
    Frame(Instant),
    /// The mail list scrolled or changed size.
    ListScrolled(scrollable::Viewport),
    /// The pointer entered (`true`) or left a row of the mail list.
    HoverRow(MessageId, bool),
    /// A mail has been open for READ_AFTER: mark it read if it still is.
    ReadAfterDelay(MessageId),
    /// Mark the selected mail unread, or read again.
    ToggleSeen,
    /// Bring the last deleted mail back from the bin.
    Undo,
    /// Save an attachment (by name) to Downloads and open it.
    OpenAttachment(MessageId, String),
    AttachmentSaved(Result<std::path::PathBuf, String>),
    /// A link in a body was clicked.
    Link(String),
    /// The server says this account's mail changed, or it is time to look.
    Remote(String),
    DraftLoaded(DraftSource, Result<Draft, String>),
    TrafficLightsHidden(usize),
    /// Ok carries a note on folders that were skipped, if any.
    Synced(String, Result<Option<String>, String>),
    /// Result of sending a batch: per account, an error if it failed, and
    /// whether the batch contained deletes.
    Sent(Vec<(String, Option<String>, bool)>),
}

impl Moth {
    fn new() -> (Self, Task<Msg>) {
        let (main_window, open) = window::open(window_settings());
        let open: Task<Msg> = open.discard();
        let mut moth = Self {
            accounts: Vec::new(),
            store: None,
            status: None,
            syncing: BTreeSet::new(),
            messages: Vec::new(),
            profile: 0,
            folder: Folder::Inbox,
            selected: None,
            search: None,
            swipe: Swipe::default(),
            configs: Vec::new(),
            recent_days: 0,
            store_path: None,
            outbox: Vec::new(),
            sending: false,
            main_window,
            composers: BTreeMap::new(),
            closed_sending: BTreeMap::new(),
            remote_pending: Default::default(),
            last_delete: None,
            undo_waiting: false,
            contacts: Vec::new(),
            toast: None,
            now: Instant::now(),
            opened_at: None,
            view: ViewState::default(),
        };

        // A missing config is not an error: Moth shows demo mail until accounts
        // are configured.
        let config = match Config::default_path() {
            Ok(path) if !path.exists() => {
                // Say so: demo mail is easy to mistake for real mail.
                moth.status = Some(format!("Demo mail: no config at {}", path.display()));
                None
            }
            Ok(path) => Config::load(&path)
                .map_err(|e| moth.status = Some(e.to_string()))
                .ok(),
            Err(e) => {
                moth.status = Some(e.to_string());
                None
            }
        };
        if let Some(config) = &config {
            style::init(style::Palette::from_theme(&config.theme));
        }
        let config = config.filter(|c| !c.accounts.is_empty());

        let Some(config) = config else {
            moth.accounts = vec!["iCloud".into(), "cyon".into()];
            moth.messages = demo::messages(&moth.accounts);
            moth.select_first();
            return (moth, open);
        };

        moth.accounts = config.accounts.iter().map(|a| a.name.clone()).collect();
        let store_path = match Store::default_path() {
            Ok(path) => path,
            Err(e) => {
                moth.status = Some(e.to_string());
                return (moth, open);
            }
        };
        match Store::open(&store_path) {
            Ok(mut store) => {
                let names: Vec<&str> = config.accounts.iter().map(|a| a.name.as_str()).collect();
                if let Err(e) = store.keep_accounts(&names) {
                    moth.status = Some(e.to_string());
                }
                moth.store = Some(store);
            }
            Err(e) => {
                moth.status = Some(e.to_string());
                return (moth, open);
            }
        }
        moth.configs = config.accounts.clone();
        moth.recent_days = config.settings.recent_days;
        moth.store_path = Some(store_path.clone());
        moth.reload();
        moth.select_first();

        let tasks: Vec<_> = config
            .accounts
            .iter()
            .map(|account| moth.sync(&account.name))
            .collect();
        (moth, Task::batch(std::iter::once(open).chain(tasks)))
    }

    /// Re-reads all messages from the store, keeping the selection if it
    /// still exists.
    fn reload(&mut self) {
        let Some(store) = &self.store else { return };
        match store.messages() {
            Ok(messages) => self.messages = messages,
            Err(e) => self.status = Some(e.to_string()),
        }
        self.view.invalidate();
        let me: Vec<&str> = self.configs.iter().map(|a| a.address.as_str()).collect();
        self.contacts = moth_core::model::contacts(&self.messages, &me);
        if self
            .selected
            .is_some_and(|id| !self.messages.iter().any(|m| m.id == id))
        {
            self.selected = None;
        }
    }

    fn title(&self, id: window::Id) -> String {
        match self.composers.get(&id) {
            Some(c) if !c.draft.subject.trim().is_empty() => c.draft.subject.trim().to_owned(),
            Some(_) => "New message".into(),
            None => "Moth".into(),
        }
    }

    /// The account new mail is sent from: the current profile's, else the
    /// first one.
    fn compose_account(&self) -> String {
        match self.profile {
            0 => self.accounts.first().cloned().unwrap_or_default(),
            i => self.accounts[i - 1].clone(),
        }
    }

    fn open_composer(&mut self, draft: Draft) -> Task<Msg> {
        self.open_composer_window(draft).1
    }

    fn open_composer_window(&mut self, draft: Draft) -> (window::Id, Task<Msg>) {
        let composer = Composer::new(draft);
        let (id, open) = window::open(compose::window_settings());
        let focus = iced::widget::operation::focus(composer.first_field(id));
        self.composers.insert(id, composer);
        (id, open.discard().chain(focus))
    }

    /// Opens the compose window that screenshot mode asked for.
    fn screenshot_compose(&mut self) -> Task<Msg> {
        if screenshot::ask() {
            let (id, open) = self.open_composer_window(Draft::new(&self.compose_account()));
            if let Some(c) = self.composers.get_mut(&id) {
                c.edit(compose::Field::Subject("Climbing on Saturday?".into()));
            }
            self.view.asking.insert(id);
            return open;
        }
        if let Some(typed) = screenshot::complete() {
            let (id, open) = self.open_composer_window(Draft::new(&self.compose_account()));
            if let Some(c) = self.composers.get_mut(&id) {
                c.edit(compose::Field::To(typed));
            }
            return open;
        }
        if screenshot::forward()
            && let Some(m) = self.messages.iter().find(|m| !m.attachments.is_empty())
        {
            self.selected = Some(m.id);
            return self.update(Msg::Forward);
        }
        self.update(Msg::Reply)
    }

    fn show(&mut self, toast: Toast) {
        self.toast = Some((toast, Instant::now()));
    }

    /// The toast, fading in and out, floating at the bottom of the reader.
    fn toast_view(&self) -> Option<Element<'_, Msg>> {
        let (toast, since) = self.toast.as_ref()?;
        let t = self.clock().saturating_duration_since(*since).as_secs_f32();
        let total = toast.duration().as_secs_f32();
        // Ease in over 0.18 s, hold, ease out over the last 0.45 s.
        let alpha = (t / 0.18).min(1.0).min(((total - t) / 0.45).max(0.0));
        let alpha = alpha * alpha * (3.0 - 2.0 * alpha);
        let fade = move |c: iced::Color| iced::Color {
            a: c.a * alpha,
            ..c
        };
        let mut pill = row![
            text(toast.text)
                .size(13)
                .font(style::text(Weight::Semibold))
                .color(fade(style::text_color()))
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if let Some(hint) = toast.hint {
            // "z to undo": the key in the text colour, the rest quiet.
            let (key, rest) = hint.split_once(' ').unwrap_or((hint, ""));
            let hint: Vec<text::Span<'_, ()>> = vec![
                span(key)
                    .font(style::text(Weight::Semibold))
                    .color(fade(style::text_color())),
                span(format!(" {rest}")).color(fade(style::muted())),
            ];
            pill = pill.push(rich_text(hint).size(12));
        }
        let pill = container(pill)
            .padding([9, 16])
            .style(move |_theme: &Theme| container::Style {
                background: Some(fade(style::palette().raised).into()),
                border: iced::Border::default().rounded(18),
                shadow: iced::Shadow {
                    color: fade(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.35)),
                    offset: iced::Vector::new(0.0, 6.0),
                    blur_radius: 18.0,
                },
                ..container::Style::default()
            });
        // Rises a few points as it appears.
        let lift = 22.0 + 6.0 * alpha;
        Some(
            container(pill)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::End)
                .padding(iced::Padding::new(0.0).bottom(lift))
                .into(),
        )
    }

    /// "Syncing", breathing softly next to the title while a sync takes a
    /// while.
    fn sync_pulse(&self) -> Element<'_, Msg> {
        let shown = self
            .view
            .syncing_since
            .map(|since| since + SYNC_SHOW_AFTER)
            .filter(|&from| !self.syncing.is_empty() && self.now >= from);
        let Some(from) = shown else {
            return space().into();
        };
        // Starts at its quietest, so it eases in.
        let t = self.now.saturating_duration_since(from).as_secs_f32();
        let breath = 0.5 - 0.5 * (t * std::f32::consts::TAU / 1.8).cos();
        let alpha = 0.35 + 0.45 * breath;
        text("Syncing")
            .size(12)
            .font(style::text(Weight::Semibold))
            .color(iced::Color {
                a: alpha,
                ..style::muted()
            })
            .into()
    }

    /// The time to draw animations at: the latest frame, or now if frames
    /// lag behind (the view then still shows the right moment).
    fn clock(&self) -> Instant {
        self.now.max(Instant::now())
    }

    /// How far the open animation is, 0 to 1, eased.
    fn open_progress(&self) -> f32 {
        let Some(at) = self.opened_at else {
            return 1.0;
        };
        let t = (self.clock().saturating_duration_since(at).as_secs_f32()
            / OPEN_TIME.as_secs_f32())
        .clamp(0.0, 1.0);
        // Ease out: quick at first, settling gently.
        1.0 - (1.0 - t).powi(3)
    }

    fn is_draft(&self, id: MessageId) -> bool {
        self.messages
            .iter()
            .any(|m| m.id == id && m.folder == Folder::Drafts)
    }

    /// Opens a saved draft in a compose window. The stored copy lacks
    /// attachments, so it is loaded from the server.
    fn edit_draft(&mut self, id: MessageId) -> Task<Msg> {
        // Already open: nothing to do.
        if self
            .composers
            .values()
            .any(|c| c.source.as_ref().is_some_and(|s| s.id == id))
        {
            return Task::none();
        }
        let server = self
            .store
            .as_ref()
            .and_then(|s| s.locate(id).ok().flatten());
        let account = server
            .as_ref()
            .and_then(|t| self.configs.iter().find(|a| a.name == t.account))
            .cloned();
        match (server, account) {
            (Some(target), Some(account)) => Task::perform(
                async move {
                    let draft = drafts::load(&account, &target)
                        .await
                        .map_err(|e| format!("Could not open the draft: {e}"));
                    (target, draft)
                },
                move |(target, result)| {
                    let source = DraftSource {
                        id,
                        server: Some(target),
                    };
                    Msg::DraftLoaded(source, result)
                },
            ),
            // Demo mode: build it from what is stored locally.
            _ => {
                let Some(m) = self.messages.iter().find(|m| m.id == id) else {
                    return Task::none();
                };
                let draft = Draft {
                    account: m.account.clone(),
                    to: m
                        .to
                        .iter()
                        .map(|a| a.email.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    subject: m.subject.clone(),
                    body: m.body.clone(),
                    ..Draft::default()
                };
                let source = DraftSource { id, server: None };
                self.update(Msg::DraftLoaded(source, Ok(draft)))
            }
        }
    }

    /// Saves a draft to the server, replacing the copy it was opened from.
    /// If that fails the draft comes back with [`Msg::DraftSaved`] to be
    /// opened again. When `quitting` there is no window left for that, so it
    /// is written to a local file instead. `None` in demo mode.
    fn save_draft(
        &self,
        draft: Draft,
        source: Option<DraftSource>,
        quitting: bool,
    ) -> Option<Task<Msg>> {
        let account = self
            .configs
            .iter()
            .find(|a| a.name == draft.account)?
            .clone();
        let name = account.name.clone();
        Some(Task::perform(
            async move {
                let replaces = source.as_ref().and_then(|s| s.server.as_ref());
                let Err(e) = drafts::save(&account, &draft, replaces).await else {
                    return Ok(());
                };
                let error = e.to_string();
                if quitting {
                    // No window to open it in again.
                    keep_locally(&account, &draft, &error);
                    return Ok(());
                }
                Err(Box::new(SaveFailure {
                    error,
                    draft,
                    source,
                }))
            },
            move |result| Msg::DraftSaved(name.clone(), result),
        ))
    }

    /// Deletes a saved draft (selected in the list) locally at once and on
    /// the server. A compose window that has it open keeps its text, which
    /// is then saved as a new draft.
    fn discard_draft(&mut self, id: MessageId) -> Task<Msg> {
        let server = self
            .store
            .as_ref()
            .and_then(|s| s.locate(id).ok().flatten());
        for c in self
            .composers
            .values_mut()
            .chain(self.closed_sending.values_mut())
        {
            if c.source.as_ref().is_some_and(|s| s.id == id) {
                c.source = None;
            }
        }
        self.discard_source(DraftSource { id, server })
    }

    /// Deletes the saved draft a compose window was opened from, locally and
    /// on the server where it was when the window opened.
    fn discard_source(&mut self, source: DraftSource) -> Task<Msg> {
        let id = source.id;
        if let Some(store) = &mut self.store {
            store.forget(id).ok();
        }
        if self.selected == Some(id) {
            self.selected = self.neighbour_after_removal();
        }
        self.messages.retain(|m| m.id != id);
        let Some(target) = source.server else {
            return Task::none();
        };
        let Some(account) = self
            .configs
            .iter()
            .find(|a| a.name == target.account)
            .cloned()
        else {
            return Task::none();
        };
        let name = account.name.clone();
        Task::perform(
            async move {
                drafts::discard(&account, &target)
                    .await
                    .map_err(|e| e.to_string())
            },
            move |result| Msg::DraftDiscarded(name.clone(), result),
        )
    }

    /// Opens a compose window again for mail that could not be sent or
    /// saved, with the error shown, so nothing is lost.
    fn reopen(&mut self, draft: Draft, source: Option<DraftSource>, error: String) -> Task<Msg> {
        let (window, open) = self.open_composer_window(draft);
        if let Some(c) = self.composers.get_mut(&window) {
            c.source = source;
            c.error = Some(error);
            c.mark_unsaved();
        }
        open
    }

    /// A send finished. `closed` is the composer if its window was closed
    /// while sending.
    fn send_done(
        &mut self,
        id: window::Id,
        closed: Option<Composer>,
        result: Result<Option<String>, String>,
    ) -> Task<Msg> {
        match result {
            Ok(copy_error) => {
                self.toast = Some((Toast::plain("Sent"), Instant::now()));
                let (account, source) = match (closed, self.composers.get_mut(&id)) {
                    (Some(c), _) => (c.draft.account.clone(), c.source),
                    (None, Some(c)) => {
                        c.done = true;
                        (c.draft.account.clone(), c.source.clone())
                    }
                    (None, None) => return Task::none(),
                };
                if let Some(e) = copy_error {
                    self.status = Some(format!("Sent, but no copy saved to Sent: {e}"));
                }
                // Removing a sent draft syncs afterwards by itself.
                let after = match source {
                    Some(draft) => self.discard_source(draft),
                    None => self.sync(&account),
                };
                Task::batch([window::close(id), after])
            }
            Err(e) => match closed {
                // The window is gone: bring the mail back rather than lose it.
                Some(c) => {
                    self.status = Some(format!("Not sent: {e}"));
                    self.reopen(c.draft(), c.source, e)
                }
                None => {
                    if let Some(c) = self.composers.get_mut(&id) {
                        c.sending = false;
                        c.error = Some(e);
                    }
                    Task::none()
                }
            },
        }
    }

    /// Fetches the attachments of a stored message, for forwarding. `None`
    /// in demo mode or when the message is not on a server.
    fn forward_attachments(
        &self,
        id: MessageId,
    ) -> Option<impl std::future::Future<Output = Result<Vec<Attachment>, String>> + use<>> {
        let target = self.store.as_ref()?.locate(id).ok()??;
        let account = self
            .configs
            .iter()
            .find(|a| a.name == target.account)?
            .clone();
        Some(async move {
            send::fetch_attachments(&account, &target)
                .await
                .map_err(|e| format!("Could not fetch the attachments: {e}"))
        })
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
        let words = self.search.as_deref().map(query_words).unwrap_or_default();
        let mut list: Vec<&Message> = self
            .messages
            .iter()
            .filter(|m| self.in_profile(m))
            .filter(|m| match &self.search {
                Some(query) if !query.is_empty() => {
                    m.folder != Folder::Trash && contains_words(&self.view.folded(m), &words)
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
    /// Shows a message the user chose. It counts as read once it has been
    /// open for a moment: stepping through the list does not mark
    /// everything read on the way.
    fn open(&mut self, id: MessageId) -> Task<Msg> {
        self.selected = Some(id);
        match self.messages.iter().find(|m| m.id == id) {
            Some(message) if !message.seen => {
                // Made lazily: the timer needs the runtime, which only
                // exists once the task runs.
                Task::perform(async { tokio::time::sleep(READ_AFTER).await }, move |()| {
                    Msg::ReadAfterDelay(id)
                })
            }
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
        self.try_change(id, change).unwrap_or_else(Task::none)
    }

    /// Like [`Moth::change`]; `None` if nothing changed (the reason, if
    /// worth telling, is in the status line).
    fn try_change(&mut self, id: MessageId, change: Change) -> Option<Task<Msg>> {
        let index = self.messages.iter().position(|m| m.id == id)?;
        let folder = self.messages[index].folder;
        match change {
            Change::Delete if folder == Folder::Trash => return None,
            Change::Restore(_) if folder != Folder::Trash => return None,
            _ => {}
        }
        // Find it on the server first: a change that cannot reach the
        // server is not shown either. Mail just restored from the bin, for
        // one, has no stored copy until the next sync brings it back.
        let target = match self.store.as_ref().map(|store| store.locate(id)) {
            None => None, // Demo mode: local only.
            Some(Ok(Some(target))) => Some(target),
            Some(Ok(None)) => {
                self.status = Some("That mail is still being moved; try again in a moment".into());
                return None;
            }
            Some(Err(e)) => {
                self.status = Some(e.to_string());
                return None;
            }
        };
        let message = &mut self.messages[index];
        match change {
            Change::Seen(on) => message.seen = on,
            Change::Flagged(on) => message.flagged = on,
            Change::Delete => message.folder = Folder::Trash,
            Change::Restore(folder) => message.folder = folder,
        }

        let (Some(store), Some(target)) = (&mut self.store, target) else {
            return Some(Task::none());
        };
        let stored = match change {
            Change::Seen(on) => store.set_seen(id, on),
            Change::Flagged(on) => store.set_flagged(id, on),
            // The message reappears in trash, under its new UID, with the
            // sync that follows the delete.
            Change::Delete | Change::Restore(_) => store.forget(id),
        };
        if let Err(e) = stored {
            self.status = Some(e.to_string());
        }
        if change == Change::Delete {
            self.messages.remove(index);
        }
        self.outbox.push(Action { target, change });
        Some(self.send())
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
                    let deletes = actions
                        .iter()
                        .any(|a| matches!(a.change, Change::Delete | Change::Restore(_)));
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
        if !self.syncing.insert(account.name.clone()) {
            // Already syncing: go again once that is done, as it may have
            // missed whatever this sync was for.
            self.remote_pending.insert(account.name.clone());
            return Task::none();
        }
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

    /// Opening another mail starts at its top, with the open animation.
    fn update(&mut self, msg: Msg) -> Task<Msg> {
        let before = self.selected;
        let task = self.handle(msg);
        if self.selected != before {
            // The clicked sheet moved away; the pointer never "left" it.
            self.view.hovered_sheet = None;
        }
        if self.selected != before && self.selected.is_some() {
            // Stepping through the list quickly (holding j) does not bob.
            let now = Instant::now();
            let quick = self
                .view
                .last_open
                .is_some_and(|at| now.duration_since(at) < OPEN_SKIP);
            self.opened_at = (!quick).then_some(now);
            self.view.last_open = Some(now);
            return Task::batch([
                task,
                operation::snap_to(READER_ID, scrollable::RelativeOffset::START),
                self.reveal_selection(),
            ]);
        }
        task
    }

    /// Scrolls the mail list just enough to show the selected row.
    fn reveal_selection(&mut self) -> Task<Msg> {
        let Some(index) = self
            .selected
            .and_then(|id| self.visible().iter().position(|m| m.id == id))
        else {
            return Task::none();
        };
        let offset = self.view.list_offset;
        let to = list_offset_showing(index, offset, self.view.list_height);
        if to == offset {
            return Task::none();
        }
        self.view.list_offset = to;
        operation::scroll_to(
            LIST_ID,
            scrollable::AbsoluteOffset {
                x: None,
                y: Some(to),
            },
        )
    }

    fn handle(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Key(id, event) => {
                let cmd_w = matches!(&event, keyboard::Event::KeyPressed { key, modifiers, .. }
                    if modifiers.command() && key.as_ref() == Key::Character("w"));
                if id == self.main_window {
                    if cmd_w {
                        return window::close(id);
                    }
                    return self.key(event);
                }
                // In compose, Cmd+W asks like the × does.
                if cmd_w {
                    return self.update(Msg::CloseRequested(id));
                }
                if let keyboard::Event::KeyPressed { key, modifiers, .. } = &event {
                    match key.as_ref() {
                        Key::Named(Named::Enter) if modifiers.command() => {
                            return self.update(Msg::Send(id));
                        }
                        // Esc asks to save or discard, like the ×; again, it
                        // stops asking.
                        Key::Named(Named::Escape) => return self.update(Msg::CloseRequested(id)),
                        // Tab takes an address suggestion if one shows, else
                        // moves on: To, Cc, Subject, body.
                        Key::Named(Named::Tab) => {
                            let suggesting = self
                                .composers
                                .get(&id)
                                .is_some_and(|c| !c.suggestions(&self.contacts).is_empty());
                            if suggesting && !modifiers.shift() {
                                return self.update(Msg::ComposerComplete(id, 0));
                            }
                            return if modifiers.shift() {
                                iced::widget::operation::focus_previous()
                            } else {
                                iced::widget::operation::focus_next()
                            };
                        }
                        _ => {}
                    }
                }
            }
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
            Msg::Open(id) => {
                if self.is_draft(id) {
                    self.selected = Some(id);
                    return self.edit_draft(id);
                }
                return self.open(id);
            }
            Msg::DraftLoaded(source, result) => match result {
                Ok(draft) => {
                    let (window, open) = self.open_composer_window(draft);
                    if let Some(c) = self.composers.get_mut(&window) {
                        c.source = Some(source);
                    }
                    return open;
                }
                Err(e) => self.status = Some(e),
            },
            Msg::ComposerComplete(id, index) => {
                let Some(c) = self.composers.get_mut(&id) else {
                    return Task::none();
                };
                let Some(address) = c
                    .suggestions(&self.contacts)
                    .get(index)
                    .map(|a| (*a).clone())
                else {
                    return Task::none();
                };
                let field = match c.complete(&address) {
                    Some(compose::Recipients::To) => "to",
                    Some(compose::Recipients::Cc) => "cc",
                    None => return Task::none(),
                };
                let field = compose::field_id(id, field);
                return Task::batch([
                    iced::widget::operation::focus(field.clone()),
                    iced::widget::operation::move_cursor_to_end(field),
                ]);
            }
            Msg::CloseRequested(id) => {
                let Some(c) = self.composers.get(&id) else {
                    return Task::none();
                };
                if self.view.asking.remove(&id) {
                    return Task::none();
                }
                // Nothing new written: just close (an opened draft stays).
                if c.unsaved().is_none() {
                    return window::close(id);
                }
                self.view.asking.insert(id);
            }
            Msg::CloseSave(id) => {
                self.view.asking.remove(&id);
                // Closing saves what changed.
                return window::close(id);
            }
            Msg::ListScrolled(viewport) => {
                self.view.list_offset = viewport.absolute_offset().y;
                let first = self.view.list_height.is_none();
                self.view.list_height = Some(viewport.bounds().height);
                // A selection made before the list was measured.
                if first {
                    return self.reveal_selection();
                }
            }
            Msg::HoverSheet(id) => self.view.hovered_sheet = id,
            Msg::ReadAfterDelay(id) => {
                let still_open = self.selected == Some(id);
                let unread = self.messages.iter().any(|m| m.id == id && !m.seen);
                if still_open && unread {
                    return self.change(id, Change::Seen(true));
                }
            }
            Msg::HoverRow(id, inside) => {
                if inside {
                    self.view.hovered = Some(id);
                } else if self.view.hovered == Some(id) {
                    self.view.hovered = None;
                }
            }
            Msg::Frame(at) => {
                self.now = at;
                if self.syncing.is_empty() {
                    self.view.syncing_since = None;
                } else {
                    self.view.syncing_since.get_or_insert(at);
                }
                if self
                    .opened_at
                    .is_some_and(|since| at.saturating_duration_since(since) >= OPEN_TIME)
                {
                    self.opened_at = None;
                }
                if self
                    .toast
                    .as_ref()
                    .is_some_and(|(toast, since)| at.duration_since(*since) >= toast.duration())
                {
                    self.toast = None;
                }
            }
            Msg::ToggleSeen => {
                if let Some(m) = self.selected() {
                    let (id, seen) = (m.id, m.seen);
                    self.show(if seen {
                        Toast::plain("Marked as unread")
                    } else {
                        Toast::plain("Marked as read")
                    });
                    return self.change(id, Change::Seen(!seen));
                }
            }
            Msg::Undo => {
                let Some(deleted) = self.last_delete.clone() else {
                    return Task::none();
                };
                let Some(id) = self.in_trash(&deleted) else {
                    // The bin's copy is known once the sync after the delete
                    // is done: undo then, by itself.
                    self.undo_waiting = true;
                    self.show(Toast::plain("Undoing\u{2026}"));
                    return Task::none();
                };
                self.undo_waiting = false;
                self.status = None;
                let folder = deleted.folder;
                let Some(task) = self.try_change(id, Change::Restore(folder)) else {
                    return Task::none();
                };
                self.last_delete = None;
                self.folder = folder;
                self.search = None;
                self.selected = Some(id);
                self.show(Toast::plain(match folder {
                    Folder::Sent => "Back in Sent",
                    Folder::Drafts => "Back in Drafts",
                    _ => "Back in Inbox",
                }));
                return task;
            }
            Msg::OpenAttachment(id, name) => {
                let target = self
                    .store
                    .as_ref()
                    .and_then(|s| s.locate(id).ok().flatten());
                let account = target
                    .as_ref()
                    .and_then(|t| self.configs.iter().find(|a| a.name == t.account))
                    .cloned();
                let (Some(target), Some(account)) = (target, account) else {
                    self.status = Some("Demo mode: no attachments to open.".into());
                    return Task::none();
                };
                self.status = Some(format!("Downloading {name}"));
                return Task::perform(
                    async move {
                        let attachments = send::fetch_attachments(&account, &target)
                            .await
                            .map_err(|e| format!("Could not download {name}: {e}"))?;
                        let attachment = attachments
                            .into_iter()
                            .find(|a| a.name == name)
                            .ok_or_else(|| format!("{name} is no longer on the server"))?;
                        save_download(&attachment.name, &attachment.data)
                            .map_err(|e| format!("Could not save {name}: {e}"))
                    },
                    Msg::AttachmentSaved,
                );
            }
            Msg::AttachmentSaved(result) => match result {
                Ok(path) => {
                    self.status = None;
                    self.show(Toast::plain("Saved to Downloads"));
                    links::open(&path.to_string_lossy());
                }
                Err(e) => self.status = Some(e),
            },
            Msg::Link(target) => {
                if let Some(address) = target.strip_prefix("mailto:") {
                    let mut draft = Draft::new(&self.compose_account());
                    // mailto:a@b.c?subject=... : keep just the address.
                    draft.to = address.split('?').next().unwrap_or_default().to_owned();
                    return self.open_composer(draft);
                }
                links::open(&target);
            }
            // A sync already running for the account goes again afterwards.
            Msg::Remote(account) => return self.sync(&account),
            Msg::DraftSaved(account, result) => {
                let sync = self.sync(&account);
                let failure = match result {
                    Ok(()) => {
                        self.show(Toast::plain("Saved as draft"));
                        return sync;
                    }
                    Err(failure) => *failure,
                };
                // Not saved: open it again so the text is not lost.
                self.status = Some(format!("Drafts: {}", failure.error));
                let error = format!("Could not save the draft: {}", failure.error);
                return Task::batch([sync, self.reopen(failure.draft, failure.source, error)]);
            }
            Msg::DraftDiscarded(account, result) => {
                if let Err(e) = result {
                    self.status = Some(format!("Drafts: {e}"));
                }
                return self.sync(&account);
            }
            Msg::DiscardDraft(id) => {
                let Some(c) = self.composers.get_mut(&id) else {
                    return Task::none();
                };
                c.done = true;
                self.view.asking.remove(&id);
                let source = c.source.clone();
                let close = window::close(id);
                let Some(source) = source else {
                    self.show(Toast::plain("Discarded"));
                    return close;
                };
                self.show(Toast::plain("Draft deleted"));
                return Task::batch([close, self.discard_source(source)]);
            }
            Msg::SearchStart => {
                self.search.get_or_insert_default();
                return operation::focus(SEARCH_ID);
            }
            Msg::SearchChanged(query) => {
                self.search = Some(query);
                self.select_first();
            }
            Msg::SearchSubmit => {
                // Leave the field so j/k, r, d... work on the results.
                let unfocus = operation::focus("nothing");
                let Some(first) = self.visible().first().map(|m| m.id) else {
                    return unfocus;
                };
                return Task::batch([unfocus, self.update(Msg::Open(first))]);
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
                // Drafts are thrown away, not kept in the bin.
                if message.folder == Folder::Drafts {
                    self.show(Toast::plain("Draft deleted"));
                    return self.discard_draft(id);
                }
                let next = self.neighbour_after_removal();
                let deleted = message.message_id.as_ref().map(|message_id| Deleted {
                    account: message.account.clone(),
                    message_id: message_id.clone(),
                    folder: message.folder,
                    subject: message.subject.clone(),
                    date: message.date,
                });
                let undoable = deleted.is_some();
                let Some(task) = self.try_change(id, Change::Delete) else {
                    return Task::none();
                };
                // Undo is for this delete only, even if this mail cannot be
                // found again (no Message-ID).
                self.last_delete = deleted;
                self.undo_waiting = false;
                self.selected = next;
                self.show(if undoable {
                    Toast::with_hint("Moved to bin", "z to undo")
                } else {
                    Toast::plain("Moved to bin")
                });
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
            Msg::Compose => return self.open_composer(Draft::new(&self.compose_account())),
            Msg::Reply | Msg::ReplyAll | Msg::Forward => {
                let Some(message) = self.selected() else {
                    return Task::none();
                };
                let me = self
                    .configs
                    .iter()
                    .find(|a| a.name == message.account)
                    .map_or("", |a| a.address.as_str());
                let account = &message.account;
                let draft = match msg {
                    Msg::Reply => Draft::reply(message, account, me),
                    Msg::ReplyAll => Draft::reply_all(message, account, me),
                    _ => Draft::forward(message, account),
                };
                // A forward carries the original's attachments. Sync keeps
                // only names, so fetch the whole message from the server.
                let fetch = match (&msg, message.attachments.is_empty()) {
                    (Msg::Forward, false) => self.forward_attachments(message.id),
                    _ => None,
                };
                let (id, open) = self.open_composer_window(draft);
                let Some(fetch) = fetch else { return open };
                if let Some(c) = self.composers.get_mut(&id) {
                    c.loading_attachments = true;
                }
                return Task::batch([
                    open,
                    Task::perform(fetch, move |result| Msg::Attached(id, result)),
                ]);
            }
            Msg::ComposerEdit(id, field) => {
                if let Some(c) = self.composers.get_mut(&id) {
                    c.edit(field);
                }
            }
            Msg::ComposerShowCc(id) => {
                if let Some(c) = self.composers.get_mut(&id) {
                    c.show_cc = true;
                    return iced::widget::operation::focus(compose::field_id(id, "cc"));
                }
            }
            Msg::ComposerAccount(id) => {
                let accounts = &self.accounts;
                if let Some(c) = self.composers.get_mut(&id) {
                    let i = accounts.iter().position(|a| *a == c.draft.account);
                    let next = i.map_or(0, |i| (i + 1) % accounts.len());
                    if let Some(name) = accounts.get(next) {
                        c.draft.account = name.clone();
                    }
                }
            }
            Msg::Send(id) => {
                let Some(c) = self.composers.get_mut(&id) else {
                    return Task::none();
                };
                if c.sending {
                    return Task::none();
                }
                // The button is off meanwhile, but Cmd+Enter is not.
                if c.loading_attachments {
                    c.error = Some("Wait until the attachments have loaded.".into());
                    return Task::none();
                }
                let draft = c.draft();
                let Some(account) = self.configs.iter().find(|a| a.name == draft.account) else {
                    c.error = Some("Demo mode: configure an account to send mail.".into());
                    return Task::none();
                };
                // Check the addresses before going to the network.
                if let Err(e) = draft.build(account) {
                    c.error = Some(e.to_string());
                    return Task::none();
                }
                c.sending = true;
                c.error = None;
                let account = account.clone();
                return Task::perform(
                    async move {
                        send::send(&account, &draft)
                            .await
                            .map(|sent| sent.copy_error)
                            .map_err(|e| e.to_string())
                    },
                    move |result| Msg::SendDone(id, result),
                );
            }
            Msg::SendDone(id, result) => {
                let closed = self.closed_sending.remove(&id);
                return self.send_done(id, closed, result);
            }
            Msg::ComposerAttach(id) => {
                return Task::perform(
                    async {
                        let Some(files) = rfd::AsyncFileDialog::new().pick_files().await else {
                            return Ok(Vec::new());
                        };
                        let mut attachments = Vec::new();
                        for file in files {
                            attachments.push(Attachment::new(file.file_name(), file.read().await));
                        }
                        Ok(attachments)
                    },
                    move |result| Msg::Attached(id, result),
                );
            }
            Msg::FileDropped(id, path) => {
                if self.composers.contains_key(&id) {
                    let result = Attachment::from_path(&path)
                        .map(|a| vec![a])
                        .map_err(|e| format!("{}: {e}", path.display()));
                    return self.update(Msg::Attached(id, result));
                }
            }
            Msg::Attached(id, result) => {
                if let Some(c) = self.composers.get_mut(&id) {
                    let fetched = std::mem::take(&mut c.loading_attachments);
                    match result {
                        Ok(attachments) if fetched => c.attachments_loaded(attachments),
                        Ok(attachments) => c.draft.attachments.extend(attachments),
                        Err(e) => c.error = Some(e),
                    }
                }
            }
            Msg::ComposerRemoveAttachment(id, index) => {
                if let Some(c) = self.composers.get_mut(&id)
                    && index < c.draft.attachments.len()
                {
                    c.draft.attachments.remove(index);
                }
            }
            Msg::WindowClosed(id) => {
                self.view.asking.remove(&id);
                if id == self.main_window {
                    // Save what is still being written before quitting, and
                    // mail still being sent: the send may not finish.
                    let open = std::mem::take(&mut self.composers);
                    let sending = std::mem::take(&mut self.closed_sending);
                    let saves: Vec<_> = open
                        .into_values()
                        .chain(sending.into_values())
                        .filter_map(|c| {
                            let draft = if c.sending {
                                Some(c.draft())
                            } else {
                                c.unsaved()
                            };
                            self.save_draft(draft?, c.source, true)
                        })
                        .collect();
                    return Task::batch(saves).chain(iced::exit());
                }
                let Some(c) = self.composers.remove(&id) else {
                    return Task::none();
                };
                if c.sending {
                    // Keep it until the send is done, in case it fails.
                    self.closed_sending.insert(id, c);
                } else if let Some(draft) = c.unsaved()
                    && let Some(save) = self.save_draft(draft, c.source, false)
                {
                    return save;
                }
            }
            Msg::DragWindow(id) => return window::drag(id),
            #[cfg(target_os = "macos")]
            Msg::WindowOpened(id) => {
                let hide =
                    window::run(id, macos::hide_traffic_lights).map(Msg::TrafficLightsHidden);
                if let Some(subject) = screenshot::open()
                    && id == self.main_window
                    && let Some(m) = self.messages.iter().find(|m| m.subject.contains(&subject))
                {
                    self.selected = Some(m.id);
                }
                if screenshot::toast() && id == self.main_window {
                    self.show(Toast::with_hint("Moved to bin", "z to undo"));
                }
                if screenshot::sent() && id == self.main_window {
                    self.folder = Folder::Sent;
                    self.select_first();
                }
                let shoot = if screenshot::compose() == (id != self.main_window) {
                    screenshot::after_open(id)
                } else {
                    Task::none()
                };
                let reply = if screenshot::compose() && id == self.main_window {
                    self.screenshot_compose()
                } else {
                    Task::none()
                };
                return Task::batch([hide, shoot, reply]);
            }
            #[cfg(not(target_os = "macos"))]
            Msg::WindowOpened(id) => {
                if let Some(subject) = screenshot::open()
                    && id == self.main_window
                    && let Some(m) = self.messages.iter().find(|m| m.subject.contains(&subject))
                {
                    self.selected = Some(m.id);
                }
                if screenshot::toast() && id == self.main_window {
                    self.show(Toast::with_hint("Moved to bin", "z to undo"));
                }
                if screenshot::sent() && id == self.main_window {
                    self.folder = Folder::Sent;
                    self.select_first();
                }
                let shoot = if screenshot::compose() == (id != self.main_window) {
                    screenshot::after_open(id)
                } else {
                    Task::none()
                };
                let reply = if screenshot::compose() && id == self.main_window {
                    self.screenshot_compose()
                } else {
                    Task::none()
                };
                return Task::batch([shoot, reply]);
            }
            Msg::TrafficLightsHidden(count) => {
                if count != 3 {
                    eprintln!("moth: hid {count} of 3 window buttons");
                } else if cfg!(feature = "screenshot") {
                    eprintln!("moth: window buttons hidden");
                }
            }
            Msg::Synced(account, result) => {
                self.syncing.remove(&account);
                match result {
                    Ok(Some(note)) => self.status = Some(format!("{account}: {note}")),
                    Ok(None) => {
                        if self.syncing.is_empty() {
                            self.status = None;
                        }
                    }
                    Err(e) => self.status = Some(format!("{account}: {e}")),
                }
                self.reload();
                if self.selected.is_none() {
                    self.select_first();
                }
                let mut tasks = Vec::new();
                // An undo asked for before the bin's copy was known.
                if self.undo_waiting
                    && let Some(deleted) = &self.last_delete
                    && deleted.account == account
                    && self.in_trash(deleted).is_some()
                {
                    tasks.push(self.update(Msg::Undo));
                }
                if self.remote_pending.remove(&account) {
                    tasks.push(self.sync(&account));
                }
                return Task::batch(tasks);
            }
        }
        Task::none()
    }

    /// The deleted mail in the bin, once the sync after the delete brought
    /// it there under a new UID. Copies with the same Message-ID (a mail
    /// sent to several of your addresses) are told apart by subject and
    /// date.
    fn in_trash(&self, deleted: &Deleted) -> Option<MessageId> {
        self.messages
            .iter()
            .filter(|m| {
                m.account == deleted.account
                    && m.folder == Folder::Trash
                    && m.message_id.as_deref() == Some(deleted.message_id.as_str())
            })
            .max_by_key(|m| (m.subject == deleted.subject, m.date == deleted.date))
            .map(|m| m.id)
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
        // Match what the key types, not the key itself: on a Swiss keyboard
        // `/` is Shift+7 and `[` is Option+5.
        let keyboard::Event::KeyPressed {
            modified_key,
            modifiers,
            ..
        } = event
        else {
            return Task::none();
        };
        if modifiers.command() || modifiers.control() {
            return Task::none();
        }
        let msg = match modified_key.as_ref() {
            Key::Named(Named::Escape) if self.search.is_some() => Msg::SearchEnd,
            Key::Named(Named::Enter) => match self.selected {
                Some(id) if self.is_draft(id) => Msg::Open(id),
                _ => return Task::none(),
            },
            Key::Named(Named::ArrowDown) | Key::Character("j") => return self.move_selection(1),
            Key::Named(Named::ArrowUp) | Key::Character("k") => return self.move_selection(-1),
            Key::Named(Named::Delete | Named::Backspace) | Key::Character("d") => Msg::Delete,
            Key::Character("/") => Msg::SearchStart,
            Key::Character("s") => Msg::ToggleFlag,
            Key::Character("r") => Msg::Reply,
            Key::Character("a") => Msg::ReplyAll,
            Key::Character("u") => Msg::ToggleSeen,
            Key::Character("z") => Msg::Undo,
            Key::Character("f") => Msg::Forward,
            Key::Character("c") => Msg::Compose,
            Key::Character("1") => Msg::Folder(Folder::Inbox),
            Key::Character("2") => Msg::Folder(Folder::Sent),
            Key::Character("3") => Msg::Folder(Folder::Flagged),
            Key::Character("4") => Msg::Folder(Folder::Trash),
            Key::Character("5") => Msg::Folder(Folder::Drafts),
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
        let push: Vec<_> = self
            .configs
            .iter()
            .map(|account| Subscription::run_with(Watched(account.clone()), watch))
            .collect();
        // Frames only while something animates, so Moth idles otherwise.
        let animating =
            self.toast.is_some() || !self.syncing.is_empty() || self.opened_at.is_some();
        let frames = if animating {
            window::frames().map(Msg::Frame)
        } else {
            Subscription::none()
        };
        Subscription::batch(push.into_iter().chain([
            frames,
            event::listen_with(|event, status, id| match (event, status) {
                (iced::Event::Keyboard(e), event::Status::Ignored) => Some(Msg::Key(id, e)),
                // Text fields take Escape just to unfocus themselves; Moth
                // still wants it to end search or close a compose window.
                (
                    iced::Event::Keyboard(
                        e @ keyboard::Event::KeyPressed {
                            key: Key::Named(Named::Escape),
                            ..
                        },
                    ),
                    event::Status::Captured,
                ) => Some(Msg::Key(id, e)),
                (iced::Event::Window(window::Event::FileDropped(path)), _) => {
                    Some(Msg::FileDropped(id, path))
                }
                _ => None,
            }),
            window::open_events().map(Msg::WindowOpened),
            window::close_events().map(Msg::WindowClosed),
        ]))
    }

    /// How a sending account appears in compose: the real name, or the
    /// address when there is no name or several accounts share it. Demo
    /// mode has only the account's name.
    fn sender_label(&self, account: &str) -> String {
        let Some(config) = self.configs.iter().find(|a| a.name == account) else {
            return account.to_owned();
        };
        let name = config.real_name.as_deref().map(str::trim);
        let shared = |n: &str| {
            self.configs
                .iter()
                .filter(|a| a.real_name.as_deref().map(str::trim) == Some(n))
                .count()
                > 1
        };
        match name {
            Some(n) if !n.is_empty() && !shared(n) => n.to_owned(),
            _ => config.address.clone(),
        }
    }

    fn view(&self, id: window::Id) -> Element<'_, Msg> {
        if let Some(composer) = self.composers.get(&id) {
            let look = compose::Look {
                from: self.sender_label(&composer.draft.account),
                asking: self.view.asking.contains(&id),
            };
            return composer.view(id, self.configs.len() > 1, &self.contacts, look);
        }
        self.main_view()
    }

    fn main_view(&self) -> Element<'_, Msg> {
        let reader = column![
            container(self.toolbar()).padding([0.0, SHADOW_ROOM - 4.0]),
            self.reader()
        ];
        // The toast floats over the reader, centred on the letter.
        let reader: Element<'_, Msg> = match self.toast_view() {
            Some(toast) => iced::widget::stack![reader, toast].into(),
            None => reader.into(),
        };
        // The reader's shadow margin is the gap to the sidebar.
        container(row![self.sidebar(), reader])
            .padding([6, 10])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::window)
            .into()
    }

    fn sidebar(&self) -> Element<'_, Msg> {
        let searching = self.search.as_ref().is_some_and(|q| !q.is_empty());
        // Outside the inbox, the folder's name follows the profile's, on
        // the same baseline: "All  Sent".
        let folder = match self.folder {
            _ if searching => None,
            Folder::Inbox => None,
            Folder::Sent => Some("Sent"),
            Folder::Drafts => Some("Drafts"),
            Folder::Flagged => Some("Flagged"),
            Folder::Trash => Some("Bin"),
        };
        let mut title: Vec<text::Span<'_, ()>> = vec![
            span(self.profile_name())
                .font(style::display(Weight::Bold))
                .color(style::text_color()),
        ];
        if let Some(folder) = folder {
            title.push(
                span(format!("  {folder}"))
                    .font(style::display(Weight::Semibold))
                    .color(style::muted()),
            );
        }
        let header = mouse_area(
            row![
                rich_text(title).size(20).wrapping(text::Wrapping::None),
                self.sync_pulse(),
                space::horizontal(),
                hint(
                    icon_button(Icon::Compose, style::muted(), Msg::Compose),
                    "New mail",
                    Some("c"),
                    iced::widget::tooltip::Position::Bottom,
                ),
            ]
            .spacing(10)
            .height(TOP_BAR)
            .align_y(Alignment::Center)
            .padding(iced::Padding::new(0.0).left(EDGE).right(4)),
        )
        .on_press(Msg::DragWindow(self.main_window))
        .on_scroll(Msg::Swipe);

        let folders = row(Folder::SIDEBAR.map(|folder| {
            let active = !searching && folder == self.folder;
            let color = if active {
                style::accent()
            } else {
                style::muted()
            };
            let (label, key) = match folder {
                Folder::Inbox => ("Inbox", "1"),
                Folder::Sent => ("Sent", "2"),
                Folder::Flagged => ("Flagged", "3"),
                Folder::Trash => ("Bin", "4"),
                Folder::Drafts => ("Drafts", "5"),
            };
            hint(
                icon_button(folder_icon(folder), color, Msg::Folder(folder)),
                label,
                Some(key),
                iced::widget::tooltip::Position::Bottom,
            )
        }))
        .spacing(10);
        let folders = container(folders).center_x(Length::Fill);

        let mut sidebar = column![header, folders].spacing(10);

        if let Some(query) = &self.search {
            // The typed text lines up with the list's.
            sidebar = sidebar.push(
                container(
                    text_input("Search", query)
                        .id(SEARCH_ID)
                        .on_input(Msg::SearchChanged)
                        .on_submit(Msg::SearchSubmit)
                        .padding([6.0, 10.0])
                        .size(14)
                        .style(style::search),
                )
                .padding([0.0, EDGE - 10.0]),
            );
        }

        if let Some(status) = &self.status {
            sidebar = sidebar.push(
                container(text(status).size(12).color(style::muted()))
                    .padding(iced::Padding::new(0.0).left(EDGE).right(4)),
            );
        }

        let list = self.visible();
        let list: Element<'_, Msg> = if list.is_empty() {
            container(
                text(
                    if self.search.as_deref().is_some_and(|q| !q.trim().is_empty()) {
                        "No mail matches"
                    } else {
                        "Nothing here"
                    },
                )
                .size(13)
                .color(style::muted()),
            )
            .padding(iced::Padding::new(12.0).left(EDGE))
            .height(Length::Fill)
            .into()
        } else {
            scrollable(
                Column::with_children(list.into_iter().map(|m| self.list_item(m))).spacing(ROW_GAP),
            )
            .id(LIST_ID)
            .on_scroll(Msg::ListScrolled)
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
        let id = message.id;
        let selected = self.selected == Some(id);
        // The unread dot is the main signal; the weight only seconds it.
        let sender_font = style::text(if message.seen {
            Weight::Medium
        } else {
            Weight::Semibold
        });
        // The dot hangs in the row's left margin, so read and unread text
        // start at the same edge.
        let dot = container(
            container(space())
                .width(6)
                .height(6)
                .style(move |_theme: &Theme| container::Style {
                    background: (!message.seen).then_some(style::accent().into()),
                    border: iced::Border::default().rounded(3),
                    ..container::Style::default()
                }),
        )
        .center_x(EDGE)
        .center_y(Length::Shrink);
        // Mail you wrote is about who it is for: show them, and mark drafts.
        let draft = message.folder == Folder::Drafts;
        let outgoing = draft || message.folder == Folder::Sent;
        let who = if outgoing {
            match message.to.first() {
                Some(to) => format!("To {}", recipient_name(to)),
                None => "No recipient".into(),
            }
        } else {
            message.from.display().to_owned()
        };
        let when = if draft {
            text("Draft").size(12).color(style::accent())
        } else {
            text(format_date(message.date))
                .size(12)
                .color(style::muted())
        };
        // Long names and subjects fade out into the row instead of being
        // cut through a letter.
        let background = if selected {
            style::palette().selected
        } else if self.view.hovered == Some(id) {
            style::palette().hover
        } else {
            style::palette().window
        };
        let subject = if message.subject.trim().is_empty() {
            text("No subject")
                .size(13)
                .font(italic(Weight::Normal))
                .color(style::muted())
        } else {
            text(&message.subject).size(13).color(if message.seen {
                style::muted()
            } else {
                style::text_color()
            })
        };
        let content = column![
            row![
                faded(text(who).size(14).font(sender_font), background),
                when.wrapping(text::Wrapping::None),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            faded(subject, background),
        ]
        .spacing(2);

        mouse_area(
            button(container(row![dot, content].align_y(Alignment::Center)).center_y(Length::Fill))
                .on_press(Msg::Open(id))
                .padding(iced::Padding::new(0.0).right(10))
                .height(ROW_HEIGHT)
                .width(Length::Fill)
                .style(style::list_item(selected)),
        )
        .on_enter(Msg::HoverRow(id, true))
        .on_exit(Msg::HoverRow(id, false))
        .into()
    }

    fn profile_button(&self, i: usize) -> Element<'_, Msg> {
        let active = i == self.profile;
        // The initials are read; only the rings around them are faint.
        let color = if active {
            style::accent()
        } else {
            style::muted()
        };
        let label: Element<'_, Msg> = match i {
            0 => Icon::All.view(16.0, color).into(),
            i => text(initial(&self.accounts[i - 1]))
                .size(12)
                .font(style::text(Weight::Bold))
                .color(color)
                .into(),
        };
        // The active profile sits in a soft accent disc; the others are
        // quiet outlines.
        let profile =
            button(
                container(label)
                    .center(26)
                    .style(move |_theme: &Theme| container::Style {
                        background: active.then(|| {
                            iced::Color {
                                a: 0.16,
                                ..style::accent()
                            }
                            .into()
                        }),
                        border: iced::Border {
                            color: if active || i == 0 {
                                iced::Color::TRANSPARENT
                            } else {
                                style::faint()
                            },
                            width: 1.2,
                            radius: 13.0.into(),
                        },
                        ..container::Style::default()
                    }),
            )
            .on_press(Msg::Profile(i))
            .padding(2)
            .style(style::ghost);
        // Profiles step with [ and ] (or a sideways swipe).
        let label = if i == 0 { "All accounts" } else { "Account" };
        hint(
            profile,
            label,
            Some("[ ]"),
            iced::widget::tooltip::Position::Top,
        )
    }

    fn toolbar(&self) -> Element<'_, Msg> {
        let has_selection = self.selected.is_some();
        let flagged = self.selected().is_some_and(|m| m.flagged);
        let action = |icon, color, msg, label, key| {
            // Nothing to act on: the icons rest, visibly unavailable.
            let color = if has_selection { color } else { style::faint() };
            let b = button(icons::Icon::view(icon, 16.0, color))
                .padding(5)
                .style(style::ghost);
            let b = if has_selection { b.on_press(msg) } else { b };
            hint(b, label, Some(key), iced::widget::tooltip::Position::Bottom)
        };
        mouse_area(
            row![
                space::horizontal(),
                action(
                    Icon::Flag,
                    if flagged {
                        style::accent()
                    } else {
                        style::muted()
                    },
                    Msg::ToggleFlag,
                    if flagged { "Unflag" } else { "Flag" },
                    "s"
                ),
                action(Icon::Reply, style::muted(), Msg::Reply, "Reply", "r"),
                action(
                    Icon::ReplyAll,
                    style::muted(),
                    Msg::ReplyAll,
                    "Reply all",
                    "a"
                ),
                action(Icon::Forward, style::muted(), Msg::Forward, "Forward", "f"),
                action(Icon::Trash, style::muted(), Msg::Delete, "Delete", "d"),
            ]
            .spacing(4)
            .height(TOP_BAR)
            .align_y(Alignment::Center),
        )
        .on_press(Msg::DragWindow(self.main_window))
        .into()
    }

    /// The open mail in its own sheet, sized to fill the view, and below it,
    /// on the window background, the other mail from the same sender, each
    /// in a sheet of its own. Scrolling moves through all of them.
    fn reader(&self) -> Element<'_, Msg> {
        let Some(message) = self.selected() else {
            return container(
                container(Icon::Moth.view(
                    72.0,
                    iced::Color {
                        a: 0.35,
                        ..style::faint()
                    },
                ))
                .center(Length::Fill),
            )
            .padding(10)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::pane)
            .into();
        };
        // Your own mail needs no "More from": that would be your outbox.
        let mine = self
            .configs
            .iter()
            .any(|a| a.address.eq_ignore_ascii_case(&message.from.email));
        let others: Vec<&Message> = from_same_sender(message, &self.messages)
            .into_iter()
            .filter(|_| !mine)
            .filter(|m| m.folder != Folder::Trash)
            // The same mail in another folder (say, sent to yourself) is
            // not more mail.
            .filter(|m| m.message_id.is_none() || m.message_id != message.message_id)
            .collect();
        // Nor are two copies of one mail among the others.
        let mut seen = std::collections::HashSet::new();
        let others: Vec<&Message> = others
            .into_iter()
            .filter(|m| m.message_id.as_deref().is_none_or(|id| seen.insert(id)))
            .collect();

        let me: Vec<&str> = self.configs.iter().map(|a| a.address.as_str()).collect();
        responsive(move |size| {
            // A short mail still gets a page of its own, but the window
            // frames it rather than the sheet filling the window.
            let min_height = (size.height * 0.55).max(0.0);

            let body = container(message_view(message, 28.0, &self.view.letter(message), &me))
                .padding(iced::Padding::new(SHEET_PADDING).top(40).bottom(48))
                .center_x(Length::Fill);
            // A row is as tall as its tallest child: the zero-width space
            // gives the sheet its minimum height.
            let main = container(row![Space::new().width(0).height(min_height), body])
                .width(Length::Fill)
                .style(style::sheet(1.0));

            // Opening a mail: the sheet's content fades in under a cover in
            // the sheet's own colour, and the whole stack rises a little.
            let progress = self.open_progress();
            let main: Element<'_, Msg> = if progress < 1.0 {
                let cover = iced::Color {
                    a: 0.7 * (1.0 - progress),
                    ..style::palette().pane
                };
                iced::widget::stack![
                    main,
                    container(space())
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .style(move |_theme: &Theme| container::Style {
                            background: Some(cover.into()),
                            border: iced::Border::default().rounded(style::RADIUS),
                            ..container::Style::default()
                        }),
                ]
                .into()
            } else {
                main.into()
            };
            let rise = 14.0 * (1.0 - progress);

            // Room on every side, inside the scroll area, so the shadows
            // are not clipped at its edges.
            let mut sheets = column![paper(main)].spacing(16).padding(
                iced::Padding::new(SHADOW_ROOM)
                    .top(SHADOW_ROOM + rise)
                    .bottom(SHADOW_ROOM * 2.0),
            );
            // A quiet line set on the text column's edge, between sheets.
            let note = |label: String| {
                paper(
                    container(
                        container(
                            text(label)
                                .size(12)
                                .font(style::text(Weight::Semibold))
                                .color(style::muted()),
                        )
                        .max_width(TEXT_WIDTH)
                        .width(Length::Fill),
                    )
                    .padding([6.0, SHEET_PADDING])
                    .center_x(Length::Fill),
                )
            };
            if !others.is_empty() {
                sheets = sheets.push(note(format!("More from {}", message.from.display())));
                // Each of the sender's other mails opens when clicked, so it
                // can be answered, flagged or deleted; hovering lifts it.
                for other in others.iter().take(MORE_FROM) {
                    let hovered = self.view.hovered_sheet == Some(other.id);
                    let sheet = container(message_view(other, 19.0, &self.view.letter(other), &me))
                        .padding([32.0, SHEET_PADDING])
                        .center_x(Length::Fill)
                        .style(style::sheet(if hovered { 0.9 } else { 0.5 }));
                    sheets = sheets.push(paper(
                        mouse_area(sheet)
                            .on_press(Msg::Open(other.id))
                            .on_enter(Msg::HoverSheet(Some(other.id)))
                            .on_exit(Msg::HoverSheet(None))
                            .interaction(iced::mouse::Interaction::Pointer),
                    ));
                }
                if let Some(rest) = others.len().checked_sub(MORE_FROM).filter(|&n| n > 0) {
                    sheets = sheets.push(note(format!("and {rest} more")));
                }
            }
            scrollable(sheets)
                .id(READER_ID)
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::hidden(),
                ))
                .height(Length::Fill)
                .into()
        })
        .into()
    }
}

/// Writes a file to the Downloads folder without overwriting anything:
/// `report.pdf`, then `report (2).pdf` and so on.
fn save_download(name: &str, data: &[u8]) -> std::io::Result<std::path::PathBuf> {
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let dir = std::env::var_os("XDG_DOWNLOAD_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.join("Downloads"));
    std::fs::create_dir_all(&dir)?;
    let path = unique_path(&dir, &safe_file_name(name));
    std::fs::write(&path, data)?;
    #[cfg(target_os = "macos")]
    if let Err(e) = quarantine(&path) {
        // Opening it unmarked would skip Gatekeeper's checks.
        std::fs::remove_file(&path).ok();
        return Err(e);
    }
    Ok(path)
}

/// Marks a downloaded file as coming from the internet, as browsers do, so
/// macOS checks it (Gatekeeper, the \"downloaded from\" prompt) before it
/// runs or opens.
#[cfg(target_os = "macos")]
fn quarantine(path: &std::path::Path) -> std::io::Result<()> {
    let status = std::process::Command::new("/usr/bin/xattr")
        .arg("-w")
        .arg("com.apple.quarantine")
        .arg(quarantine_value(std::time::SystemTime::now()))
        .arg(path)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "could not mark it as downloaded (xattr {status})"
        )))
    }
}

/// The quarantine attribute: flags (downloaded, not yet approved), the time
/// in hex seconds, and the app that downloaded it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn quarantine_value(at: std::time::SystemTime) -> String {
    let seconds = at
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("0083;{seconds:x};Moth;")
}

/// Invisible formatting characters (Unicode category Cf). Bidi overrides
/// like U+202E can make "invoice\u{202E}fdp.exe" look like "invoiceexe.pdf".
fn is_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{600}'..='\u{605}'
            | '\u{61C}'
            | '\u{6DD}'
            | '\u{70F}'
            | '\u{890}'..='\u{891}'
            | '\u{8E2}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

/// A name sent by someone else, made safe to use as a file name.
fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|&c| !is_format_char(c))
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.');
    if cleaned.is_empty() {
        "attachment".into()
    } else {
        cleaned.to_owned()
    }
}

fn unique_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .expect("some name is free")
}

/// How many of the sender's other mails the reader shows below the open one.
const MORE_FROM: usize = 10;

/// The sidebar's left edge for text (title, status, list), inside its
/// container; the unread dot hangs in this margin.
const EDGE: f32 = 14.0;
/// Every row in the mail list is this tall, so its position is known.
const ROW_HEIGHT: f32 = 56.0;
const ROW_GAP: f32 = 2.0;
/// The mail list's scrollable, to keep the selection in view.
const LIST_ID: &str = "list";

/// The widest a sheet of paper in the reader gets; wider windows frame it.
const SHEET_WIDTH: f32 = 760.0;
/// The widest the text on a sheet runs, for comfortable lines.
pub(crate) const TEXT_WIDTH: f32 = 640.0;
/// Space between a sheet's edge and its text, at the least.
const SHEET_PADDING: f32 = 48.0;

/// A sheet at most [`SHEET_WIDTH`] wide, centred in the reader.
fn paper<'a>(sheet: impl Into<Element<'a, Msg>>) -> Element<'a, Msg> {
    container(container(sheet).max_width(SHEET_WIDTH))
        .center_x(Length::Fill)
        .into()
}

/// Margin around the reader's sheets, for their shadows.
const SHADOW_ROOM: f32 = 14.0;

/// How long a mail must stay open to count as read. Stepping through the
/// list with j/k takes well under this per mail; reading takes longer.
const READ_AFTER: Duration = Duration::from_millis(1500);

/// How long opening a mail animates.
const OPEN_TIME: Duration = Duration::from_millis(320);

/// A mail opened sooner than this after the previous one shows at once.
const OPEN_SKIP: Duration = Duration::from_millis(250);

/// Syncing this long before "Syncing" shows: quick syncs pass unnoticed.
const SYNC_SHOW_AFTER: Duration = Duration::from_millis(600);

/// The reader's scrollable, to jump back to the top.
const READER_ID: &str = "reader";

/// How long a toast stays, fade included; longer when it offers an action
/// (undo), so there is time to take it.
const TOAST_TIME: Duration = Duration::from_millis(2600);
const TOAST_HINT_TIME: Duration = Duration::from_millis(4000);

/// A confirmation such as "Moved to bin", with an optional quiet hint.
#[derive(Debug, Clone, Copy)]
struct Toast {
    text: &'static str,
    hint: Option<&'static str>,
}

impl Toast {
    fn plain(text: &'static str) -> Self {
        Self { text, hint: None }
    }

    fn with_hint(text: &'static str, hint: &'static str) -> Self {
        Self {
            text,
            hint: Some(hint),
        }
    }

    fn duration(&self) -> Duration {
        if self.hint.is_some() {
            TOAST_HINT_TIME
        } else {
            TOAST_TIME
        }
    }
}

/// How long a push connection idles before syncing anyway, which also picks
/// up changes outside the inbox. Servers end IDLE after 29 minutes.
const PUSH_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// An account to watch; subscriptions are told apart by name and server.
struct Watched(Account);

impl std::hash::Hash for Watched {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        let a = &self.0;
        (
            &a.name,
            &a.address,
            &a.imap.host,
            a.imap.port,
            &a.folders.inbox,
        )
            .hash(state);
    }
}

fn watch(watched: &Watched) -> impl iced::futures::Stream<Item = Msg> + use<> {
    use iced::futures::SinkExt;

    let account = watched.0.clone();
    iced::stream::channel(1, async move |mut out| {
        let name = account.name.clone();
        let mut watcher = moth_core::push::Watcher::new(account);
        loop {
            watcher.next(PUSH_TIMEOUT).await;
            if out.send(Msg::Remote(name.clone())).await.is_err() {
                return;
            }
        }
    })
}

fn sync_task(account: Account, recent_days: u32, store_path: std::path::PathBuf) -> Task<Msg> {
    let name = account.name.clone();
    Task::perform(
        async move {
            let mut store = Store::open(&store_path).map_err(|e| e.to_string())?;
            let reports = sync::sync_account(&account, &mut store, recent_days)
                .await
                .map_err(|e| e.to_string())?;
            let skipped: Vec<String> = reports.into_iter().filter_map(|r| r.skipped).collect();
            Ok((!skipped.is_empty()).then(|| skipped.join("; ")))
        },
        move |result| Msg::Synced(name.clone(), result),
    )
}

/// Last resort for a draft that could not be saved while quitting: a local
/// file. There is no window left to say so, so it goes to the log.
fn keep_locally(account: &Account, draft: &Draft, error: &str) {
    let written = drafts::fallback_dir()
        .map_err(|e| e.to_string())
        .and_then(|dir| drafts::write_fallback(account, draft, &dir).map_err(|e| e.to_string()));
    match written {
        Ok(path) => eprintln!(
            "moth: could not save a draft ({error}); kept it in {}",
            path.display()
        ),
        Err(e) => eprintln!("moth: could not save a draft ({error}), nor keep it locally: {e}"),
    }
}

fn message_view<'a>(
    message: &'a Message,
    subject_size: f32,
    letter: &[letter::Shown],
    me: &[&str],
) -> Element<'a, Msg> {
    let weight = if subject_size >= 20.0 {
        style::display(Weight::Bold)
    } else {
        style::text(Weight::Bold)
    };
    let subject = if message.subject.trim().is_empty() {
        text("No subject")
            .size(subject_size)
            .font(iced::Font {
                style: iced::font::Style::Italic,
                ..weight
            })
            .color(style::muted())
    } else {
        text(&message.subject).size(subject_size).font(weight)
    };
    // Name, address, and the date at the end of the same line.
    let mut sender = row![
        text(message.from.display())
            .size(13)
            .font(style::text(Weight::Semibold))
            .wrapping(text::Wrapping::None),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    sender = match shown_address(&message.from) {
        Some(email) => sender.push(one_line(text(email).size(13).color(style::muted()))),
        None => sender.push(space::horizontal()),
    };
    sender = sender.push(
        text(format_full_date(message.date))
            .size(13)
            .color(style::muted())
            .wrapping(text::Wrapping::None),
    );
    let mut header = column![sender].spacing(3);
    let line = recipients_line(message, me);
    if !line.is_empty() {
        header = header.push(one_line(text(line).size(12).color(style::muted())));
    }
    let page = column![subject, header].spacing(16);
    let page = if message.attachments.is_empty() {
        page
    } else {
        page.push(
            row(message.attachments.iter().map(|name| {
                button(
                    row![
                        Icon::Attach.view(12.0, style::muted()),
                        text(name).size(12).color(style::text_color()),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([4, 10])
                .style(style::chip)
                .on_press(Msg::OpenAttachment(message.id, name.clone()))
                .into()
            }))
            .spacing(6)
            .wrap()
            .vertical_spacing(6),
        )
    };
    container(page.push(body_view(letter, subject_size < 20.0)))
        .max_width(TEXT_WIDTH)
        .into()
}

/// The sender's address, when it adds something next to the name: not when
/// the name already says it, and not a long relay address nobody can read.
fn shown_address(from: &moth_core::model::Address) -> Option<&str> {
    let name = from.name.as_deref().filter(|n| !n.trim().is_empty())?;
    let email = from.email.as_str();
    let local = email.split('@').next().unwrap_or_default().to_lowercase();
    let relay = ["bounce", "noreply", "no-reply", "donotreply", "_at_", "mailer-daemon"]
        .iter()
        .any(|r| local.contains(r))
        // "Zoe via list": the address is the list's, not Zoe's.
        || name.contains(" via ");
    let repeats = name.to_lowercase().contains(&email.to_lowercase());
    (!repeats && !relay && email.chars().count() <= 32).then_some(email)
}

/// "Zoe Keller" and "Anna von Arx" are people: shown by first name. "Chor
/// Seeland" or "Mail Delivery System" are not, and keep their full name.
fn looks_like_person(name: &str) -> bool {
    let words: Vec<&str> = name.split_whitespace().collect();
    let capitalised = |w: &&str| {
        let mut chars = w.chars();
        chars.next().is_some_and(char::is_uppercase)
            && chars.clone().count() >= 1
            && chars.all(|c| c.is_lowercase() || c == '-' || c == '\'')
    };
    let particle = |w: &&str| ["von", "van", "de", "der", "da", "di", "du", "le"].contains(w);
    match words.as_slice() {
        [first, last] => capitalised(first) && capitalised(last),
        // Three capitalised words are as often a service ("Hide My Email").
        [first, middle, last] => capitalised(first) && particle(middle) && capitalised(last),
        _ => false,
    }
}

/// "to Zoe, Luca and 3 more": who else got this mail, people by first name.
/// Empty when it went only to one of the user's own addresses.
fn recipients_line(message: &Message, me: &[&str]) -> String {
    let all: Vec<&moth_core::model::Address> = message.to.iter().chain(&message.cc).collect();
    if let [only] = all.as_slice()
        && me.iter().any(|m| m.eq_ignore_ascii_case(&only.email))
    {
        return String::new();
    }
    let names: Vec<&str> = all
        .iter()
        .map(|a| {
            let name = a.display();
            if looks_like_person(name) {
                name.split_whitespace().next().unwrap_or(name)
            } else {
                name
            }
        })
        .collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => format!("to {one}"),
        [a, b] => format!("to {a} and {b}"),
        [a, b, rest @ ..] => format!("to {a}, {b} and {} more", rest.len()),
    }
}

/// The body as a letter: paragraphs, headings, quotes, lists and a quiet
/// signature, with inline bold, italics and links. `compact` is for the
/// sender's other mail below the open one.
fn body_view(letter: &[letter::Shown], compact: bool) -> Element<'static, Msg> {
    use letter::Shown;
    let size = if compact { 15.0 } else { 16.0 };
    if letter.is_empty() {
        return text("No text")
            .size(size)
            .font(italic(Weight::Normal))
            .color(style::muted())
            .into();
    }
    let mut page = column![].spacing(if compact { 10 } else { 14 });
    for block in letter {
        let element: Element<'static, Msg> = match block {
            Shown::Url(label, target) => rich_text([span(label.clone())
                .color(style::muted())
                .link(target.clone())])
            .size(size - 3.0)
            .on_link_click(Msg::Link)
            .into(),
            Shown::Action(label, target) => rich_text([span(format!("{label} \u{2192}"))
                .font(style::text(Weight::Semibold))
                .color(style::accent())
                .link(target.clone())])
            .size(size)
            .line_height(1.6)
            .on_link_click(Msg::Link)
            .into(),
            // Newsletter furniture: small and quiet, links included.
            Shown::Quiet(runs) => {
                rich_text(spans(runs, style::muted(), style::muted(), Weight::Normal))
                    .size(size - 3.0)
                    .line_height(1.5)
                    .on_link_click(Msg::Link)
                    .into()
            }
            Shown::Paragraph(runs) => rich(runs, size, style::text_color()),
            Shown::Heading(runs) => container(
                rich_text(spans(
                    runs,
                    style::text_color(),
                    style::accent(),
                    Weight::Bold,
                ))
                .size(size + 3.0)
                .line_height(1.35)
                .font(style::display(Weight::Bold))
                .on_link_click(Msg::Link),
            )
            .padding(iced::Padding::new(0.0).top(6))
            .into(),
            Shown::Quote(runs) => container(rich(runs, size - 1.0, style::muted()))
                .padding([10, 16])
                .width(Length::Fill)
                .style(|_theme: &Theme| container::Style {
                    background: Some(style::palette().hover.into()),
                    border: iced::Border::default().rounded(10),
                    ..container::Style::default()
                })
                .into(),
            Shown::List(numbered, items) => {
                column(items.iter().enumerate().map(|(i, item)| {
                    // A soft accent dash reads as a list without a heavy dot.
                    let marker = if *numbered {
                        text(format!("{}.", i + 1)).color(style::muted())
                    } else {
                        text("\u{2013}").color(iced::Color {
                            a: 0.6,
                            ..style::accent()
                        })
                    };
                    row![
                        marker
                            .size(size)
                            .line_height(1.6)
                            .font(style::text(Weight::Semibold))
                            .width(24),
                        rich(item, size, style::text_color()),
                    ]
                    .into()
                }))
                .spacing(6)
                .into()
            }
            Shown::Rule => container(rule::horizontal(1).style(style::divider))
                .padding([8, 0])
                .into(),
            Shown::Signature(runs) => container(rich(runs, size - 2.0, style::muted()))
                .padding(iced::Padding::new(0.0).top(6))
                .into(),
        };
        page = page.push(element);
    }
    page.into()
}

/// One block of formatted text.
fn rich(runs: &[letter::Run], size: f32, colour: iced::Color) -> Element<'static, Msg> {
    rich_text(spans(runs, colour, style::accent(), Weight::Normal))
        .size(size)
        .line_height(1.6)
        .on_link_click(Msg::Link)
        .into()
}

fn italic(weight: Weight) -> iced::Font {
    iced::Font {
        style: iced::font::Style::Italic,
        ..style::text(weight)
    }
}

fn spans(
    runs: &[letter::Run],
    colour: iced::Color,
    link: iced::Color,
    weight: Weight,
) -> Vec<iced::widget::text::Span<'static, String>> {
    runs.iter()
        .map(|run| {
            let font = iced::Font {
                weight: if run.bold { Weight::Bold } else { weight },
                style: if run.italic {
                    iced::font::Style::Italic
                } else {
                    iced::font::Style::Normal
                },
                ..style::BODY
            };
            let piece = span(run.text.clone()).font(font);
            match &run.link {
                Some(target) => piece.color(link).link(target.clone()),
                None => piece.color(colour),
            }
        })
        .collect()
}

/// The list offset that shows row `index` with the least scrolling, from
/// `offset`. Before the list's height is known, only rows above the view
/// are brought in.
fn list_offset_showing(index: usize, offset: f32, height: Option<f32>) -> f32 {
    let top = index as f32 * (ROW_HEIGHT + ROW_GAP);
    let bottom = top + ROW_HEIGHT;
    if top < offset {
        top
    } else if let Some(height) = height
        && bottom > offset + height
    {
        (bottom - height).max(0.0)
    } else {
        offset
    }
}

/// How far the faded end of a cut-off line reaches.
const FADE: f32 = 24.0;

/// A single line of text that takes the remaining width and, when too
/// long, fades out into `background` over its last [`FADE`] points.
fn faded<'a>(content: iced::widget::Text<'a>, background: iced::Color) -> Element<'a, Msg> {
    let clear = iced::Color {
        a: 0.0,
        ..background
    };
    let fade = container(space())
        .width(FADE)
        .height(Length::Fill)
        .style(move |_theme: &Theme| container::Style {
            background: Some(iced::Background::Gradient(iced::Gradient::Linear(
                iced::gradient::Linear::new(iced::Radians(std::f32::consts::FRAC_PI_2))
                    .add_stop(0.0, clear)
                    .add_stop(1.0, background),
            ))),
            ..container::Style::default()
        });
    iced::widget::stack![
        container(content.wrapping(text::Wrapping::None))
            .width(Length::Fill)
            .clip(true),
        container(fade)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End),
    ]
    .into()
}

/// Who a sent mail went to, briefly: the name, else the address's local
/// part.
fn recipient_name(to: &moth_core::model::Address) -> &str {
    match to.name.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => name,
        _ => to.email.split('@').next().unwrap_or(&to.email),
    }
}

/// A single line of text that takes the remaining width and is cut off at its
/// edge instead of wrapping.
fn one_line<'a>(text: iced::widget::Text<'a>) -> Element<'a, Msg> {
    container(text.wrapping(text::Wrapping::None))
        .width(Length::Fill)
        .clip(true)
        .into()
}

/// How long the pointer rests on a button before its hint shows.
const HINT_DELAY: Duration = Duration::from_millis(800);

/// A small hint on a long hover: what the control does and its key, e.g.
/// "Reply  r". Same pill as the toast, so it belongs to the app.
pub(crate) fn hint<'a>(
    content: impl Into<Element<'a, Msg>>,
    label: &'static str,
    key: Option<&'static str>,
    position: iced::widget::tooltip::Position,
) -> Element<'a, Msg> {
    let mut pill = row![text(label).size(12).color(style::text_color())]
        .spacing(8)
        .align_y(Alignment::Center);
    if let Some(key) = key {
        pill = pill.push(
            container(
                text(key)
                    .size(11)
                    .font(style::text(Weight::Semibold))
                    .color(style::muted()),
            )
            .padding([1, 5])
            .style(|_theme: &Theme| container::Style {
                border: iced::Border {
                    color: style::palette().selected,
                    width: 1.0,
                    radius: 4.0.into(),
                },
                ..container::Style::default()
            }),
        );
    }
    iced::widget::tooltip(
        content,
        container(pill)
            .padding([5, 10])
            .style(|_theme: &Theme| container::Style {
                background: Some(style::palette().raised.into()),
                border: iced::Border::default().rounded(8),
                shadow: iced::Shadow {
                    color: iced::Color::from_rgba(0.0, 0.0, 0.0, 0.3),
                    offset: iced::Vector::new(0.0, 2.0),
                    blur_radius: 8.0,
                },
                ..container::Style::default()
            }),
        position,
    )
    .gap(6)
    .delay(HINT_DELAY)
    .snap_within_viewport(true)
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
        Folder::Drafts => Icon::Draft,
    }
}

fn initial(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default()
}

/// Every word of the query must appear somewhere in the mail: subject,
/// sender, recipients, attachment names or body. Case and accents do not
/// matter, so "grusse" finds "Grüsse".
#[cfg(test)]
fn matches_query(message: &Message, query: &str) -> bool {
    contains_words(&searchable(message), &query_words(query))
}

/// The words of a search, folded like [`searchable`].
fn query_words(query: &str) -> Vec<String> {
    fold(query).split_whitespace().map(str::to_owned).collect()
}

fn contains_words(haystack: &str, words: &[String]) -> bool {
    words.iter().all(|w| haystack.contains(w.as_str()))
}

/// Everything search looks at in a mail, folded for matching.
fn searchable(message: &Message) -> String {
    let mut haystack = String::new();
    for part in [
        message.subject.as_str(),
        message.from.display(),
        &message.from.email,
    ] {
        haystack.push_str(part);
        haystack.push('\n');
    }
    for a in message.to.iter().chain(&message.cc) {
        haystack.push_str(a.display());
        haystack.push(' ');
        haystack.push_str(&a.email);
        haystack.push('\n');
    }
    for name in &message.attachments {
        haystack.push_str(name);
        haystack.push('\n');
    }
    haystack.push_str(&message.body);
    fold(&haystack)
}

/// Lowercase without accents, for matching.
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => out.push('a'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' => out.push('i'),
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' | 'ø' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ç' => out.push('c'),
            'ñ' => out.push('n'),
            'ß' => out.push_str("ss"),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            c => out.push(c),
        }
    }
    out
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

/// The reader's date: "Wed 7 Oct, 18:30", with the year when it is not
/// this one.
fn format_full_date(seconds: i64) -> String {
    let Ok(timestamp) = Timestamp::from_second(seconds) else {
        return String::new();
    };
    let tz = TimeZone::system();
    let date = timestamp.to_zoned_datetime(tz.clone());
    let now = ZonedDateTime::now().with_time_zone(tz);
    let format = if date.year() == now.year() {
        "%a %-d %b, %H:%M"
    } else {
        "%a %-d %b %Y, %H:%M"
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
            ..NewMessage::default()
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
            syncing: BTreeSet::new(),
            messages: Vec::new(),
            profile: 0,
            folder: Folder::Inbox,
            selected: None,
            search: None,
            swipe: Swipe::default(),
            configs: vec![account],
            recent_days: 90,
            store_path: None,
            outbox: Vec::new(),
            sending: false,
            main_window: window::Id::unique(),
            composers: BTreeMap::new(),
            closed_sending: BTreeMap::new(),
            remote_pending: Default::default(),
            last_delete: None,
            undo_waiting: false,
            contacts: Vec::new(),
            toast: None,
            now: Instant::now(),
            opened_at: None,
            view: ViewState::default(),
        };
        moth.reload();
        moth.select_first();
        moth
    }

    #[test]
    fn shortcuts_follow_the_typed_character() {
        use iced::keyboard::{Location, Modifiers, key::Physical};
        let mut moth = moth_with_store();
        // Swiss layout: Shift+7 types "/".
        let press = |key: &str, typed: &str, modifiers| keyboard::Event::KeyPressed {
            key: Key::Character(key.into()),
            modified_key: Key::Character(typed.into()),
            physical_key: Physical::Unidentified(iced::keyboard::key::NativeCode::Unidentified),
            location: Location::Standard,
            modifiers,
            text: Some(typed.into()),
            repeat: false,
        };
        let _ = moth.key(press("7", "/", Modifiers::SHIFT));
        assert_eq!(moth.search.as_deref(), Some(""));
        // Cmd+/ is not a shortcut.
        moth.search = None;
        let _ = moth.key(press("/", "/", Modifiers::COMMAND));
        assert!(moth.search.is_none());
    }

    #[test]
    fn a_mail_from_more_from_can_be_opened_and_acted_on() {
        let mut moth = moth_with_store();
        let first = moth.selected.unwrap();
        let other = moth
            .messages
            .iter()
            .find(|m| m.id != first)
            .map(|m| m.id)
            .unwrap();
        moth.view.hovered_sheet = Some(other);
        let _ = moth.update(Msg::Open(other));
        assert_eq!(moth.selected, Some(other));
        assert_eq!(moth.view.hovered_sheet, None);
        // The toolbar now works on it.
        let _ = moth.update(Msg::ToggleFlag);
        assert!(
            moth.messages
                .iter()
                .find(|m| m.id == other)
                .unwrap()
                .flagged
        );
    }

    #[test]
    fn closing_written_mail_asks_first() {
        let mut moth = moth_with_store();
        let empty = window::Id::unique();
        moth.composers
            .insert(empty, Composer::new(Draft::new("iCloud")));
        let _ = moth.update(Msg::CloseRequested(empty));
        assert!(
            !moth.view.asking.contains(&empty),
            "nothing to lose: closes"
        );

        let written = window::Id::unique();
        let mut c = Composer::new(Draft::new("iCloud"));
        c.edit(Field::Subject("Hi".into()));
        moth.composers.insert(written, c);
        let _ = moth.update(Msg::CloseRequested(written));
        assert!(moth.view.asking.contains(&written));
        assert!(!moth.composers[&written].done);
        // × again: never mind.
        let _ = moth.update(Msg::CloseRequested(written));
        assert!(!moth.view.asking.contains(&written));
        // Discard throws it away.
        let _ = moth.update(Msg::CloseRequested(written));
        let _ = moth.update(Msg::DiscardDraft(written));
        assert!(moth.composers[&written].done);
    }

    #[test]
    fn list_scrolls_just_enough() {
        let row = ROW_HEIGHT + ROW_GAP;
        // In view: stays.
        assert_eq!(list_offset_showing(2, 0.0, Some(500.0)), 0.0);
        // Below: the row's bottom meets the view's.
        assert_eq!(
            list_offset_showing(10, 0.0, Some(500.0)),
            10.0 * row + ROW_HEIGHT - 500.0
        );
        // Above: the row's top meets the view's.
        assert_eq!(list_offset_showing(1, 400.0, Some(500.0)), row);
        // Height unknown: only upwards.
        assert_eq!(list_offset_showing(30, 0.0, None), 0.0);
    }

    #[test]
    fn reader_header_stays_short() {
        use moth_core::model::Address;
        let addr = |name: Option<&str>, email: &str| Address {
            name: name.map(str::to_owned),
            email: email.into(),
        };
        assert_eq!(
            shown_address(&addr(Some("TCS Seeland"), "vorstand@chor-seeland.ch")),
            Some("vorstand@chor-seeland.ch")
        );
        // No name: the address is the name. Long relays and repeats go.
        assert_eq!(shown_address(&addr(None, "zoe@x.ch")), None);
        assert_eq!(
            shown_address(&addr(
                Some("Buchladen Brunner"),
                "Newsletter_at_info_buchladen_ch_k3m9p@icloud.com"
            )),
            None
        );
        assert_eq!(shown_address(&addr(Some("zoe@x.ch"), "zoe@x.ch")), None);
        assert_eq!(
            shown_address(&addr(Some("Nina via info"), "info@musikverein.ch")),
            None
        );

        assert!(looks_like_person("Zoe Keller"));
        assert!(looks_like_person("Anna von Arx"));
        assert!(!looks_like_person("TCS Seeland"));
        assert!(!looks_like_person("Hide My Email"));

        let message = Message {
            to: vec![addr(Some("Hide My Email"), "a@b.c")],
            ..Message::default()
        };
        assert_eq!(recipients_line(&message, &["a@b.c"]), "");
        assert_eq!(recipients_line(&message, &[]), "to Hide My Email");
        let message = Message {
            to: vec![
                addr(Some("Zoe Keller"), "z@x.ch"),
                addr(Some("TCS Seeland"), "j@x.ch"),
            ],
            ..Message::default()
        };
        assert_eq!(
            recipients_line(&message, &["z@x.ch"]),
            "to Zoe and TCS Seeland"
        );
    }

    #[test]
    fn search_matches_all_words_anywhere() {
        use moth_core::model::Address;
        let m = Message {
            subject: "Klettern am Samstag".into(),
            from: Address {
                name: Some("Zoë Keller".into()),
                email: "zoe@example.ch".into(),
            },
            to: vec![Address {
                name: Some("Luca".into()),
                email: "luca@example.ch".into(),
            }],
            attachments: vec!["Route.pdf".into()],
            body: "Liebe Grüsse".into(),
            ..Message::default()
        };
        assert!(matches_query(&m, "zoe klettern"));
        assert!(matches_query(&m, "  KELLER   samstag "));
        assert!(matches_query(&m, "grusse"));
        assert!(matches_query(&m, "luca route.pdf"));
        assert!(!matches_query(&m, "zoe sonntag"));
        assert_eq!(fold("Straße Æsir"), "strasse aesir");
    }

    #[test]
    fn completion_replaces_only_the_typed_address() {
        use compose::{Composer, Field, Recipients};
        use moth_core::model::Address;

        let contacts = vec![
            Address {
                name: Some("Zoe Keller".into()),
                email: "zoe@example.ch".into(),
            },
            Address {
                name: None,
                email: "luca@example.ch".into(),
            },
        ];
        let mut c = Composer::new(Draft::new("iCloud"));
        c.edit(Field::To("luca@example.ch, ke".into()));
        let found = c.suggestions(&contacts);
        assert_eq!(found.len(), 1);
        let zoe = found[0].clone();
        assert_eq!(c.complete(&zoe), Some(Recipients::To));
        assert_eq!(c.draft.to, "luca@example.ch, Zoe Keller <zoe@example.ch>, ");

        // Once in the field, an address is not suggested again.
        c.edit(Field::To(format!("{}zo", c.draft.to)));
        assert!(c.suggestions(&contacts).is_empty());
        // Typing elsewhere ends completion.
        c.edit(Field::Subject("Hi".into()));
        assert_eq!(c.complete(&zoe), None);
    }

    #[test]
    fn downloads_get_safe_unique_names() {
        assert_eq!(safe_file_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_file_name(".hidden"), "hidden");
        assert_eq!(safe_file_name("  "), "attachment");
        // Bidi tricks and other invisible characters go.
        assert_eq!(safe_file_name("invoice\u{202E}fdp.exe"), "invoicefdp.exe");
        assert_eq!(
            safe_file_name("\u{200B}re\u{2066}port\u{FEFF}.pdf"),
            "report.pdf"
        );
        assert_eq!(safe_file_name("\u{202E}"), "attachment");
        // Ordinary letters stay.
        assert_eq!(safe_file_name("Grüsse 日本.pdf"), "Grüsse 日本.pdf");
        let dir = std::env::temp_dir().join(format!("moth-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pdf"), b"").unwrap();
        std::fs::write(dir.join("a (2).pdf"), b"").unwrap();
        assert_eq!(unique_path(&dir, "a.pdf"), dir.join("a (3).pdf"));
        assert_eq!(unique_path(&dir, "b"), dir.join("b"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quarantine_value_has_flags_hex_time_and_agent() {
        let at = std::time::UNIX_EPOCH + Duration::from_secs(0x6789_abcd);
        assert_eq!(quarantine_value(at), "0083;6789abcd;Moth;");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn downloads_are_quarantined() {
        let dir = std::env::temp_dir().join(format!("moth-quarantine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.txt");
        std::fs::write(&path, b"hi").unwrap();
        quarantine(&path).unwrap();
        let out = std::process::Command::new("/usr/bin/xattr")
            .args(["-p", "com.apple.quarantine"])
            .arg(&path)
            .output()
            .unwrap();
        let value = String::from_utf8_lossy(&out.stdout);
        assert!(value.starts_with("0083;"), "{value}");
        assert!(value.trim_end().ends_with(";Moth;"), "{value}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn drafts_have_their_own_folder() {
        let mut moth = moth_with_store();
        let base = Message {
            account: "iCloud".into(),
            ..Message::default()
        };
        moth.messages = vec![
            Message {
                id: MessageId(10),
                folder: Folder::Sent,
                date: 300,
                ..base.clone()
            },
            Message {
                id: MessageId(11),
                folder: Folder::Drafts,
                date: 100,
                ..base.clone()
            },
            Message {
                id: MessageId(12),
                folder: Folder::Inbox,
                date: 400,
                ..base
            },
        ];
        moth.folder = Folder::Sent;
        let ids: Vec<_> = moth.visible().iter().map(|m| m.id.0).collect();
        assert_eq!(ids, [10]);
        moth.folder = Folder::Drafts;
        let ids: Vec<_> = moth.visible().iter().map(|m| m.id.0).collect();
        assert_eq!(ids, [11]);
        moth.folder = Folder::Inbox;
        let ids: Vec<_> = moth.visible().iter().map(|m| m.id.0).collect();
        assert_eq!(ids, [12]);
    }

    #[test]
    fn only_changed_drafts_are_saved() {
        use compose::{Composer, Field};

        // A new, empty mail and an untouched reply leave nothing behind.
        assert!(Composer::new(Draft::new("iCloud")).unsaved().is_none());
        let reply = Draft {
            to: "zoe@example.ch".into(),
            subject: "Re: Climbing?".into(),
            body: "\n\nZoe wrote:\n> Saturday?".into(),
            ..Draft::new("iCloud")
        };
        let mut composer = Composer::new(reply);
        assert!(composer.unsaved().is_none());

        // Attachments fetched for a forward are not an edit either.
        composer.loading_attachments = true;
        composer.attachments_loaded(vec![Attachment::new("a.pdf".into(), vec![1])]);
        assert!(composer.unsaved().is_none());

        composer.edit(Field::Subject("Re: Climbing on Saturday".into()));
        let draft = composer.unsaved().expect("edited");
        assert_eq!(draft.attachments.len(), 1);

        // Sent or discarded: nothing to save.
        composer.done = true;
        assert!(composer.unsaved().is_none());
    }

    #[test]
    fn stepping_past_a_mail_leaves_it_unread() {
        let mut moth = moth_with_store();
        let ids: Vec<MessageId> = moth.visible().iter().map(|m| m.id).collect();
        let (first, second) = (ids[0], ids[1]);
        let _ = moth.open(first);
        let _ = moth.open(second);
        // The first one's moment comes when it is no longer open.
        let _ = moth.update(Msg::ReadAfterDelay(first));
        let seen = |moth: &Moth, id| moth.messages.iter().find(|m| m.id == id).unwrap().seen;
        assert!(!seen(&moth, first));
        let _ = moth.update(Msg::ReadAfterDelay(second));
        assert!(seen(&moth, second));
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

        // Opening marks read after a moment, and starts sending.
        let _ = moth.open(newer);
        assert!(!moth.selected().unwrap().seen, "not at once");
        let _ = moth.update(Msg::ReadAfterDelay(newer));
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

    /// Adds mail to a folder of the test store and reloads.
    fn add_mail(moth: &mut Moth, role: Folder, mail: &[(u32, &str, &str, i64)]) {
        use moth_core::model::Address;
        use moth_core::store::NewMessage;

        let store = moth.store.as_mut().unwrap();
        let name = moth_core::store::role_name(role);
        let folder = store.folder("iCloud", role, name, Some(1)).unwrap();
        let mail: Vec<NewMessage> = mail
            .iter()
            .map(|&(uid, message_id, subject, date)| NewMessage {
                uid,
                message_id: Some(message_id.into()),
                from: Address {
                    name: None,
                    email: "z@x.ch".into(),
                },
                subject: subject.into(),
                date,
                ..NewMessage::default()
            })
            .collect();
        store.insert(folder, &mail).unwrap();
        moth.reload();
    }

    fn id_of(moth: &Moth, subject: &str) -> MessageId {
        moth.messages
            .iter()
            .find(|m| m.subject == subject)
            .unwrap()
            .id
    }

    #[test]
    fn undo_before_the_bin_is_synced_happens_after_the_sync() {
        let mut moth = moth_with_store();
        moth.last_delete = Some(Deleted {
            account: "iCloud".into(),
            message_id: "late@x".into(),
            folder: Folder::Inbox,
            subject: "late".into(),
            date: 7,
        });
        // Not in the bin yet: undo waits instead of doing nothing.
        let _ = moth.update(Msg::Undo);
        assert!(moth.undo_waiting);
        assert!(moth.last_delete.is_some());

        // The sync after the delete brings the bin's copy: undo happens.
        add_mail(&mut moth, Folder::Trash, &[(20, "late@x", "late", 7)]);
        moth.syncing.insert("iCloud".into());
        let _ = moth.update(Msg::Synced("iCloud".into(), Ok(None)));
        assert!(!moth.undo_waiting);
        assert!(moth.last_delete.is_none());
        assert_eq!(moth.selected, Some(id_of(&moth, "late")));
        assert!(
            moth.outbox
                .iter()
                .any(|a| a.change == Change::Restore(Folder::Inbox))
                || moth.sending
        );
    }

    #[test]
    fn delete_right_after_undo_says_so_instead_of_pretending() {
        let mut moth = moth_with_store();
        add_mail(&mut moth, Folder::Trash, &[(9, "m1@x", "binned", 5)]);
        moth.last_delete = Some(Deleted {
            account: "iCloud".into(),
            message_id: "m1@x".into(),
            folder: Folder::Inbox,
            subject: "binned".into(),
            date: 5,
        });
        let _ = moth.update(Msg::Undo);
        let id = id_of(&moth, "binned");
        assert_eq!(moth.selected, Some(id));
        assert!(moth.last_delete.is_none());
        moth.toast = None;

        // Its stored copy is gone until the next sync brings it back.
        let _ = moth.update(Msg::Delete);
        assert!(moth.toast.is_none(), "no \"Moved to bin\"");
        assert!(
            moth.status
                .as_deref()
                .unwrap()
                .contains("still being moved")
        );
        let m = moth.messages.iter().find(|m| m.id == id).unwrap();
        assert_eq!(m.folder, Folder::Inbox);
        // The restore went out; no delete follows it.
        assert!(moth.sending && moth.outbox.is_empty());
    }

    #[test]
    fn undo_prefers_the_copy_that_matches() {
        let mut moth = moth_with_store();
        add_mail(
            &mut moth,
            Folder::Trash,
            &[(1, "same@x", "other", 7), (2, "same@x", "mine", 5)],
        );
        let deleted = Deleted {
            account: "iCloud".into(),
            message_id: "same@x".into(),
            folder: Folder::Inbox,
            subject: "mine".into(),
            date: 5,
        };
        assert_eq!(moth.in_trash(&deleted), Some(id_of(&moth, "mine")));
    }

    #[test]
    fn every_delete_replaces_the_undo() {
        let mut moth = moth_with_store();
        moth.last_delete = Some(Deleted {
            account: "iCloud".into(),
            message_id: "old@x".into(),
            folder: Folder::Inbox,
            subject: "old".into(),
            date: 1,
        });
        // The selected mail has no Message-ID: it cannot be undone, and
        // neither can the older delete any more.
        let _ = moth.update(Msg::Delete);
        assert!(moth.last_delete.is_none());
        assert!(moth.toast.is_some());
    }

    fn composer_with_mail() -> Composer {
        let mut c = Composer::new(Draft::new("iCloud"));
        c.edit(Field::To("zoe@example.ch".into()));
        c.edit(Field::Subject("Climbing".into()));
        c
    }

    #[test]
    fn send_waits_for_attachments() {
        let mut moth = moth_with_store();
        let id = window::Id::unique();
        let mut c = composer_with_mail();
        c.loading_attachments = true;
        moth.composers.insert(id, c);
        let _ = moth.update(Msg::Send(id));
        let c = &moth.composers[&id];
        assert!(!c.sending);
        assert!(c.error.as_deref().unwrap().contains("attachments"));
    }

    #[test]
    fn mail_closed_while_sending_comes_back_if_sending_fails() {
        let mut moth = moth_with_store();
        let id = window::Id::unique();
        let mut c = composer_with_mail();
        c.sending = true;
        moth.composers.insert(id, c);

        let _ = moth.update(Msg::WindowClosed(id));
        assert!(moth.composers.is_empty());
        assert!(moth.closed_sending.contains_key(&id));

        let _ = moth.update(Msg::SendDone(id, Err("boom".into())));
        assert!(moth.closed_sending.is_empty());
        let reopened = moth.composers.values().next().expect("reopened");
        assert_eq!(reopened.draft.to, "zoe@example.ch");
        assert_eq!(reopened.error.as_deref(), Some("boom"));
        assert!(reopened.unsaved().is_some(), "closing it again saves it");
    }

    #[test]
    fn mail_closed_while_sending_is_done_when_sent() {
        let mut moth = moth_with_store();
        let id = window::Id::unique();
        let mut c = composer_with_mail();
        c.sending = true;
        moth.composers.insert(id, c);
        let _ = moth.update(Msg::WindowClosed(id));
        let _ = moth.update(Msg::SendDone(id, Ok(None)));
        assert!(moth.closed_sending.is_empty() && moth.composers.is_empty());
        assert_eq!(moth.toast.unwrap().0.text, "Sent");
    }

    #[test]
    fn draft_toast_only_after_saving_and_failures_reopen() {
        let mut moth = moth_with_store();
        let _ = moth.update(Msg::DraftSaved(
            "iCloud".into(),
            Err(Box::new(SaveFailure {
                error: "no network".into(),
                draft: composer_with_mail().draft(),
                source: None,
            })),
        ));
        assert!(moth.toast.is_none());
        let reopened = moth.composers.values().next().expect("reopened");
        assert_eq!(reopened.draft.subject, "Climbing");
        assert!(reopened.error.as_deref().unwrap().contains("no network"));
        assert!(reopened.unsaved().is_some());

        let _ = moth.update(Msg::DraftSaved("iCloud".into(), Ok(())));
        assert_eq!(moth.toast.unwrap().0.text, "Saved as draft");
    }

    #[test]
    fn deleting_an_open_draft_detaches_its_window() {
        let mut moth = moth_with_store();
        add_mail(&mut moth, Folder::Drafts, &[(3, "d@x", "draft", 50)]);
        let id = id_of(&moth, "draft");
        let server = moth.store.as_ref().unwrap().locate(id).unwrap();
        assert_eq!(server.as_ref().unwrap().role, Folder::Drafts);
        let window = window::Id::unique();
        let mut c = composer_with_mail();
        c.source = Some(DraftSource { id, server });
        moth.composers.insert(window, c);

        moth.selected = Some(id);
        let _ = moth.update(Msg::Delete);
        assert!(moth.composers[&window].source.is_none());
        assert!(!moth.messages.iter().any(|m| m.id == id));
    }

    #[test]
    fn syncing_is_tracked_per_account() {
        let mut moth = moth_with_store();
        let mut cyon = moth.configs[0].clone();
        cyon.name = "cyon".into();
        moth.configs.push(cyon);
        moth.accounts.push("cyon".into());
        moth.store_path = Some(std::env::temp_dir().join("moth-never-opened.db"));

        let _ = moth.sync("iCloud");
        // A push for the account being synced waits for that sync...
        let _ = moth.update(Msg::Remote("iCloud".into()));
        assert!(moth.remote_pending.contains("iCloud"));
        // ...but does not hold up the others.
        let _ = moth.update(Msg::Remote("cyon".into()));
        assert!(moth.syncing.contains("cyon"));
        assert!(!moth.remote_pending.contains("cyon"));

        // Done: the pending one goes again at once.
        let _ = moth.update(Msg::Synced("iCloud".into(), Ok(None)));
        assert!(moth.syncing.contains("iCloud"));
        assert!(moth.remote_pending.is_empty());

        let note = "folder \"Trash\" could not be opened";
        let _ = moth.update(Msg::Synced("cyon".into(), Ok(Some(note.into()))));
        assert_eq!(moth.status.as_deref(), Some(&*format!("cyon: {note}")));
        assert_eq!(moth.syncing.iter().collect::<Vec<_>>(), ["iCloud"]);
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
