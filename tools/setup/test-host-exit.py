"""Run the installer's exit handshake against private, hidden Python windows only."""

import ctypes as c
from ctypes import wintypes as w
import multiprocessing as mp
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import uuid

HERE = Path(__file__).resolve().parent
REQUEST = 0x8000 + 142
WM_CLOSE = 0x10


def compile_fixture(work, name, case=None):
    compiler = shutil.which("makensis.exe")
    if not compiler:
        cache = Path(os.environ["LOCALAPPDATA"]) / "electron-builder/Cache/nsis-3.0.4.1"
        compiler = next(cache.glob("*/Bin/makensis.exe"), None)
    if not compiler:
        raise RuntimeError("Put NSIS 3 makensis.exe on PATH.")
    root = Path(compiler).parent
    os.environ["NSISDIR"] = str(root.parent if root.name.lower() == "bin" else root)
    source = HERE / "HostExit.nsh"
    version = {
        "new zero": "0.9.3.8",
        "old accept": "0.9.3.21",
        "old cancel": "0.9.3.21",
        "old first": "0.9.3.8",
        "partial first": "0.9.4.0",
        "partial cancel": "0.9.4.1",
        "partial accept": "0.9.4.1",
        "partial drafts": "0.9.4.1",
        "partial recording": "0.9.4.1",
        "drafts": "0.9.4.2",
        "task draft": "0.9.5.0",
        "pending write": "0.9.4.2",
        "current accept": "0.9.4.2",
        "later accept": "0.9.5.0",
    }.get(case, "0.9.3.7")
    if case:
        # Substitute just the version resource (Python's own version is unrelated)
        # and the answer in a private, silent copy. Keep the real comparison,
        # process identity, recording checks and WM_CLOSE delivery.
        code = source.read_text(encoding="utf-8")
        code = code.replace('GetDLLVersion "$4"', 'GetDLLVersion "$EXEPATH"')
        if case in {"old accept", "new zero", "partial accept", "partial drafts", "partial recording"}:
            code = code.replace("/SD IDCANCEL IDOK query_host", "/SD IDOK IDOK query_host")
        if case != "legacy cancel":
            code = code.replace("/SD IDCANCEL IDOK legacy_approved", "/SD IDOK IDOK legacy_approved")
        source = work / "legacy.nsh"
        source.write_text(code, encoding="utf-8")
    (work / "probe.nsi").write_text(rf"""
Unicode true
RequestExecutionLevel user
SilentInstall silent
Name "Handshake test"
VIProductVersion "{version}"
VIAddVersionKey "FileVersion" "{version}"
VIAddVersionKey "FileDescription" "Handshake test"
VIAddVersionKey "LegalCopyright" "Test fixture"
OutFile "probe.exe"
!include "LogicLib.nsh"
Var Previous
Var HostLock
Var Problem
!define HL_HOST_CLASS "{name}"
!define HL_HOST_MUTEX "Local\{name}"
!define HL_RECORD_CLASS "{name}.Recording"
!define HL_HOST_FILE "{Path(sys.executable).name}"
!define HL_EXIT_WAIT_MS 1000
!include "{source}"
Section
  ReadEnvStr $Previous TEST_PREVIOUS
  Call TryReserveForInstall
  ReadEnvStr $0 TEST_CASE
  ${{If}} $0 == "still running"
    ; The host released its lock but is still running. Retry must keep waiting.
    Call TryReserveForInstall
  ${{EndIf}}
  FileOpen $0 "$EXEDIR\problem.txt" w
  FileWriteUTF16LE $0 "$Problem"
  FileClose $0
  SetErrorLevel 20
  ${{If}} $Problem == ""
  ${{AndIf}} $HostLock != 0
    System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "Local\{name}") p .r0'
    ${{If}} $0 != 0
      System::Call 'kernel32::CloseHandle(p r0)'
      System::Call 'kernel32::CloseHandle(p $HostLock) i .r1'
      ${{If}} $1 != 0
        SetErrorLevel 0
      ${{EndIf}}
    ${{EndIf}}
  ${{ElseIf}} $Problem != ""
  ${{AndIf}} $HostLock == 0
    SetErrorLevel 10
  ${{EndIf}}
SectionEnd
""", encoding="utf-8")
    subprocess.run([compiler, "/V2", "/INPUTCHARSET", "UTF8", "probe.nsi"], cwd=work, check=True)


def host(pipe, name, case, reply):
    user, kernel = c.windll.user32, c.windll.kernel32
    kernel.CreateMutexW.restype = w.HANDLE
    kernel.GetModuleHandleW.restype = w.HMODULE
    user.CreateWindowExW.restype = w.HWND
    user.DefWindowProcW.argtypes = (w.HWND, w.UINT, w.WPARAM, w.LPARAM)
    user.DefWindowProcW.restype = c.c_ssize_t
    callback = c.WINFUNCTYPE(c.c_ssize_t, *user.DefWindowProcW.argtypes)

    class WindowClass(c.Structure):
        _fields_ = [
            ("style", w.UINT), ("proc", callback), ("clsExtra", c.c_int),
            ("wndExtra", c.c_int), ("instance", w.HINSTANCE), ("icon", w.HICON),
            ("cursor", w.HANDLE), ("background", w.HBRUSH),
            ("menu", w.LPCWSTR), ("name", w.LPCWSTR),
        ]

    messages = []

    @callback
    def receive(hwnd, msg, wp, lp):
        if msg in (REQUEST, WM_CLOSE):
            messages.append((msg, wp, lp))
            if case == "unresponsive":
                time.sleep(2.5)
            return reply
        return user.DefWindowProcW(hwnd, msg, wp, lp)

    lock = kernel.CreateMutexW(None, False, "Local\\" + name)
    if not lock:
        raise c.WinError()
    if reply is not None:
        instance = w.HINSTANCE(kernel.GetModuleHandleW(None))
        wc = WindowClass(proc=receive, instance=instance, name=name)
        if not user.RegisterClassW(c.byref(wc)) or not user.CreateWindowExW(
            0, name, name, 0, 0, 0, 0, 0, None, None, instance, None
        ):
            raise c.WinError()
        if case == "legacy recording":
            control = WindowClass(proc=receive, instance=instance, name=name + ".Recording")
            if not user.RegisterClassW(c.byref(control)) or not user.CreateWindowExW(
                0, control.name, "", 0, 0, 0, 0, 0, None, None, instance, None
            ):
                raise c.WinError()
    pipe.send("ready")
    msg = w.MSG()
    while True:
        stop = pipe.poll(0.01)
        while user.PeekMessageW(c.byref(msg), None, 0, 0, 1):
            user.DispatchMessageW(c.byref(msg))
        if messages and lock and (reply == 1 or messages[-1][0] == WM_CLOSE):
            # Releasing the object is not sufficient: the process must also exit.
            kernel.CloseHandle(w.HANDLE(lock))
            lock = None
            if case != "still running":
                time.sleep(0.25)
                break
        if stop:
            break
    pipe.send(messages)


def run(work, name):
    def probe(previous, expected):
        env = dict(os.environ, TEST_PREVIOUS=str(previous), TEST_CASE=case)
        result = subprocess.run([work / "probe.exe"], cwd=work, env=env, timeout=8)
        if expected == 2:
            assert result.returncode == 2, (case, result.returncode)
            return
        reason = (work / "problem.txt").read_text(encoding="utf-16-le")
        fragment = {
            "wrong directory": "原安装目录", "recording": "录屏", "data busy": "备份",
            "unresponsive": "没有响应", "still running": "尚未退出", "contended": "占用",
            "legacy recording": "录屏", "new zero": "无法确认退出状态",
            "old first": "旧版无法检查", "old cancel": "旧版无法检查",
            "partial first": "无法完整检查", "partial cancel": "无法完整检查",
            "partial drafts": "文档、录屏与待办 2，译文草稿 3", "partial recording": "录屏",
            "drafts": "截图、白板、贴图与长图 1，文档、录屏与待办 2，译文草稿 3",
            "task draft": "截图、白板、贴图与长图 0，文档、录屏与待办 1，译文草稿 0",
            "pending write": "尚有未保存或正在处理",
        }.get(case, "")
        assert result.returncode == expected and fragment in reason, (case, result.returncode, reason)

    case = "free"
    probe("", 0)
    print("PASS", case)
    for case, reply in [
        ("other installer", None), ("wrong directory", 99), ("no previous", 99),
        ("recording", 2), ("data busy", 3), ("unsupported", 4), ("unknown", 99),
        ("unresponsive", 4), ("still running", 1), ("contended", 1), ("accepted", 1),
        ("legacy accept", 0), ("legacy cancel", 0), ("legacy recording", 0), ("new zero", 0),
        ("old first", 1), ("old cancel", 1), ("old accept", 1),
        ("partial first", 1), ("partial cancel", 1), ("partial accept", 1),
        ("partial drafts", 0x03020105), ("partial recording", 2),
        ("task draft", 0x00010005),
        ("drafts", 0x03020105), ("pending write", 5), ("current accept", 1), ("later accept", 1),
    ]:
        if reply == 0 or case.startswith(("old ", "partial ")) or case in {
            "drafts", "task draft", "pending write", "current accept", "later accept"
        }:
            compile_fixture(work, name, case)
        pipe, child = mp.Pipe()
        proc = mp.Process(target=host, args=(child, name, case, reply), daemon=True)
        proc.start()
        child.close()
        extra = None
        try:
            assert pipe.poll(5) and pipe.recv() == "ready", case
            if case == "contended":
                # Another owner keeps the object alive after the process exits.
                kernel = c.windll.kernel32
                kernel.OpenMutexW.restype = w.HANDLE
                extra = kernel.OpenMutexW(0x100000, False, "Local\\" + name)
                assert extra, case
            previous = {"wrong directory": work, "no previous": ""}.get(case, Path(sys.executable).parent)
            success = case in (
                "accepted", "legacy accept", "old accept", "partial accept", "current accept", "later accept"
            )
            probe(previous, 0 if success else 2 if case == "legacy cancel" else 10)
            assert proc.is_alive() == (not success and case != "contended"), case
        finally:
            if extra:
                kernel.CloseHandle(w.HANDLE(extra))
            if proc.is_alive():
                pipe.send("stop")
            proc.join(5)
        assert proc.exitcode == 0, (case, proc.exitcode)
        expected = [(REQUEST, proc.pid, 1)] if previous and previous != work and reply is not None else []
        if case in {"old first", "old cancel", "partial first", "partial cancel"}:
            # The first request can close releases that miss some drafts.
            expected = []
        if case == "legacy accept":
            expected.append((WM_CLOSE, 0, 0))
        messages = pipe.recv()
        pipe.close()
        assert messages == expected, (case, messages)
        print("PASS", case)


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run without -O so that checks are enabled.")
    with tempfile.TemporaryDirectory(prefix=".tmp-host-exit-", dir=HERE.parents[1]) as folder:
        os.environ.update(TMP=folder, TEMP=folder, TMPDIR=folder)
        unique = "ExitFixture." + uuid.uuid4().hex
        compile_fixture(Path(folder), unique)
        run(Path(folder), unique)
