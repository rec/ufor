//! Portable checks on authored locations, without resolving or rewriting them.

use super::{invalid, unicode};
use crate::{error::Error, identifier::contains};
use serde_json::{Map, Value};
use std::net::Ipv6Addr;

#[derive(Clone, Copy)]
pub(super) enum UrlKind {
    Download,
    Git,
    Stream,
}

pub(super) fn url(value: &str, kind: UrlKind) -> Result<(), Error> {
    let invalid_host = || invalid("asset URL must be absolute and include a valid host");
    if value
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}'))
    {
        return Err(invalid_host());
    }
    let (scheme, remainder) = value
        .trim_start_matches(|character| character <= '\u{20}')
        .split_once("://")
        .ok_or_else(invalid_host)?;
    if !scheme
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        || !scheme
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
    {
        return Err(invalid_host());
    }
    let authority = remainder.split(['/', '?', '#']).next().unwrap_or_default();
    if authority
        .chars()
        .any(|c| contains(unicode::URL_DELIMITERS, c))
    {
        return Err(invalid(
            "asset URL authority contains a normalized delimiter",
        ));
    }
    let (userinfo, host) = authority
        .rsplit_once('@')
        .map_or((None, authority), |(user, host)| (Some(user), host));
    let (hostname, port) = if let Some(bracketed) = host.strip_prefix('[') {
        let (hostname, suffix) = bracketed.split_once(']').ok_or_else(invalid_host)?;
        if !valid_bracketed_host(hostname) {
            return Err(invalid_host());
        }
        let port = if suffix.is_empty() {
            ""
        } else {
            suffix.strip_prefix(':').ok_or_else(invalid_host)?
        };
        (hostname, port)
    } else {
        if host.contains(['[', ']']) || userinfo.is_some_and(|user| user.contains(['[', ']'])) {
            return Err(invalid_host());
        }
        host.split_once(':').unwrap_or((host, ""))
    };
    if hostname.is_empty() {
        return Err(invalid_host());
    }
    if !port.is_empty()
        && (!port.bytes().all(|c| c.is_ascii_digit())
            || port.parse::<u16>().map_or(true, |port| port == 0))
    {
        return Err(invalid("asset URL port must be between 1 and 65535"));
    }
    let fragment = remainder
        .split_once('#')
        .is_some_and(|(_, fragment)| !fragment.is_empty());
    match kind {
        UrlKind::Download if !scheme.eq_ignore_ascii_case("https") => {
            Err(invalid("download URL must use HTTPS"))
        }
        UrlKind::Git
            if !["https", "git", "ssh"]
                .iter()
                .any(|name| scheme.eq_ignore_ascii_case(name))
                && !scheme
                    .get(..4)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("git+")) =>
        {
            Err(invalid("unsupported Git repository URL scheme"))
        }
        UrlKind::Download | UrlKind::Git if fragment => {
            Err(invalid("download and Git URLs must not contain a fragment"))
        }
        UrlKind::Download | UrlKind::Stream if userinfo.is_some() => Err(invalid(
            "download and stream URLs must not contain credentials",
        )),
        UrlKind::Git if userinfo.is_some_and(|userinfo| userinfo.contains(':')) => {
            Err(invalid("Git repository URL must not contain a password"))
        }
        _ => Ok(()),
    }
}

pub(super) fn provider(
    module: &str,
    function: &str,
    arguments: &Map<String, Value>,
) -> Result<(), Error> {
    if !module.split('.').all(python_identifier) {
        return Err(invalid("provider module must be a dotted Python name"));
    }
    if !python_identifier(function) {
        return Err(invalid("provider function must be a Python identifier"));
    }

    let mut count = 1;
    let mut pending: Vec<_> = arguments.values().map(|value| (value, 1)).collect();
    while let Some((value, depth)) = pending.pop() {
        count += 1;
        if count > 10_000 || depth > 64 {
            return Err(Error::Limit(
                "provider arguments (10000 values or 64 levels)",
            ));
        }
        match value {
            Value::Object(values) => {
                pending.extend(values.values().map(|value| (value, depth + 1)))
            }
            Value::Array(values) => pending.extend(values.iter().map(|value| (value, depth + 1))),
            _ => (),
        }
    }
    Ok(())
}

fn python_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    chars
        .next()
        .is_some_and(|c| contains(unicode::PYTHON_START, c))
        && chars.all(|c| {
            contains(unicode::PYTHON_START, c) || contains(unicode::PYTHON_CONTINUE_ONLY, c)
        })
        && unicode::PYTHON_KEYWORDS.binary_search(&value).is_err()
}

fn valid_bracketed_host(host: &str) -> bool {
    if let Some(value) = host.strip_prefix('v') {
        return value.split_once('.').is_some_and(|(version, address)| {
            !version.is_empty()
                && version.bytes().all(|c| c.is_ascii_hexdigit())
                && !address.is_empty()
        });
    }
    let address = match host.split_once('%') {
        Some((address, zone)) if !zone.is_empty() && !zone.contains('%') => address,
        Some(_) => return false,
        None => host,
    };
    address.parse::<Ipv6Addr>().is_ok()
}
