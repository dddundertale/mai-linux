#!/usr/bin/env python3
import json
import os
import subprocess
import sys
import threading
from pathlib import Path

from PySide6.QtCore import QObject, QUrl, Signal, Slot, Property
from PySide6.QtGui import QGuiApplication
from PySide6.QtQml import QQmlApplicationEngine


def find_backend_bin(repo_root: Path) -> Path:
    for rel in ("target/release/mai-backend", "target/debug/mai-backend"):
        p = repo_root / rel
        if p.is_file():
            return p
    return repo_root / "target/release/mai-backend"


class BackendBridge(QObject):
    rpcResponse = Signal(int, bool, str, str)  # id, ok, data_json, err
    eventReceived = Signal(str, str)          # name, payload_json
    backendExited = Signal(int)

    def __init__(self, backend_bin: Path, parent=None):
        super().__init__(parent)
        self._backend_bin = backend_bin
        self._proc = None
        self._req_id = 0
        self._lock = threading.Lock()
        self._bg_path = ""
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
    app = QGuiApplication(sys.argv)
    app.setApplicationName("mai-linux")

    repo_root = Path(__file__).resolve().parent.parent
    backend_bin = find_backend_bin(repo_root)
    bridge = BackendBridge(backend_bin)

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
