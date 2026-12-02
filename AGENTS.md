# Repository Instructions for Agents

## Always Reinstall / Update After Changes

Whenever you make changes to `jf` that affect the binary or desktop entry, always rebuild and reinstall the local installation so the installed `jf` command and desktop launcher stay up to date:

```sh
cargo build --release
install -Dm755 target/release/jf "$HOME/.local/bin/jf"
sed "s|^Exec=.*|Exec=$HOME/.local/bin/jf %f|; s|^TryExec=.*|TryExec=$HOME/.local/bin/jf|" assets/jf.desktop \
  | install -Dm644 /dev/stdin "$HOME/.local/share/applications/jf.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$HOME/.local/share/applications" || true
```

## Verification

Before reinstalling, run:

```sh
cargo test
```
