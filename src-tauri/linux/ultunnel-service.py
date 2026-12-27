#!/usr/bin/env python3
"""ULtunnel privileged Linux service daemon (systemd).

Listens on a local Unix stream socket (/run/ultunnel/service.sock) and starts/stops
the installed /usr/local/lib/ultunnel/sing-box binary on behalf of the unprivileged
desktop GUI so TUN mode works without sudo or repeated pkexec prompts.
"""

import argparse
import hashlib
import json
import os
import signal
import socket
import stat
import struct
import subprocess
import sys
import time
from typing import Optional, Tuple

SERVICE_VERSION = "1"
DEFAULT_SOCKET_PATH = "/run/ultunnel/service.sock"
DEFAULT_INSTALL_DIR = "/usr/local/lib/ultunnel"
DEFAULT_SINGBOX_PATH = os.path.join(DEFAULT_INSTALL_DIR, "sing-box")
MAX_REQUEST_BYTES = 32 * 1024


def compute_sha256(path: str) -> str:
    h = hashlib.sha256()
    try:
        with open(path, "rb") as f:
            while True:
                chunk = f.read(65536)
                if not chunk:
                    break
                h.update(chunk)
        return h.hexdigest()
    except OSError:
        return ""


def get_peer_uid(conn: socket.socket) -> Optional[int]:
    """Return peer UID via SO_PEERCRED on Linux (None on non-Linux platforms)."""
    if not hasattr(socket, "SO_PEERCRED"):
        return None
    try:
        creds = conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize("3i"))
        _pid, uid, _gid = struct.unpack("3i", creds)
        return uid
    except OSError:
        return None


def validate_config_path(config_path: str, peer_uid: Optional[int]) -> Optional[str]:
    if not isinstance(config_path, str) or not config_path or "\x00" in config_path:
        return "Некорректный путь к конфигу sing-box"
    if not os.path.isabs(config_path):
        return "Путь к конфигу sing-box должен быть абсолютным"
    if not config_path.lower().endswith(".json"):
        return "Ожидается JSON-файл конфигурации sing-box"
    try:
        st = os.lstat(config_path)
    except OSError:
        return f"Файл конфига не найден: {config_path}"
    if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode):
        return "Конфиг sing-box должен быть обычным файлом (не симлинком)"
    if peer_uid is not None and peer_uid != 0 and st.st_uid != peer_uid:
        return "Нет доступа к указанному файлу конфига"
    return None


def validate_extra_args(extra_args, peer_uid: Optional[int]) -> Optional[str]:
    if extra_args is None:
        return None
    if not isinstance(extra_args, list) or not all(isinstance(x, str) for x in extra_args):
        return "Недопустимые аргументы запуска sing-box"
    if len(extra_args) == 0:
        return None
    if len(extra_args) != 2 or extra_args[0] != "--crash-log":
        return "Недопустимые аргументы запуска sing-box"
    log_path = extra_args[1]
    if not log_path or "\x00" in log_path or not os.path.isabs(log_path):
        return "Некорректный путь --crash-log"
    if not log_path.lower().endswith(".log"):
        return "Файл --crash-log должен иметь расширение .log"
    parent = os.path.dirname(log_path)
    try:
        pst = os.lstat(parent)
    except OSError:
        return "Каталог для --crash-log не существует"
    if not stat.S_ISDIR(pst.st_mode):
        return "Родительский путь --crash-log не является каталогом"
    if peer_uid is not None and peer_uid != 0 and pst.st_uid != peer_uid:
        return "Каталог для --crash-log должен принадлежать текущему пользователю"
    try:
        lst = os.lstat(log_path)
        if stat.S_ISLNK(lst.st_mode) or not stat.S_ISREG(lst.st_mode):
            return "Файл --crash-log не может быть симлинком или спецфайлом"
        if peer_uid is not None and peer_uid != 0 and lst.st_uid not in (peer_uid, 0):
            return "Нет доступа к файлу --crash-log"
    except FileNotFoundError:
        pass
    except OSError:
        return "Не удалось проверить файл --crash-log"
    return None


class SingBoxService:
    def __init__(self, socket_path: str, singbox_path: str, lib_dir: str, work_dir: str):
        self.socket_path = socket_path
        self.singbox_path = os.path.abspath(singbox_path)
        self.lib_dir = os.path.abspath(lib_dir)
        self.work_dir = os.path.abspath(work_dir)
        self.child: Optional[subprocess.Popen] = None
        self.stop_requested = False

    def _refresh_child(self) -> Optional[int]:
        if self.child is None:
            return None
        if self.child.poll() is not None:
            self.child = None
            return None
        return self.child.pid

    def _find_stray_service_singbox_pids(self) -> list:
        """Find stray processes running our exact installed sing-box binary (Linux /proc)."""
        if not os.path.isdir("/proc"):
            return []
        found = []
        my_pid = os.getpid()
        for entry in os.listdir("/proc"):
            if not entry.isdigit():
                continue
            pid = int(entry)
            if pid == my_pid:
                continue
            try:
                exe = os.readlink(f"/proc/{pid}/exe")
            except OSError:
                continue
            # Linux appends " (deleted)" if binary was replaced while running
            if exe == self.singbox_path or exe == f"{self.singbox_path} (deleted)":
                found.append(pid)
        return found

    def stop_singbox(self) -> None:
        if self.child is not None:
            proc = self.child
            self.child = None
            if proc.poll() is None:
                try:
                    proc.terminate()
                except OSError:
                    pass
                deadline = time.monotonic() + 2.0
                while time.monotonic() < deadline:
                    if proc.poll() is not None:
                        break
                    time.sleep(0.05)
                if proc.poll() is None:
                    try:
                        proc.kill()
                    except OSError:
                        pass
                    try:
                        proc.wait(timeout=1.0)
                    except OSError:
                        pass
                    except subprocess.TimeoutExpired:
                        pass

        stray = self._find_stray_service_singbox_pids()
        if stray:
            for pid in stray:
                try:
                    os.kill(pid, signal.SIGTERM)
                except OSError:
                    pass
            deadline = time.monotonic() + 1.5
            while time.monotonic() < deadline:
                if not self._find_stray_service_singbox_pids():
                    break
                time.sleep(0.05)
            for pid in self._find_stray_service_singbox_pids():
                try:
                    os.kill(pid, signal.SIGKILL)
                except OSError:
                    pass

    def start_singbox(
        self, config_path: str, extra_args: list, peer_uid: Optional[int]
    ) -> Tuple[Optional[int], Optional[str]]:
        err = validate_config_path(config_path, peer_uid)
        if err:
            return None, err
        err = validate_extra_args(extra_args, peer_uid)
        if err:
            return None, err
        if not os.path.isfile(self.singbox_path) or not os.access(self.singbox_path, os.X_OK):
            return None, f"Бинарник sing-box не найден: {self.singbox_path}"

        self.stop_singbox()

        env = os.environ.copy()
        prev_ld = env.get("LD_LIBRARY_PATH", "")
        env["LD_LIBRARY_PATH"] = f"{self.lib_dir}:{prev_ld}" if prev_ld else self.lib_dir

        cwd = self.work_dir if os.path.isdir(self.work_dir) else self.lib_dir
        cmd = [self.singbox_path, "run", "-c", config_path] + list(extra_args or [])
        try:
            self.child = subprocess.Popen(
                cmd,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                cwd=cwd,
                env=env,
                start_new_session=True,
                close_fds=True,
            )
            return self.child.pid, None
        except OSError as e:
            return None, f"Не удалось запустить sing-box: {e}"

    def handle_request(self, req: dict, peer_uid: Optional[int]) -> dict:
        op = req.get("op")
        if op == "ping":
            pid = self._refresh_child()
            return {
                "ok": True,
                "service_version": SERVICE_VERSION,
                "singbox_sha256": compute_sha256(self.singbox_path),
                "running": pid is not None,
                "pid": pid,
            }
        if op == "start":
            config_path = req.get("config_path", "")
            extra_args = req.get("extra_args") or []
            pid, err = self.start_singbox(config_path, extra_args, peer_uid)
            if err:
                return {"ok": False, "error": err}
            return {"ok": True, "pid": pid}
        if op == "stop":
            self.stop_singbox()
            return {"ok": True}
        return {"ok": False, "error": f"Неизвестная операция: {op!r}"}

    def _read_line(self, conn: socket.socket) -> Optional[str]:
        conn.settimeout(5.0)
        chunks = []
        total = 0
        while total < MAX_REQUEST_BYTES:
            try:
                data = conn.recv(1024)
            except OSError:
                break
            if not data:
                break
            nl = data.find(b"\n")
            if nl != -1:
                chunks.append(data[:nl])
                break
            chunks.append(data)
            total += len(data)
        raw = b"".join(chunks).strip()
        if not raw:
            return None
        try:
            return raw.decode("utf-8")
        except UnicodeDecodeError:
            return None

    def serve(self) -> None:
        sock_dir = os.path.dirname(self.socket_path)
        if sock_dir:
            os.makedirs(sock_dir, mode=0o755, exist_ok=True)
        try:
            os.unlink(self.socket_path)
        except FileNotFoundError:
            pass

        srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        srv.bind(self.socket_path)
        os.chmod(self.socket_path, 0o666)
        srv.listen(8)
        srv.settimeout(0.5)

        def _on_signal(_signum, _frame):
            self.stop_requested = True

        signal.signal(signal.SIGTERM, _on_signal)
        signal.signal(signal.SIGINT, _on_signal)

        try:
            while not self.stop_requested:
                try:
                    conn, _ = srv.accept()
                except socket.timeout:
                    continue
                except OSError:
                    if self.stop_requested:
                        break
                    continue

                with conn:
                    peer_uid = get_peer_uid(conn)
                    line = self._read_line(conn)
                    if not line:
                        continue
                    try:
                        req = json.loads(line)
                        if not isinstance(req, dict):
                            resp = {"ok": False, "error": "Запрос должен быть JSON-объектом"}
                        else:
                            resp = self.handle_request(req, peer_uid)
                    except json.JSONDecodeError as e:
                        resp = {"ok": False, "error": f"Некорректный JSON: {e}"}
                    try:
                        payload = (json.dumps(resp, ensure_ascii=False) + "\n").encode("utf-8")
                        conn.sendall(payload)
                    except OSError:
                        pass
        finally:
            try:
                srv.close()
            except OSError:
                pass
            try:
                os.unlink(self.socket_path)
            except OSError:
                pass
            self.stop_singbox()


def main() -> int:
    parser = argparse.ArgumentParser(description="ULtunnel privileged Linux service daemon")
    parser.add_argument("--socket", default=DEFAULT_SOCKET_PATH)
    parser.add_argument("--singbox", default=DEFAULT_SINGBOX_PATH)
    parser.add_argument("--lib-dir", default=DEFAULT_INSTALL_DIR)
    parser.add_argument("--work-dir", default="/var/lib/ultunnel")
    args = parser.parse_args()

    svc = SingBoxService(
        socket_path=args.socket,
        singbox_path=args.singbox,
        lib_dir=args.lib_dir,
        work_dir=args.work_dir,
    )
    svc.serve()
    return 0


if __name__ == "__main__":
    sys.exit(main())
