<img src="assets/icons/scamper.png" alt="A light-blue boot with a wing" width="96">

# Scamper

Run Minecraft servers on your own computer. Scamper is one small native program for Linux, macOS and Windows. It downloads the server and the right version of Java for you.

- **Vanilla, Paper and Fabric**, from Minecraft 1.8 to the newest release
- **Console** with commands, colours and history
- **Players**: see who's online; make operator, kick or ban
- **Settings** in plain language instead of editing `server.properties`
- **Safe by default**: closing Scamper saves and stops your servers first, downloads are verified where the publisher provides a checksum, and old versions get the Log4Shell fix

## Run it

You need [Rust](https://rustup.rs). Then:

```sh
cargo run --release
```

The finished program is `target/release/scamper` (`scamper.exe` on Windows). It needs no other files.

## Playing with friends

The addresses on a server's page work on your computer and your home network. For friends elsewhere, you need to forward the server's port on your router, or use a private network such as Tailscale. Turn on the allowlist before you open a server to the internet.

If friends on your home network can't join a server on a Windows PC, check the firewall. Windows asks whether to allow Java the first time a server starts, and treats some home networks as public. In **Settings > Network & internet**, set your home network to **Private**, and allow Java on private networks. Allowing it on public networks also lets people on places like café Wi-Fi reach your server while it runs.

## Where things are kept

| System  | Folder |
| ------- | ------ |
| Linux   | `~/.local/share/scamper` |
| macOS   | `~/Library/Application Support/Scamper` |
| Windows | `%LOCALAPPDATA%\Scamper\data` |

Each server is an ordinary server folder inside `servers`, so you can back it up or move it like any other. Set `SCAMPER_HOME` to use a different location.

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
