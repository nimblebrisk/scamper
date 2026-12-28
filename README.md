<img src="assets/icons/scamper.png" alt="A light-blue boot with a wing" width="96">

# Scamper

Run Minecraft servers on your own computer. Scamper is one small native program for Linux, macOS and Windows. It downloads the server and the right version of Java for you.

- **Vanilla, Paper and Fabric**, from Minecraft 1.8 to the newest release
- **Backups** by hand, on a schedule and after you play, put back with one click
- **Updates** to newer versions, with a backup made first
- **Plugins and mods** from [Modrinth](https://modrinth.com), found, installed and updated inside Scamper
- **Players**: see who's online, and manage the allowlist, operators and bans
- **Console** with commands, colours, history and search
- **Settings** in plain language instead of editing `server.properties`
- **Your own worlds**: start from a seed, or bring one from single player
- **Safe by default**: closing Scamper saves and stops your servers first, downloads are verified where the publisher provides a checksum, and old versions get the Log4Shell fix

## Download

Get Scamper for Windows, macOS or Linux from the [latest release](https://github.com/nimblebrisk/scamper/releases/latest). That page also explains the warning Windows or macOS shows the first time. Only the person hosting needs Scamper: friends who join just need Minecraft: Java Edition.

To build it yourself, install [Rust](https://rustup.rs), then:

```sh
cargo run --release
```

The finished program is `target/release/scamper` (`scamper.exe` on Windows). It needs no other files.

## Playing with friends

The addresses on a server's page work on your computer and your home network. For friends elsewhere, choose **Invite friends** on the server's page. It offers three ways:

- **Open your router** automatically, if it supports UPnP. The port is only open while the server runs.
- **playit.gg**, a free service that works with any router.
- **Tailscale**, a free private network between you and your friends.

Turn on the allowlist before you open a server to the internet.

If friends on your home network can't join a server on a Windows PC, check the firewall. Windows asks whether to allow Java the first time a server starts, and treats some home networks as public. In **Settings > Network & internet**, set your home network to **Private**, and allow Java on private networks. Allowing it on public networks also lets people on places like café Wi-Fi reach your server while it runs.

## Where things are kept

| System  | Folder |
| ------- | ------ |
| Linux   | `~/.local/share/scamper` |
| macOS   | `~/Library/Application Support/Scamper` |
| Windows | `%LOCALAPPDATA%\Scamper\data` |

Each server is an ordinary server folder inside `servers`, so you can move it like any other. Its backups are zip files in its `scamper-backups` folder. They leave out logs, files the server downloads again by itself, and a folder called `backups`, where some plugins keep their own. Copy important backups to another disk, as these are lost if this one fails. Set `SCAMPER_HOME` to use a different location.

## What Scamper connects to

- Mojang, PaperMC, Fabric and Adoptium, to download servers and Java. Mojang is also asked for a player's ID when you add them while a server is stopped.
- Modrinth, when you open the Plugins or Mods tab. It's sent your search and a fingerprint of each installed file, to look for updates.
- GitHub, to see whether there's a newer Scamper. You can turn this off in Preferences.

It collects nothing about you.

## Working on Scamper

```sh
cargo test                                # quick tests, no internet needed
cargo test -- --ignored                   # also downloads real servers and Java
SCAMPER_SCREENSHOTS=screenshots cargo test --test ui   # save pictures of each screen
```

To try the interface without a real Minecraft server:

```sh
cargo build --example fake_server
SCAMPER_JAVA=$PWD/target/debug/examples/fake_server cargo run
```

`src/core` does the work (downloads, processes, files) and `src/ui` draws it. Neither depends on the other's details. Colours and fonts are in `src/ui/theme.rs`.

## License

Copyright © 2026 nimblebrisk. Scamper is free software under the [GNU General Public License, version 3](LICENSE). You can use, change and share it, but if you share a changed version, you must share its source code under the same license. It comes with no warranty.

The icons are made from one small drawing, `assets/icons/boot.png`; `assets/icons/make.py` rebuilds them after you change it.

The Geist font is included under the [SIL Open Font License](assets/fonts/OFL.txt). Scamper isn't affiliated with Mojang or Microsoft.
