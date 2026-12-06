# qBittorrent Client

A native desktop client for managing a qBittorrent server through its WebUI API, built with Rust and CPUI.

Clone with `git clone --recurse-submodules https://github.com/adrianRfeeger/QbittorrentClient.git` to fetch the pinned CPUI dependency. From an existing checkout, run `git submodule update --init --recursive`.

Run `cargo run --locked --release`, open **Connections**, and enter your server’s WebUI URL and credentials. Select **Test Connection**, then **Save & Connect**.
