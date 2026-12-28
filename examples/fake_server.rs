//! Pretends to be a Minecraft server, for testing Scamper without downloading one
//! or accepting Minecraft's EULA. Point `SCAMPER_JAVA` at the built binary.
//!
//! Extra commands: `join NAME`, `leave NAME`, `crash`, `vanish`, `hang`. Set `FAKE_SAVE_SECONDS`
//! to make it stop slowly, as a server with a large world does.

use std::io::BufRead;
use std::time::Duration;

fn say(level: &str, text: &str) {
    println!("[12:34:56] [Server thread/{level}]: {text}");
}

fn main() {
    say("INFO", "Starting minecraft server version 26.4.1");
    say("INFO", "Loading properties");
    say("INFO", "Default game type: SURVIVAL");
    say("INFO", "Preparing level \"world\"");
    say("WARN", "Ambiguity between arguments [teleport, targets] and [teleport, destination]");
    std::thread::sleep(Duration::from_millis(300));
    say("INFO", "Preparing spawn area: 84%");
    say("INFO", "Done (2.418s)! For help, type \"help\"");

    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        match line.split_once(' ').unwrap_or((&line, "")) {
            ("stop", _) => {
                say("INFO", "Stopping the server");
                say("INFO", "Saving worlds");
                let slow = std::env::var("FAKE_SAVE_SECONDS").ok().and_then(|s| s.parse().ok());
                std::thread::sleep(slow.map_or(Duration::from_millis(200), Duration::from_secs));
                return;
            }
            ("join", name) => {
                say("INFO", &format!("{name}[/192.168.1.24:51234] logged in with entity id 204"));
                say("INFO", &format!("{name} joined the game"));
            }
            ("leave", name) => say("INFO", &format!("{name} left the game")),
            // Paper 26.3 has this prefix; other servers don't.
            ("save-off", _) => say("INFO", "System chat: Automatic saving is now disabled"),
            ("save-on", _) => say("INFO", "System chat: Automatic saving is now enabled"),
            ("save-all", _) => {
                say("INFO", "System chat: Saving the game (this may take a moment!)");
                say("INFO", "System chat: Saved the game");
            }
            ("say", text) => say("INFO", &format!("[Server] {text}")),
            ("hang", _) => loop {
                std::thread::sleep(Duration::from_secs(1));
            },
            // Ends the way a program killed by the system does.
            ("vanish", _) => std::process::abort(),
            ("crash", _) => {
                say("ERROR", "Encountered an unexpected exception");
                eprintln!("java.lang.OutOfMemoryError: Java heap space");
                eprintln!("\tat net.minecraft.server.MinecraftServer.tick(MinecraftServer.java:903)");
                std::process::exit(1);
            }
            _ => say("INFO", "Unknown or incomplete command, see below for error"),
        }
    }
    // Real servers keep running when their console goes away.
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}
