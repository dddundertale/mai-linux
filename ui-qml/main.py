#!/usr/bin/env python3
import json
import os
import subprocess
import sys
import threading
from pathlib import Path

from PySide6.QtCore import QObject, QUrl, Signal, Slot
from PySide6.QtGui import QDesktopServices
from PySide6.QtQml import QQmlApplicationEngine
from PySide6.QtWidgets import QApplication, QFileDialog


def find_backend_bin(repo_root: Path) -> Path:
    for rel in ("target/release/mai-backend", "target/debug/mai-backend"):
        p = repo_root / rel
        if p.is_file():
            return p
    return repo_root / "target/release/mai-backend"


def scan_plugins(plugins_dir: Path) -> list[dict]:
    found = []
    if not plugins_dir.is_dir():
        return found
    for entry in sorted(plugins_dir.iterdir()):
        if not entry.is_dir():
            continue
        manifest = entry / "plugin.json"
        if not manifest.is_file():
            continue
        try:
            meta = json.loads(manifest.read_text(encoding="utf-8"))
        except Exception:
            continue
        pid = str(meta.get("id") or entry.name)
        name = str(meta.get("name") or pid)
        qml_rel = str(meta.get("qml") or "Main.qml")
        qml_path = (entry / qml_rel).resolve()
        if not qml_path.is_file():
            continue
        found.append({
            "id": pid,
            "name": name,
            "version": str(meta.get("version") or "0.1.0"),
            "description": str(meta.get("description") or ""),
            "qmlUrl": QUrl.fromLocalFile(str(qml_path)).toString(),
            "dir": str(entry.resolve()),
        })
    return found


def scan_themes(themes_dir: Path) -> list[dict]:
    found = []
    if not themes_dir.is_dir():
        return found
    for entry in sorted(themes_dir.iterdir()):
        if not entry.is_dir():
            continue
        manifest = entry / "theme.json"
        if not manifest.is_file():
            continue
        try:
            meta = json.loads(manifest.read_text(encoding="utf-8"))
        except Exception:
            continue
        tid = str(meta.get("id") or entry.name)
        name = str(meta.get("name") or tid)
        bg_rel = str(meta.get("bg") or "")
        logo_rel = str(meta.get("logo") or "")
        bg_path = (entry / bg_rel).resolve() if bg_rel else None
        logo_path = (entry / logo_rel).resolve() if logo_rel else None
        found.append({
            "id": tid,
            "name": name,
            "bgUrl": QUrl.fromLocalFile(str(bg_path)).toString() if bg_path and bg_path.is_file() else "",
            "logoUrl": QUrl.fromLocalFile(str(logo_path)).toString() if logo_path and logo_path.is_file() else "",
            "accent": str(meta.get("accent") or "#38bdf8"),
            "accentSoft": str(meta.get("accentSoft") or "#3838bdf8"),
            "accentBorder": str(meta.get("accentBorder") or "#8038bdf8"),
            "accentText": str(meta.get("accentText") or "#7dd3fc"),
            "parallax": bool(meta.get("parallax", False)),
            "snow": bool(meta.get("snow", False)),
        })
    return found


class BackendBridge(QObject):
    rpcResponse = Signal(int, bool, str, str)  # id, ok, data_json, err
    eventReceived = Signal(str, str)          # name, payload_json
    backendExited = Signal(int)

    def __init__(self, backend_bin: Path, plugins_dir: Path, image_dir: Path, themes_dir: Path, parent=None):
        super().__init__(parent)
        self._backend_bin = backend_bin
        self._plugins_dir = plugins_dir
        self._image_dir = image_dir
        self._themes_dir = themes_dir
        self._settings_path = Path.home() / ".config" / "mai-linux" / "ui_settings.json"
        self._proc = None
        self._req_id = 0
        self._lock = threading.Lock()
        self._start_backend()

    def _start_backend(self):
        if not self._backend_bin.is_file():
            return
        self._proc = subprocess.Popen(
            [str(self._backend_bin), "--stdio-rpc"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
        )
        t = threading.Thread(target=self._read_loop, daemon=True)
        t.start()

    def _read_loop(self):
        assert self._proc and self._proc.stdout
        for line in self._proc.stdout:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            kind = msg.get("type")
            if kind == "resp":
                rid = msg.get("id") or 0
                ok = bool(msg.get("ok"))
                data = json.dumps(msg.get("data"))
                err = str(msg.get("err") or "")
                self.rpcResponse.emit(int(rid), ok, data, err)
            elif kind == "event":
                name = str(msg.get("name") or "")
                payload = json.dumps(msg.get("payload") or {})
                self.eventReceived.emit(name, payload)
        code = self._proc.wait() if self._proc else -1
        self.backendExited.emit(code)

    @Slot(str, str, result=int)
    def callRpc(self, cmd: str, args_json: str = "{}") -> int:
        if not self._proc or not self._proc.stdin or self._proc.poll() is not None:
            self.rpcResponse.emit(0, False, "null", "mai-backend 未运行，请先编译 cargo build --release")
            return 0
        with self._lock:
            self._req_id += 1
            rid = self._req_id
            try:
                args = json.loads(args_json) if args_json else {}
            except json.JSONDecodeError:
                args = {}
            req = json.dumps({"id": rid, "cmd": cmd, "args": args}) + "\n"
            self._proc.stdin.write(req)
            self._proc.stdin.flush()
            return rid

    @Slot(result=str)
    def getPluginsJson(self) -> str:
        return json.dumps(scan_plugins(self._plugins_dir))

    @Slot(result=str)
    def getThemesJson(self) -> str:
        return json.dumps(scan_themes(self._themes_dir))

    @Slot(result=str)
    def pickDirectory(self) -> str:
        path = QFileDialog.getExistingDirectory(None, "选择游戏目录 (Package)")
        return path or ""

    @Slot(str)
    def openFolder(self, path: str):
        if path and Path(path).exists():
            QDesktopServices.openUrl(QUrl.fromLocalFile(str(Path(path).resolve())))

    @Slot(str, result=str)
    def pickImageFile(self, title: str = "选择图片") -> str:
        path, _ = QFileDialog.getOpenFileName(
            None,
            title,
            str(Path.home()),
            "Images (*.png *.jpg *.jpeg *.webp *.avif)",
        )
        return path or ""

    @Slot(result=str)
    def pickCfgFile(self) -> str:
        path, _ = QFileDialog.getOpenFileName(
            None,
            "导入 Noron 灵敏度配置",
            str(Path.home()),
            "Noron Config (*.cfg);;All Files (*)",
        )
        return path or ""

    @Slot(result=str)
    def saveCfgFile(self) -> str:
        path, _ = QFileDialog.getSaveFileName(
            None,
            "导出 Noron 灵敏度配置",
            str(Path.home() / "ADX_sensitivity.cfg"),
            "Noron Config (*.cfg);;All Files (*)",
        )
        return path or ""

    @Slot(str)
    def copyToClipboard(self, text: str):
        cb = QApplication.clipboard()
        if cb:
            cb.setText(text)

    @Slot(result=str)
    def getClipboardText(self) -> str:
        cb = QApplication.clipboard()
        return cb.text() if cb else ""

    @Slot(str, result=str)
    def fileToUrl(self, path: str) -> str:
        if not path:
            return ""
        p = Path(path)
        return QUrl.fromLocalFile(str(p.resolve())).toString() if p.is_file() else ""

    @Slot(result=str)
    def getUiSettingsJson(self) -> str:
        defaults = {
            "theme": "default",
            "customBgPath": "",
            "customLogoPath": "",
        }
        if self._settings_path.is_file():
            try:
                saved = json.loads(self._settings_path.read_text(encoding="utf-8"))
                if isinstance(saved, dict):
                    defaults.update(saved)
            except Exception:
                pass
        return json.dumps(defaults)

    @Slot(str)
    def saveUiSettingsJson(self, data_json: str):
        try:
            data = json.loads(data_json)
            self._settings_path.parent.mkdir(parents=True, exist_ok=True)
            self._settings_path.write_text(
                json.dumps(data, ensure_ascii=False, indent=2),
                encoding="utf-8",
            )
        except Exception:
            pass

    @Slot(str, str, result=str)
    def resolveGameLogo(self, game_id: str, version: str) -> str:
        if not self._image_dir.is_dir():
            return ""
        gid = (game_id or "sdez").lower()
        ver = (version or "").strip()

        def find_match(prefix: str, target_ver: str):
            if not target_ver:
                return None
            pat = f"{prefix}_{target_ver}_*"
            for p in sorted(self._image_dir.glob(pat)):
                if p.is_file():
                    return p
            return None

        # 1. Exact region + version
        hit = find_match(gid, ver)
        # 2. SDGA missing -> fallback to SDEZ (JP)
        if hit is None and gid == "sdga":
            hit = find_match("sdez", ver)
        # 3. SDGB missing (e.g. dx23) -> fallback to base sdgb_1.00_dx
        if hit is None and gid == "sdgb":
            hit = find_match("sdgb", "1.00")
        # 4. General fallback -> sdez base or first matching region image
        if hit is None:
            for p in sorted(self._image_dir.glob(f"{gid}_*")):
                if p.is_file():
                    hit = p
                    break
        if hit is None:
            hit = find_match("sdez", "1.00")

        return QUrl.fromLocalFile(str(hit.resolve())).toString() if hit else ""

    @Slot(result=bool)
    def hasBackend(self) -> bool:
        return self._proc is not None and self._proc.poll() is None

    @Slot()
    def shutdown(self):
        if self._proc and self._proc.poll() is None:
            try:
                self.callRpc("shutdown", "{}")
                self._proc.wait(timeout=2)
            except Exception:
                self._proc.kill()


def main():
    os.environ.setdefault("QT_QUICK_CONTROLS_STYLE", "Basic")
    if os.environ.get("WAYLAND_DISPLAY") and not os.environ.get("QT_QPA_PLATFORM"):
        os.environ["QT_QPA_PLATFORM"] = "xcb"
    app = QApplication(sys.argv)
    app.setApplicationName("mai-linux")

    repo_root = Path(__file__).resolve().parent.parent
    backend_bin = find_backend_bin(repo_root)
    plugins_dir = repo_root / "plugins"
    image_dir = repo_root / "image"
    themes_dir = repo_root / "themes"
    bridge = BackendBridge(backend_bin, plugins_dir, image_dir, themes_dir)

    engine = QQmlApplicationEngine()
    engine.rootContext().setContextProperty("backend", bridge)
    qml_file = Path(__file__).resolve().parent / "qml" / "Main.qml"
    engine.load(QUrl.fromLocalFile(str(qml_file)))

    if not engine.rootObjects():
        bridge.shutdown()
        sys.exit(1)

    app.aboutToQuit.connect(bridge.shutdown)
    sys.exit(app.exec())


if __name__ == "__main__":
    main()
