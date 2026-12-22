//! How long ago something was, in the words a notification is dated with.

use aimer::time::Duration;

/// `elapsed` as "just now", "40 s ago", "3 min ago", "2 h ago" or "5 d ago": the largest unit it fills.
pub fn ago(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    match seconds {
        0..=9 => "just now".to_owned(),
        10..=59 => format!("{seconds} s ago"),
        60..=3599 => format!("{} min ago", seconds / 60),
        3600..=86399 => format!("{} h ago", seconds / 3600),
        _ => format!("{} d ago", seconds / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_unit_that_is_filled_is_the_one_said() {
        let said = |seconds| ago(Duration::from_secs(seconds));
        assert_eq!(said(0), "just now");
        assert_eq!(said(9), "just now");
        assert_eq!(said(10), "10 s ago");
        assert_eq!(said(59), "59 s ago");
        assert_eq!(said(60), "1 min ago");
        assert_eq!(said(3599), "59 min ago");
        assert_eq!(said(3600), "1 h ago");
        assert_eq!(said(86399), "23 h ago");
        assert_eq!(said(86400), "1 d ago");
        assert_eq!(said(86400 * 40), "40 d ago");
        assert_eq!(
            ago(Duration::from_millis(9_999)),
            "just now",
            "a part of a second is not a second"
        );
    }
}
