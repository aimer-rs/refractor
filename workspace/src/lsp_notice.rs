//! The notification of the language server's start: it is going on while the server starts and loads the project, and it ends when
//! the server is ready (or has failed).
//!
//! Only the start is told. A server is busy again after each save, checking the project, which is not worth a toast each time: it
//! is in the status bar. A server that starts again (it was configured again) is told again.

use aimer::time::{Duration, Instant};
use refractor_lsp::{Status, Summary};

use crate::notifications::{Level, NotificationId, Notifications};

/// Where the notification of the server's start stands.
#[derive(Clone, Debug, Default)]
pub struct LspNotice {
    /// The notification that says the server is starting, until it ends.
    id: Option<NotificationId>,
    /// Whether the start is over: nothing more is told until the server starts again.
    over: bool,
    /// Since when the server has been ready with nothing to do, while that has not been so for long enough to say the start is
    /// over: a server says it is ready before it starts to load the project, so a moment of rest is not the end of it.
    idle_since: Option<Instant>,
}

impl LspNotice {
    /// How long a server has to be ready with nothing to do for its start to be over.
    pub const SETTLE: Duration = Duration::from_millis(1500);

    /// Whether the server is at rest and the start is going on all the same: it is to be looked at again once [`SETTLE`](Self::SETTLE)
    /// has passed, whether or not the server says anything meanwhile.
    pub fn is_settling(&self) -> bool {
        self.idle_since.is_some() && !self.over
    }

    /// How long from `now` until the rest that is going on has lasted [`SETTLE`](Self::SETTLE), which is when it is to be looked at
    /// again; `None` when there is no rest to wait for (the server is working, or the start is over).
    ///
    /// A look that finds the rest too short has to ask this for when to look next: the rest that it was waiting for may have been
    /// broken by work and begun again since, and nothing else touches the workspace once the server has nothing more to say.
    pub fn settles_in(&self, now: Instant) -> Option<Duration> {
        let since = self.idle_since.filter(|_| !self.over)?;
        Some(Self::SETTLE.saturating_sub(now.saturating_duration_since(since)))
    }

    /// Brings the notification to what `summary` says of the server at `now`, which is `None` when there is nothing to say (no
    /// server is asked for the file that is shown).
    pub fn step(
        &mut self,
        notifications: &mut Notifications,
        now: Instant,
        summary: Option<&Summary>,
    ) {
        let Some(summary) = summary else {
            return;
        };
        // What the notifications are about is called by its own name: `rust-analyzer`.
        let name = summary.server.as_str();
        match summary.status.as_ref() {
            Some(Status::Starting) => {
                // Starting while the last start was over is a new start.
                if self.over {
                    *self = Self::default();
                }
                self.working(notifications, format!("{name} starting\u{2026}"), None);
            }
            Some(Status::Ready) if self.over => {}
            Some(Status::Ready) => match &summary.progress {
                Some(progress) => {
                    self.idle_since = None;
                    // The percentage is not in the message: it is the notification's fraction, and what shows the notification says it as it
                    // glides there, which is what keeps the number from jumping with each report the server makes. The server's label often
                    // has it in already ("Indexing 95%"), and is shortened to what the job is.
                    let title = match summary.progress_percentage {
                        Some(percent) => progress
                            .strip_suffix(&format!(" {percent}%"))
                            .unwrap_or(progress),
                        None => progress,
                    };
                    // As the status bar did: no percentage yet (or 0) is not known, which is shown as a bar that sweeps.
                    let fraction = summary
                        .progress_percentage
                        .filter(|&percent| percent > 0)
                        .map(|percent| (percent as f32 / 100.0).clamp(0.0, 1.0));
                    self.working(notifications, format!("{name}: {title}"), fraction);
                }
                // Ready and idle for long enough: the start is over. If it was never seen going on, there is nothing to end.
                None if self.id.is_none() => {
                    self.end(notifications, Level::Success, format!("{name} ready"));
                }
                None => {
                    let since = *self.idle_since.get_or_insert(now);
                    if now.saturating_duration_since(since) >= Self::SETTLE {
                        self.end(notifications, Level::Success, format!("{name} ready"));
                    }
                }
            },
            Some(Status::Failed(why)) if !self.over => {
                self.end(notifications, Level::Error, format!("{name} failed: {why}"));
            }
            Some(Status::Failed(_) | Status::Stopped) | None => {}
        }
    }

    /// Forgets what was told, and takes the notification of a start that is going on away: the folder was closed.
    pub fn reset(&mut self, notifications: &mut Notifications) {
        if let Some(id) = self.id.take() {
            notifications.remove(id);
        }
        *self = Self::default();
    }

    fn working(
        &mut self,
        notifications: &mut Notifications,
        message: String,
        progress: Option<f32>,
    ) {
        let id = *self
            .id
            .get_or_insert_with(|| notifications.begin(message.clone()));
        notifications.update(id, message);
        notifications.set_progress(id, progress);
    }

    fn end(&mut self, notifications: &mut Notifications, level: Level, message: String) {
        match self.id {
            Some(id) => notifications.finish(id, level, message),
            // A failure that was never seen starting is told all the same.
            None if level == Level::Error => {
                notifications.push(level, message);
            }
            None => {}
        }
        self.idle_since = None;
        self.over = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(status: Status, progress: Option<&str>, percent: Option<u32>) -> Summary {
        Summary {
            status: Some(status),
            progress: progress.map(str::to_owned),
            progress_percentage: percent,
            fill_pending: false,
            server: "rust-analyzer".to_owned(),
            errors: 0,
            warnings: 0,
        }
    }

    fn latest(notifications: &Notifications) -> (String, Level, bool) {
        let item = notifications
            .latest()
            .expect("something was told");
        (item.message.clone(), item.level, item.loading)
    }

    struct Run {
        notice: LspNotice,
        notifications: Notifications,
        start: Instant,
    }

    impl Run {
        fn new() -> Self {
            Self {
                notice: LspNotice::default(),
                notifications: Notifications::default(),
                start: Instant::now(),
            }
        }

        /// The server says `summary` `after` the start of the run.
        fn says(&mut self, after: Duration, summary: &Summary) {
            self.notice
                .step(&mut self.notifications, self.start + after, Some(summary));
        }
    }

    const NOW: Duration = Duration::ZERO;

    #[test]
    fn the_start_is_told_going_on_with_what_it_loads_and_ends_when_the_server_has_been_at_rest_for_a_while()
     {
        let mut run = Run::new();
        run.says(NOW, &summary(Status::Starting, None, None));
        assert_eq!(
            latest(&run.notifications),
            (
                "rust-analyzer starting\u{2026}".to_owned(),
                Level::Info,
                true
            )
        );
        run.says(NOW, &summary(Status::Starting, None, None));
        assert_eq!(
            run.notifications.items().len(),
            1,
            "told once, whatever the number of times it is looked at"
        );

        run.says(NOW, &summary(Status::Ready, Some("Indexing"), Some(45)));
        assert_eq!(
            latest(&run.notifications),
            ("rust-analyzer: Indexing".to_owned(), Level::Info, true),
            "the number is not in the message: whatever shows the notification says it, gliding"
        );
        assert_eq!(
            run.notifications
                .latest()
                .expect("told")
                .progress,
            Some(0.45),
            "how far it is is the percentage"
        );
        run.says(NOW, &summary(Status::Ready, Some("Fetching"), None));
        assert_eq!(latest(&run.notifications).0, "rust-analyzer: Fetching");
        assert_eq!(
            run.notifications
                .latest()
                .expect("told")
                .progress,
            None,
            "no percentage: not known"
        );
        run.says(NOW, &summary(Status::Ready, Some("Fetching"), Some(0)));
        assert_eq!(
            run.notifications
                .latest()
                .expect("told")
                .progress,
            None,
            "0% is not known either, as in the status bar"
        );
        run.says(NOW, &summary(Status::Ready, Some("Indexing 95%"), Some(95)));
        assert_eq!(
            latest(&run.notifications).0,
            "rust-analyzer: Indexing",
            "the server's own percentage is not left in it"
        );
        assert_eq!(
            run.notifications
                .latest()
                .expect("told")
                .progress,
            Some(0.95)
        );
        run.says(NOW, &summary(Status::Ready, Some("Fetching 0%"), Some(0)));
        assert_eq!(
            latest(&run.notifications).0,
            "rust-analyzer: Fetching",
            "nor is a 0%, which is not known"
        );
        run.says(
            NOW,
            &summary(Status::Ready, Some("Roots: 12% done"), Some(12)),
        );
        assert_eq!(
            latest(&run.notifications).0,
            "rust-analyzer: Roots: 12% done",
            "only the percentage that ends it is the server's own"
        );

        run.says(NOW, &summary(Status::Ready, None, None));
        assert_eq!(
            latest(&run.notifications).2,
            true,
            "at rest, but not for long enough: it may be about to load the project"
        );
        assert!(run.notice.is_settling());
        run.says(LspNotice::SETTLE, &summary(Status::Ready, None, None));
        assert_eq!(
            latest(&run.notifications),
            ("rust-analyzer ready".to_owned(), Level::Success, false)
        );
        assert_eq!(
            run.notifications.items().len(),
            1,
            "the same notification ended"
        );
        assert!(!run.notice.is_settling());
    }

    #[test]
    fn a_server_that_says_it_is_ready_and_then_loads_the_project_is_not_told_ready_until_that_is_over()
     {
        let mut run = Run::new();
        let step = LspNotice::SETTLE / 3;
        run.says(NOW, &summary(Status::Starting, None, None));
        run.says(step, &summary(Status::Ready, None, None));
        run.says(
            step * 2,
            &summary(Status::Ready, Some("Roots Scanned"), Some(10)),
        );
        assert!(
            !run.notice.is_settling(),
            "it is working: it is not at rest"
        );
        // Long after it first was at rest, it is at rest again: the time it was at rest before does not count.
        run.says(LspNotice::SETTLE * 2, &summary(Status::Ready, None, None));
        assert_eq!(latest(&run.notifications).2, true, "the rest begins now");
        run.says(LspNotice::SETTLE * 3, &summary(Status::Ready, None, None));
        assert_eq!(
            latest(&run.notifications),
            ("rust-analyzer ready".to_owned(), Level::Success, false)
        );
    }

    #[test]
    fn a_rest_that_was_broken_and_begun_again_is_looked_at_again_when_it_has_lasted_long_enough() {
        let mut run = Run::new();
        let tenth = LspNotice::SETTLE / 15;
        run.says(NOW, &summary(Status::Starting, None, None));
        run.says(NOW, &summary(Status::Ready, Some("cargo check"), None));
        assert_eq!(
            run.notice.settles_in(run.start),
            None,
            "working: nothing to wait for"
        );
        run.says(tenth, &summary(Status::Ready, None, None));
        assert_eq!(
            run.notice.settles_in(run.start + tenth),
            Some(LspNotice::SETTLE)
        );
        // It is checked again before the rest was long enough, and is at rest again after that.
        run.says(
            tenth * 5,
            &summary(Status::Ready, Some("cargo check"), None),
        );
        run.says(tenth * 10, &summary(Status::Ready, None, None));
        // The look that was waiting for the first rest finds the second one too short, and has to say when to look next.
        let at = run.start + LspNotice::SETTLE + tenth;
        run.notice.step(
            &mut run.notifications,
            at,
            Some(&summary(Status::Ready, None, None)),
        );
        assert_eq!(
            latest(&run.notifications).2,
            true,
            "not at rest for long enough yet"
        );
        let wait = run
            .notice
            .settles_in(at)
            .expect("still at rest, and the start is not over: look again");
        // The second rest began at 10 tenths and has to last SETTLE (15); the look is at 16.
        assert_eq!(wait, tenth * 9);
        run.notice.step(
            &mut run.notifications,
            at + wait,
            Some(&summary(Status::Ready, None, None)),
        );
        assert_eq!(
            latest(&run.notifications),
            ("rust-analyzer ready".to_owned(), Level::Success, false)
        );
        assert_eq!(
            run.notice.settles_in(at + wait),
            None,
            "over: nothing to wait for"
        );
    }

    #[test]
    fn the_server_checking_the_project_later_is_not_told() {
        let mut run = Run::new();
        run.says(NOW, &summary(Status::Starting, None, None));
        run.says(NOW, &summary(Status::Ready, None, None));
        run.says(LspNotice::SETTLE, &summary(Status::Ready, None, None));
        run.says(
            LspNotice::SETTLE,
            &summary(Status::Ready, Some("cargo check"), Some(10)),
        );
        run.says(LspNotice::SETTLE * 3, &summary(Status::Ready, None, None));
        assert_eq!(run.notifications.items().len(), 1);
        assert_eq!(latest(&run.notifications).0, "rust-analyzer ready");
    }

    #[test]
    fn a_server_that_starts_again_is_told_again() {
        let mut run = Run::new();
        run.says(NOW, &summary(Status::Starting, None, None));
        run.says(NOW, &summary(Status::Ready, None, None));
        run.says(LspNotice::SETTLE, &summary(Status::Ready, None, None));
        run.says(LspNotice::SETTLE, &summary(Status::Starting, None, None));
        assert_eq!(run.notifications.items().len(), 2);
        assert_eq!(
            latest(&run.notifications),
            (
                "rust-analyzer starting\u{2026}".to_owned(),
                Level::Info,
                true
            )
        );
    }

    #[test]
    fn a_server_that_failed_is_told_as_an_error_with_why_whether_or_not_it_was_seen_starting() {
        let mut run = Run::new();
        run.says(NOW, &summary(Status::Starting, None, None));
        run.says(
            NOW,
            &summary(Status::Failed("no such file".to_owned()), None, None),
        );
        assert_eq!(
            latest(&run.notifications),
            (
                "rust-analyzer failed: no such file".to_owned(),
                Level::Error,
                false
            )
        );
        assert_eq!(run.notifications.items().len(), 1);
        run.says(
            NOW,
            &summary(Status::Failed("no such file".to_owned()), None, None),
        );
        assert_eq!(run.notifications.items().len(), 1, "told once");

        let mut unseen = Run::new();
        unseen.says(NOW, &summary(Status::Failed("gone".to_owned()), None, None));
        assert_eq!(latest(&unseen.notifications).1, Level::Error);
    }

    #[test]
    fn a_server_that_was_ready_before_it_was_looked_at_says_nothing_and_nothing_to_say_changes_nothing()
     {
        let mut run = Run::new();
        run.notice
            .step(&mut run.notifications, run.start, None);
        run.says(NOW, &summary(Status::Ready, None, None));
        run.says(LspNotice::SETTLE, &summary(Status::Stopped, None, None));
        assert!(
            run.notifications.is_empty(),
            "no start was seen, so none ended"
        );
        assert!(!run.notice.is_settling());
    }

    #[test]
    fn closing_the_folder_takes_a_start_that_is_going_on_away() {
        let mut run = Run::new();
        run.says(NOW, &summary(Status::Starting, None, None));
        run.says(NOW, &summary(Status::Ready, None, None));
        assert!(run.notice.is_settling());
        run.notice.reset(&mut run.notifications);
        assert!(run.notifications.is_empty());
        assert!(!run.notice.is_settling());
        run.says(NOW, &summary(Status::Starting, None, None));
        assert_eq!(
            run.notifications.items().len(),
            1,
            "and the next folder is told as the first was"
        );
    }

    #[test]
    fn the_notifications_name_the_server_that_they_are_about() {
        let mut run = Run::new();
        let mut named = |status, progress: Option<&str>| {
            let mut said = summary(status, progress, None);
            said.server = "pyright".to_owned();
            said
        };
        run.says(NOW, &named(Status::Starting, None));
        assert_eq!(latest(&run.notifications).0, "pyright starting\u{2026}");
        run.says(NOW, &named(Status::Ready, Some("Indexing")));
        assert_eq!(latest(&run.notifications).0, "pyright: Indexing");
        run.says(LspNotice::SETTLE, &named(Status::Ready, None));
        run.says(LspNotice::SETTLE * 2, &named(Status::Ready, None));
        assert_eq!(latest(&run.notifications).0, "pyright ready");
        let mut run = Run::new();
        run.says(NOW, &named(Status::Failed("no such file".into()), None));
        assert_eq!(latest(&run.notifications).0, "pyright failed: no such file");
    }
}
