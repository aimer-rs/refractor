//! The addresses the protocol names files by (`file://` URIs), and the paths they stand for.

use std::path::{Path, PathBuf};

/// The address of the file at `path`, as the protocol writes one: `file://` and the path, with every
/// byte that is not plain written as `%` and its two digits.
///
/// On Windows the folders are split by `/`, a drive comes after a third slash with its colon as it is
/// (`C:\a` is `file:///C:/a`), and a share's machine is the host (`\\server\share` is
/// `file://server/share`). The `\\?\` prefix that `canonicalize` gives is left out.
pub fn uri_of(path: &Path) -> String {
    use std::fmt::Write;

    let text = path.to_string_lossy();
    let (host, drive, rest) = parts(&text);
    let mut uri = String::with_capacity("file:///".len() + text.len());
    uri.push_str("file://");
    uri.push_str(host);
    if let Some(drive) = drive {
        uri.push('/');
        uri.push_str(drive);
    }
    for byte in rest.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            uri.push(char::from(byte));
        } else if cfg!(windows) && byte == b'\\' {
            uri.push('/');
        } else {
            write!(uri, "%{byte:02X}").expect("writing to a string cannot fail");
        }
    }
    uri
}

/// A path's text as the address is made of it: the machine (empty for this one), the drive (`C:`)
/// if there is one, and the rest. Only Windows has machines and drives in a path.
fn parts(text: &str) -> (&str, Option<&str>, &str) {
    if !cfg!(windows) {
        return ("", None, text);
    }
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return share_parts(share);
    }
    let text = text.strip_prefix(r"\\?\").unwrap_or(text);
    if let Some(share) = text.strip_prefix(r"\\") {
        return share_parts(share);
    }
    match text.as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => ("", Some(&text[..2]), &text[2..]),
        _ => ("", None, text),
    }
}

/// `server\share\a` as the machine `server` and the rest, `\share\a`.
fn share_parts(share: &str) -> (&str, Option<&str>, &str) {
    let end = share.find('\\').unwrap_or(share.len());
    (&share[..end], None, &share[end..])
}

/// The path an address names, if it is one of a file on this machine, or on Windows, of a share.
pub fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // The part before the path is the machine: none, or this one; on Windows, also a share's.
    let (host, path) = if rest.starts_with('/') {
        ("", rest)
    } else {
        let slash = rest.find('/')?;
        let host = &rest[..slash];
        if host == "localhost" {
            ("", &rest[slash..])
        } else if cfg!(windows) {
            (host, &rest[slash..])
        } else {
            return None;
        }
    };
    let path = decoded(path)?;
    if cfg!(windows) {
        return Some(PathBuf::from(windows_path(host, &path)));
    }
    Some(PathBuf::from(path))
}

/// The Windows path of a decoded address path: `/C:/a` is `C:\a`, with the drive in capitals as the
/// system gives it (a server may write it in small letters), and a share's is `\\server\a`.
fn windows_path(host: &str, path: &str) -> String {
    let mut text = String::with_capacity(host.len() + path.len() + 2);
    let path = if !host.is_empty() {
        text.push_str(r"\\");
        text.push_str(host);
        path
    } else {
        match path.as_bytes() {
            [b'/', letter, b':', ..] if letter.is_ascii_alphabetic() => {
                text.push(char::from(letter.to_ascii_uppercase()));
                &path[2..]
            }
            _ => path,
        }
    };
    text.extend(
        path.chars()
            .map(|c| if c == '/' { '\\' } else { c }),
    );
    text
}

/// The text of an address path with each `%` and its two digits read as the byte, if they are bytes
/// that are text.
fn decoded(path: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(path.len());
    let mut remaining = path.bytes();
    while let Some(byte) = remaining.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let (high, low) = (remaining.next()?, remaining.next()?);
        let digit = |digit: u8| char::from(digit).to_digit(16);
        bytes.push((digit(high)? * 16 + digit(low)?) as u8);
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_an_address_with_every_byte_that_is_not_plain_written_in_percent() {
        assert_eq!(
            uri_of(Path::new("/Users/a/src/main.rs")),
            "file:///Users/a/src/main.rs"
        );
        assert_eq!(
            uri_of(Path::new("/Users/a b/main.rs")),
            "file:///Users/a%20b/main.rs"
        );
        assert_eq!(
            uri_of(Path::new("/x/#hash/100%/a?b.rs")),
            "file:///x/%23hash/100%25/a%3Fb.rs"
        );
        assert_eq!(uri_of(Path::new("/x/\u{e9}.rs")), "file:///x/%C3%A9.rs");
        assert_eq!(
            uri_of(Path::new("/keeps/-._~/unreserved.rs")),
            "file:///keeps/-._~/unreserved.rs"
        );
    }

    #[test]
    fn an_address_is_the_path_it_was_made_from_and_only_a_file_address_is_one() {
        for path in [
            "/Users/a/src/main.rs",
            "/Users/a b/main.rs",
            "/x/#hash/100%/a?b.rs",
            "/x/\u{e9}/\u{4f60}\u{597d}/\u{1f600}.rs",
            "/",
        ] {
            assert_eq!(
                path_of(&uri_of(Path::new(path))),
                Some(PathBuf::from(path)),
                "{path}"
            );
        }
        assert_eq!(
            path_of("file:///a/b%2Fc.rs"),
            Some(PathBuf::from("/a/b/c.rs"))
        );
        assert_eq!(
            path_of("file://localhost/a/b.rs"),
            Some(PathBuf::from("/a/b.rs")),
            "a host that is this machine"
        );
        assert_eq!(path_of("http://example.com/a.rs"), None);
        assert_eq!(path_of("untitled:Untitled-1"), None);
        assert_eq!(
            path_of("file:///a/%zz.rs"),
            None,
            "a percent that is not a byte"
        );
        assert_eq!(path_of("file:///a/%ff.rs"), None, "bytes that are not text");
        assert_eq!(path_of("file:///a/%2"), None, "a percent that is cut off");
        assert_eq!(path_of(""), None);
    }

    /// A Windows path is `file:///C:/...`: a slash before the drive, which keeps its colon, and
    /// forward slashes between the folders. `C:\...` written as it is would make the drive the host.
    #[cfg(windows)]
    #[test]
    fn a_windows_path_is_an_address_with_the_drive_after_three_slashes() {
        assert_eq!(
            uri_of(Path::new(r"C:\Users\a\src\main.rs")),
            "file:///C:/Users/a/src/main.rs"
        );
        assert_eq!(
            uri_of(Path::new("D:\\a b\\\u{e9}.rs")),
            "file:///D:/a%20b/%C3%A9.rs"
        );
        assert_eq!(uri_of(Path::new(r"C:\")), "file:///C:/");
        assert_eq!(
            uri_of(Path::new(r"\\?\C:\Users\a.rs")),
            "file:///C:/Users/a.rs",
            "the verbatim prefix that `canonicalize` gives is not part of the address"
        );
        assert_eq!(
            uri_of(Path::new(r"\\server\share\a.rs")),
            "file://server/share/a.rs",
            "a share's machine is the host"
        );
        assert_eq!(
            uri_of(Path::new(r"\\?\UNC\server\share\a.rs")),
            "file://server/share/a.rs"
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_address_is_the_path_it_was_made_from() {
        for path in [
            r"C:\Users\a\src\main.rs",
            "D:\\a b\\#hash\\100%\\\u{e9}\\\u{1f600}.rs",
            r"C:\",
            r"\\server\share\a.rs",
        ] {
            let back = path_of(&uri_of(Path::new(path))).expect("a file address");
            assert_eq!(back.as_os_str(), path, "{path}");
        }
        // What a server may write instead: a drive in small letters, a colon in percent.
        assert_eq!(
            path_of("file:///c%3A/Users/a.rs")
                .expect("a file address")
                .as_os_str(),
            r"C:\Users\a.rs"
        );
        assert_eq!(
            path_of("file:///c:/Users/a.rs")
                .expect("a file address")
                .as_os_str(),
            r"C:\Users\a.rs"
        );
    }
}
