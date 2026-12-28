//! Makes sense of the server's console output.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Error,
    /// Something the person typed.
    Command,
    /// A message from Scamper itself.
    Note,
}

#[derive(Clone, Debug)]
pub struct LogLine {
    pub level: Level,
    /// `12:34:56`, or empty when the line had no timestamp.
    pub time: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Ready,
    Joined(String),
    Left(String),
    /// Everything is safely on disk.
    Saved,
}

/// Handles both `[12:34:56] [Server thread/INFO]: msg` (vanilla, Fabric) and
/// `[12:34:56 INFO]: msg` (Paper). Anything else continues the previous line,
/// for example a stack trace, and keeps its level.
pub fn parse(raw: &str, previous: Level) -> LogLine {
    let clean = strip_ansi(raw);
    let clean = clean.trim_end();
    if let Some(line) = parse_header(clean) {
        return line;
    }
    let level = match previous {
        Level::Command | Level::Note => Level::Info,
        other => other,
    };
    LogLine { level, time: String::new(), text: clean.replace('\t', "    ") }
}

fn parse_header(line: &str) -> Option<LogLine> {
    let rest = line.strip_prefix('[')?;
    let time = rest.get(..8)?;
    if !time.bytes().enumerate().all(|(i, b)| if i % 3 == 2 { b == b':' } else { b.is_ascii_digit() }) {
        return None;
    }
    let (header, text) = rest[8..].split_once("]: ").or_else(|| {
        // Newer Fabric adds the logger's name: `[time] [thread/INFO] (Minecraft) msg`
        let (header, text) = rest[8..].split_once("] (")?;
        Some((header, text.split_once(") ")?.1))
    })?;
    let level = match header.rsplit(['/', ' ', '[']).next()? {
        "WARN" => Level::Warn,
        "ERROR" | "FATAL" => Level::Error,
        _ => Level::Info,
    };
    Some(LogLine { level, time: time.to_owned(), text: text.replace('\t', "    ") })
}

/// Chat can't fake these: it always arrives as `<name> message`.
pub fn event(line: &LogLine) -> Option<Event> {
    if line.level != Level::Info || line.time.is_empty() {
        return None;
    }
    let text = line.text.as_str();
    // Paper 26.3 puts this before what vanilla says on its own.
    let text = text.strip_prefix("System chat: ").unwrap_or(text);
    if text.starts_with("Done (") && text.contains("For help") {
        return Some(Event::Ready);
    }
    // The second is from before 1.13.
    if text == "Saved the game" || text == "Saved the world" {
        return Some(Event::Saved);
    }
    if let Some(name) = text.strip_suffix(" joined the game") {
        // `Bob (formerly known as Rob) joined the game`
        let name = name.split(" (formerly known as ").next().unwrap_or(name);
        return is_player_name(name).then(|| Event::Joined(name.to_owned()));
    }
    if let Some(name) = text.strip_suffix(" left the game") {
        return is_player_name(name).then(|| Event::Left(name.to_owned()));
    }
    None
}

/// The leading `.` or `*` is what Bedrock bridges put in front of player names.
pub fn is_player_name(name: &str) -> bool {
    let bare = name.strip_prefix(['.', '*']).unwrap_or(name);
    (1..=16).contains(&bare.len()) && bare.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Explains why a server stopped unexpectedly, when the log makes it obvious.
pub fn diagnose<'a>(lines: impl DoubleEndedIterator<Item = &'a str>) -> Option<&'static str> {
    const CAUSES: &[(&str, &str)] = &[
        ("FAILED TO BIND TO PORT", "Another program is already using this server's port. Change the port in Settings, or close the other program."),
        ("You need to agree to the EULA", "Minecraft's EULA hasn't been accepted for this server."),
        ("UnsupportedClassVersionError", "This server, or one of its mods or plugins, needs a newer version of Java."),
        ("OutOfMemoryError", "The server ran out of memory. Give it more in Settings."),
        ("Could not reserve enough space", "There isn't enough free memory on this computer. Lower the server's memory in Settings."),
        ("insufficient memory for the Java Runtime", "There isn't enough free memory on this computer. Lower the server's memory in Settings."),
        ("session.lock", "This world is already open in another server."),
        ("Incompatible mods found", "Some mods don't work together. The console lists which ones."),
        ("No space left on device", "The disk is full."),
    ];
    lines.rev().take(400).find_map(|line| {
        CAUSES.iter().find(|(needle, _)| line.contains(needle)).map(|(_, why)| *why)
    })
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => {
                if chars.next_if_eq(&'[').is_some() {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
            }
            // Old colour codes such as `§a`.
            '§' => {
                chars.next();
            }
            '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> LogLine {
        parse(s, Level::Info)
    }

    #[test]
    fn understands_each_server_type() {
        for raw in [
            "[12:34:56] [Server thread/INFO]: Done (3.2s)! For help, type \"help\"",
            "[12:34:56 INFO]: Done (3.2s)! For help, type \"help\"",
            "[12:34:56] [Server thread/INFO] (Minecraft) Done (3.2s)! For help, type \"help\"",
            "\u{1b}[32m[12:34:56 INFO]: Done (3.2s)! For help, type \"help\"\u{1b}[m",
        ] {
            let line = p(raw);
            assert_eq!((line.time.as_str(), event(&line)), ("12:34:56", Some(Event::Ready)), "{raw}");
        }
        assert_eq!(p("[12:34:56] [main/WARN]: hm").level, Level::Warn);
        assert_eq!(p("[12:34:56 ERROR]: bad").level, Level::Error);
    }

    #[test]
    fn stack_traces_keep_their_level() {
        let line = parse("\tat net.minecraft.Main", Level::Error);
        assert_eq!((line.level, line.text.as_str()), (Level::Error, "    at net.minecraft.Main"));
    }

    #[test]
    fn tracks_players_but_not_chat() {
        assert_eq!(event(&p("[12:34:56 INFO]: Steve joined the game")), Some(Event::Joined("Steve".into())));
        assert_eq!(event(&p("[12:34:56 INFO]: .Bedrock_1 left the game")), Some(Event::Left(".Bedrock_1".into())));
        assert_eq!(
            event(&p("[12:34:56 INFO]: New (formerly known as Old) joined the game")),
            Some(Event::Joined("New".into()))
        );
        assert_eq!(event(&p("[12:34:56 INFO]: <Alex> Steve joined the game")), None);
        assert_eq!(event(&p("[12:34:56 INFO]: [Alex: Steve left the game")), None);
        assert_eq!(event(&p("Steve joined the game")), None);
    }

    #[test]
    fn understands_papers_prefix() {
        let said = |text: &str| event(&p(&format!("[12:34:56] [Server thread/INFO]: System chat: {text}")));
        assert_eq!(said("Saved the game"), Some(Event::Saved));
        assert_eq!(said("Steve joined the game"), Some(Event::Joined("Steve".into())));
        assert_eq!(said("Steve left the game"), Some(Event::Left("Steve".into())));
        assert_eq!(said("<Alex> Steve joined the game"), None);
        assert_eq!(said("[Alex] Saved the game"), None);
        assert_eq!(event(&p("[12:34:56 INFO]: <Alex> System chat: Saved the game")), None);
    }

    #[test]
    fn odd_lines_do_not_panic() {
        for raw in ["", "[", "[12:34", "[éééééééé]: x", "[12:34:56", "\u{1b}", "§", "[12:34:56]"] {
            p(raw);
        }
    }
}
