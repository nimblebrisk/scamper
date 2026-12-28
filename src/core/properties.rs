//! Reads and writes `server.properties` without disturbing anything we don't
//! understand: comments, ordering and unknown keys all survive a round trip.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Line {
    Pair(String, String),
    Other(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Properties {
    lines: Vec<Line>,
}

impl Properties {
    pub fn parse(text: &str) -> Self {
        let lines = text
            .lines()
            .map(|raw| {
                let line = raw.trim_start();
                if line.is_empty() || line.starts_with(['#', '!']) {
                    return Line::Other(raw.to_owned());
                }
                let (key, value) = split_pair(line);
                Line::Pair(unescape(key), unescape(value))
            })
            .collect();
        Self { lines }
    }

    /// A missing file reads as empty: the server fills in defaults on first start.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Self::parse(&match String::from_utf8(bytes) {
                Ok(text) => text,
                // Older servers write Latin-1.
                Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
            })),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("Couldn't read {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        super::server::write_atomic(path, self.to_text().as_bytes())
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            match line {
                Line::Pair(k, v) => {
                    let _ = writeln!(out, "{}={}", escape(k, true), escape(v, false));
                }
                Line::Other(raw) => {
                    let _ = writeln!(out, "{raw}");
                }
            }
        }
        out
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        // Java keeps the last value when a key is repeated.
        self.lines.iter().rev().find_map(|l| match l {
            Line::Pair(k, v) if k == key => Some(v.as_str()),
            _ => None,
        })
    }

    pub fn set(&mut self, key: &str, value: impl Into<String>) {
        let value = value.into();
        for line in self.lines.iter_mut().rev() {
            if let Line::Pair(k, v) = line
                && k == key
            {
                *v = value;
                return;
            }
        }
        self.lines.push(Line::Pair(key.to_owned(), value));
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.get(key).map_or(default, |v| v.trim().eq_ignore_ascii_case("true"))
    }

    pub fn number(&self, key: &str, default: u32) -> u32 {
        self.get(key).and_then(|v| v.trim().parse().ok()).unwrap_or(default)
    }
}

fn split_pair(line: &str) -> (&str, &str) {
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == '=' || c == ':' {
            return (line[..i].trim_end(), line[i + 1..].trim_start());
        }
    }
    (line, "")
}

fn unescape(s: &str) -> String {
    let mut units: Vec<u16> = Vec::with_capacity(s.len());
    let mut buf = [0u16; 2];
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            units.extend_from_slice(c.encode_utf16(&mut buf));
            continue;
        }
        match chars.next() {
            Some('u') => {
                let code: String = chars.by_ref().take(4).collect();
                units.push(u16::from_str_radix(&code, 16).unwrap_or(0xFFFD));
            }
            Some('n') => units.push(b'\n'.into()),
            Some('t') => units.push(b'\t'.into()),
            Some('r') => units.push(b'\r'.into()),
            Some(other) => units.extend_from_slice(other.encode_utf16(&mut buf)),
            None => {}
        }
    }
    String::from_utf16_lossy(&units)
}

/// Non-ASCII is written as `\uXXXX`, which every Minecraft version understands.
fn escape(s: &str, key: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut buf = [0u16; 2];
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ' ' if i == 0 || key => out.push_str("\\ "),
            '=' | ':' | '#' | '!' if key => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii() => out.push(c),
            c => {
                for unit in c.encode_utf16(&mut buf) {
                    let _ = write!(out, "\\u{unit:04X}");
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_comments_order_and_unknown_keys() {
        let text = "#Minecraft server properties\n#Sun Dec 27\nmystery-key=7\nmotd=Hi\nmax-players=20\n";
        let mut p = Properties::parse(text);
        assert_eq!(p.to_text(), text);
        p.set("motd", "Bye");
        assert_eq!(p.to_text(), text.replace("Hi", "Bye"));
    }

    #[test]
    fn round_trips_awkward_values() {
        for value in ["§aÉlan 🏠", " leading space", "a=b:c#d!", "C:\\worlds\\new", "two\nlines", ""] {
            let mut p = Properties::default();
            p.set("motd", value);
            assert!(p.to_text().is_ascii());
            assert_eq!(Properties::parse(&p.to_text()).get("motd"), Some(value));
        }
    }

    #[test]
    fn reads_what_minecraft_writes() {
        let p = Properties::parse("generator-settings={}\nlevel-type=minecraft\\:normal\npvp=true\n");
        assert_eq!(p.get("level-type"), Some("minecraft:normal"));
        assert!(p.flag("pvp", false));
        assert_eq!(p.number("server-port", 25565), 25565);
    }
}
