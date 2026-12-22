//! What the editor tells the user, and keeps to be read again.
//!
//! A notification is shown as a toast, which goes away by itself or when the user hides it, and it stays in the notification
//! center until the user removes it. One that is still going on (`loading`) is told how it ended with [`Notifications::finish`],
//! which changes it where it is. This is the model; what draws it is in the `ui` crate.

use std::rc::Rc;

use aimer::time::Instant;

/// How a notification is to be read: it says what happened (`Info`), that something went well (`Success`), that something needs
/// the user's care (`Warning`), or that it went wrong (`Error`). A warning and an error stay as toasts until the user hides them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Success,
    Warning,
    Error,
}

/// Which notification, for as long as it is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NotificationId(u64);

impl NotificationId {
    /// A number that is no other's, for what draws it to tell it from the rest.
    pub fn number(self) -> u64 {
        self.0
    }
}

/// One thing that was said to the user.
#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub id: NotificationId,
    pub message: String,
    pub level: Level,
    /// Whether it is still going on: it is shown with a progress bar, and it is changed when it is over.
    pub loading: bool,
    /// How far what is going on is, from 0 to 1, when that is known: `None` is shown as a bar that sweeps. Always `None` for
    /// what is not going on.
    pub progress: Option<f32>,
    /// Whether it is shown as a toast. It is not once the user hid it, or it went away, or there were too many; it is in the
    /// center all the same.
    pub toast: bool,
    /// Whether the center has not been opened since it was said or last changed.
    pub unread: bool,
    pub at: Instant,
}

impl Notification {
    /// Whether the toast goes away by itself after a while. One that is still going on, a warning and an error are not left unseen.
    pub fn hides_by_itself(&self) -> bool {
        self.toast && !self.loading && matches!(self.level, Level::Info | Level::Success)
    }
}

/// The notifications of a window, the newest last. It is cloned cheaply: the list is shared until it changes.
#[derive(Clone, Debug, Default)]
pub struct Notifications {
    items: Rc<Vec<Notification>>,
    next: u64,
}

impl Notifications {
    /// How many toasts are shown at once: the oldest one goes to the center alone when there would be more.
    pub const MAX_TOASTS: usize = 4;
    /// How many are kept: the oldest that is over goes, unless it is still going on.
    pub const MAX_KEPT: usize = 100;

    /// Says `message`, as a toast and in the center. Returns which it is.
    pub fn push(&mut self, level: Level, message: impl Into<String>) -> NotificationId {
        self.add(level, message.into(), false)
    }

    /// Says that something is going on, until [`finish`](Self::finish) tells how it ended.
    pub fn begin(&mut self, message: impl Into<String>) -> NotificationId {
        self.add(Level::Info, message.into(), true)
    }

    fn add(&mut self, level: Level, message: String, loading: bool) -> NotificationId {
        let id = NotificationId(self.next);
        self.next += 1;
        let items = Rc::make_mut(&mut self.items);
        items.push(Notification {
            id,
            message,
            level,
            loading,
            progress: None,
            toast: true,
            unread: true,
            at: Instant::now(),
        });
        let mut shown = items.iter().filter(|item| item.toast).count();
        for item in items.iter_mut().filter(|item| item.toast) {
            if shown <= Self::MAX_TOASTS {
                break;
            }
            item.toast = false;
            shown -= 1;
        }
        while items.len() > Self::MAX_KEPT {
            match items.iter().position(|item| !item.loading) {
                Some(oldest) => items.remove(oldest),
                None => break,
            };
        }
        id
    }

    /// Says more of what is going on, in the same notification. Nothing for one that is over or gone.
    pub fn update(&mut self, id: NotificationId, message: impl Into<String>) {
        let message = message.into();
        if let Some(item) = self
            .get_mut(id)
            .filter(|item| item.loading && item.message != message)
        {
            item.message = message;
        }
    }

    /// Says how far what is going on is, as a fraction that is kept between 0 and 1; `None`, or what is not a number, says that it is
    /// not known. Nothing for one that is over or gone.
    pub fn set_progress(&mut self, id: NotificationId, progress: Option<f32>) {
        let progress = progress
            .filter(|fraction| fraction.is_finite())
            .map(|fraction| fraction.clamp(0.0, 1.0));
        if let Some(item) = self
            .get_mut(id)
            .filter(|item| item.loading && item.progress != progress)
        {
            item.progress = progress;
        }
    }

    /// Says how what was going on ended: the notification is changed where it is. A toast that was hidden meanwhile stays hidden,
    /// and the center shows it as new.
    pub fn finish(&mut self, id: NotificationId, level: Level, message: impl Into<String>) {
        if let Some(item) = self.get_mut(id) {
            item.loading = false;
            item.progress = None;
            item.level = level;
            item.message = message.into();
            item.unread = true;
        }
    }

    /// Takes the toast away; the notification stays in the center.
    pub fn hide_toast(&mut self, id: NotificationId) {
        if let Some(item) = self.get_mut(id).filter(|item| item.toast) {
            item.toast = false;
        }
    }

    /// Takes the notification away altogether.
    pub fn remove(&mut self, id: NotificationId) {
        if self.get(id).is_some() {
            Rc::make_mut(&mut self.items).retain(|item| item.id != id);
        }
    }

    /// Takes all away that are over. What is still going on stays: it is told how it ended.
    pub fn clear(&mut self) {
        if self.items.iter().any(|item| !item.loading) {
            Rc::make_mut(&mut self.items).retain(|item| item.loading);
        }
    }

    /// Says that the center was looked at.
    pub fn mark_all_read(&mut self) {
        if self.items.iter().any(|item| item.unread) {
            for item in Rc::make_mut(&mut self.items) {
                item.unread = false;
            }
        }
    }

    /// How many have not been seen in the center.
    pub fn unread_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.unread)
            .count()
    }

    /// All of them, the oldest first.
    pub fn items(&self) -> &[Notification] {
        &self.items
    }

    /// The ones that are shown as toasts, the oldest first.
    pub fn toasts(&self) -> Vec<Notification> {
        self.items
            .iter()
            .filter(|item| item.toast)
            .cloned()
            .collect()
    }

    pub fn get(&self, id: NotificationId) -> Option<&Notification> {
        self.items.iter().find(|item| item.id == id)
    }

    fn get_mut(&mut self, id: NotificationId) -> Option<&mut Notification> {
        // Looked for before the list is made one's own, so that what does not change copies nothing.
        let at = self
            .items
            .iter()
            .position(|item| item.id == id)?;
        Rc::make_mut(&mut self.items).get_mut(at)
    }

    /// The one said last.
    pub fn latest(&self) -> Option<&Notification> {
        self.items.last()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
#[path = "tests/notifications.rs"]
mod tests;
