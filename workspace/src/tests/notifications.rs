use super::*;

fn messages(notifications: &Notifications) -> Vec<&str> {
    notifications
        .items()
        .iter()
        .map(|item| item.message.as_str())
        .collect()
}

#[test]
fn what_is_said_is_a_toast_and_unread_and_the_newest_is_last() {
    let mut notifications = Notifications::default();
    assert!(notifications.is_empty());
    let first = notifications.push(Level::Info, "one");
    let second = notifications.push(Level::Error, String::from("two"));
    assert_ne!(first, second, "each is its own");
    assert_eq!(messages(&notifications), ["one", "two"]);
    let latest = notifications
        .latest()
        .expect("something was said");
    assert_eq!(
        (latest.level, latest.toast, latest.unread, latest.loading),
        (Level::Error, true, true, false)
    );
    assert_eq!(notifications.unread_count(), 2);
}

#[test]
fn only_what_is_over_and_not_a_warning_or_an_error_goes_away_by_itself() {
    // Fewer than the toasts that fit, so that none of them was sent to the center for being too many.
    let mut notifications = Notifications::default();
    let info = notifications.push(Level::Info, "i");
    let success = notifications.push(Level::Success, "s");
    let warning = notifications.push(Level::Warning, "w");
    let loading = notifications.begin("l");
    let hides = |notifications: &Notifications, id| {
        notifications
            .get(id)
            .expect("kept")
            .hides_by_itself()
    };
    assert!(hides(&notifications, info) && hides(&notifications, success));
    assert!(
        !hides(&notifications, warning),
        "a warning stays until it is hidden"
    );
    assert!(!hides(&notifications, loading), "what is going on stays");

    let mut notifications = Notifications::default();
    let error = notifications.push(Level::Error, "e");
    assert!(
        !hides(&notifications, error),
        "an error stays until it is hidden"
    );
    notifications.hide_toast(error);
    notifications.finish(error, Level::Info, "done");
    assert!(
        !hides(&notifications, error),
        "a toast that is not shown does not go away: it is not there"
    );
}

#[test]
fn something_that_is_going_on_is_changed_where_it_is_when_it_ends() {
    let mut notifications = Notifications::default();
    let id = notifications.begin("Pushing\u{2026}");
    notifications.push(Level::Info, "other");
    assert!(notifications.get(id).expect("kept").loading);
    notifications.update(id, "Pushing 40%");
    assert_eq!(notifications.get(id).expect("kept").message, "Pushing 40%");
    notifications.mark_all_read();
    assert_eq!(notifications.unread_count(), 0);

    notifications.finish(id, Level::Success, "Pushed");
    let done = notifications.get(id).expect("kept");
    assert_eq!(
        (done.loading, done.level, done.message.as_str(), done.unread),
        (false, Level::Success, "Pushed", true)
    );
    assert_eq!(
        messages(&notifications),
        ["Pushed", "other"],
        "it kept its place"
    );
    assert_eq!(notifications.unread_count(), 1);

    notifications.update(id, "too late");
    assert_eq!(
        notifications.get(id).expect("kept").message,
        "Pushed",
        "what is over is not told more of"
    );
}

#[test]
fn a_toast_that_was_hidden_stays_in_the_center_and_stays_hidden_when_what_it_says_ends() {
    let mut notifications = Notifications::default();
    let id = notifications.begin("Installing\u{2026}");
    notifications.hide_toast(id);
    assert!(!notifications.get(id).expect("kept").toast);
    assert!(notifications.toasts().is_empty());
    notifications.finish(id, Level::Success, "Installed");
    assert!(
        !notifications.get(id).expect("kept").toast,
        "it does not pop up again"
    );
    assert_eq!(notifications.items().len(), 1, "it is in the center");
}

#[test]
fn there_are_never_more_toasts_than_fit_and_the_oldest_goes_to_the_center() {
    let mut notifications = Notifications::default();
    let ids: Vec<_> = (0..Notifications::MAX_TOASTS + 2)
        .map(|n| notifications.push(Level::Info, format!("m{n}")))
        .collect();
    let shown: Vec<_> = notifications
        .toasts()
        .iter()
        .map(|toast| toast.id)
        .collect();
    assert_eq!(shown, ids[2..], "the newest are shown, the oldest first");
    assert_eq!(notifications.items().len(), ids.len(), "none is lost");
}

#[test]
fn one_is_removed_and_clear_keeps_only_what_is_going_on() {
    let mut notifications = Notifications::default();
    let a = notifications.push(Level::Info, "a");
    let running = notifications.begin("running");
    notifications.push(Level::Error, "b");
    notifications.remove(a);
    assert_eq!(messages(&notifications), ["running", "b"]);
    notifications.remove(a);
    assert_eq!(
        notifications.items().len(),
        2,
        "removing it twice changes nothing"
    );
    notifications.clear();
    assert_eq!(messages(&notifications), ["running"]);
    assert!(notifications.get(running).is_some());
    let mut empty = Notifications::default();
    empty.clear();
    assert!(empty.is_empty());
}

#[test]
fn the_oldest_that_is_over_goes_when_too_many_are_kept_but_not_what_is_going_on() {
    let mut notifications = Notifications::default();
    let running = notifications.begin("running");
    for n in 0..Notifications::MAX_KEPT + 5 {
        notifications.push(Level::Info, format!("m{n}"));
    }
    assert_eq!(notifications.items().len(), Notifications::MAX_KEPT);
    assert!(
        notifications.get(running).is_some(),
        "what is going on is not dropped for age"
    );
    assert_eq!(
        notifications.latest().expect("kept").message,
        format!("m{}", Notifications::MAX_KEPT + 4)
    );
}

#[test]
fn a_clone_is_not_changed_by_what_happens_to_the_original() {
    let mut notifications = Notifications::default();
    let id = notifications.push(Level::Info, "a");
    let before = notifications.clone();
    notifications.remove(id);
    notifications.push(Level::Info, "b");
    assert_eq!(messages(&before), ["a"]);
}

#[test]
fn what_is_going_on_has_a_progress_that_is_a_fraction_or_not_known_and_is_gone_when_it_ends() {
    let mut notifications = Notifications::default();
    let id = notifications.begin("Pushing");
    assert_eq!(
        notifications.get(id).expect("kept").progress,
        None,
        "not known until it is said"
    );
    notifications.set_progress(id, Some(0.25));
    assert_eq!(notifications.get(id).expect("kept").progress, Some(0.25));
    notifications.set_progress(id, Some(7.0));
    assert_eq!(
        notifications.get(id).expect("kept").progress,
        Some(1.0),
        "no more than all"
    );
    notifications.set_progress(id, Some(-1.0));
    assert_eq!(
        notifications.get(id).expect("kept").progress,
        Some(0.0),
        "no less than none"
    );
    notifications.set_progress(id, Some(f32::NAN));
    assert_eq!(
        notifications.get(id).expect("kept").progress,
        None,
        "what is not a number is not known"
    );
    notifications.set_progress(id, None);
    assert_eq!(notifications.get(id).expect("kept").progress, None);

    notifications.set_progress(id, Some(0.5));
    notifications.finish(id, Level::Success, "Pushed");
    assert_eq!(
        notifications.get(id).expect("kept").progress,
        None,
        "over: nothing to show how far it is"
    );
    notifications.set_progress(id, Some(0.5));
    assert_eq!(
        notifications.get(id).expect("kept").progress,
        None,
        "what is over is not told more of"
    );

    let said = notifications.push(Level::Info, "said");
    notifications.set_progress(said, Some(0.5));
    assert_eq!(
        notifications.get(said).expect("kept").progress,
        None,
        "only what is going on has one"
    );
}
