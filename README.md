# mai-linux

Linux native launcher, ADX3/Noron controller toolkit, and Proton/Wine compatibility shims for `SDEZ` / `SDGB`.

## Directory Layout

- `rust/noron-native/`: Native Linux `rusb` + serial library & CLI for ADX3 (IO4 / HID / Keyboard modes, sensitivity, touch delay, LED, 3.5s watchdog keepalive).
- `rust/mai-backend/`: Headless Rust backend (`--stdio-rpc` JSON-RPC for UI frontends + direct CLI launcher `mai-backend sdez` / `mai-backend sdgb`).
- `ui-qml/`: PySide6 Qt Quick (QML) frosted-glass launcher UI (sidebar, SDEZ/SDGB cards, collapsible advanced settings drawer, Noron monitor).
- `shims/`: `serial_tiocm_shim.c` (`LD_PRELOAD` serial ioctl/VMIN shim) and `com_timeout_fix.c` (Wine PE64 DLL for `Sinmai.exe` serial timeouts & 18-byte read cap).
- `udev/99-maimai.rules`: udev rules for ADX3 (`0ca3:0021`, `2e3c:5750`, `2e3c:5767/5768`), Aime reader (`f822:0148`), and LED board (`1a86:7523`).
- `docs/NORON_PROTOCOL.md`: ADX3 USB/serial protocol reference.
- `config.example.toml`: Configuration template.

## Quick Start

1. **Install udev rules**:
   ```bash
   sudo cp udev/99-maimai.rules /etc/udev/rules.d/
   sudo udevadm control --reload-rules && sudo udevadm trigger
   ```

2. **Build Rust workspace**:
   ```bash
   cargo build --release
   ```

3. **Build shims** (into your runtime directory, e.g. `/mnt/data/maimai-linux`):
   ```bash
   make -C shims
   ```

4. **Run headless CLI** (no UI):
   ```bash
   ./target/release/mai-backend sdez --monitor 2
   ```

5. **Run QML UI** (requires `PySide6`):
   ```bash
   python3 ui-qml/main.py
   ```
