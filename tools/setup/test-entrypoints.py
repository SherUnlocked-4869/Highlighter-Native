"""Offline checks of the NSIS instructions that publish Windows entry points."""

import shlex
import unittest
from pathlib import Path


def instructions(script):
    # Preserve backslashes in Windows paths and quotes inside registry commands.
    for line in script.replace("\\\n", " ").splitlines():
        lexer = shlex.shlex(line, posix=False)
        lexer.whitespace_split = True
        lexer.commenters = ";#"
        parts = tuple(t[1:-1] if t.startswith(("'", '"')) else t for t in lexer)
        if parts:
            yield tuple(t.casefold() for t in parts)


class SetupEntrypoints(unittest.TestCase):
    source = Path(__file__).with_name("HighlighterNative.nsi").read_text(encoding="utf-8-sig")

    def check_setup(self, script):
        rows = list(instructions(script))
        pages = [r[1] for r in rows if r[0] == "!insertmacro" and r[1].startswith("mui_page_")]
        self.assertIn("mui_page_directory", pages)
        self.assertIn("mui_page_instfiles", pages)
        self.assertLess(pages.index("mui_page_directory"), pages.index("mui_page_instfiles"))
        self.assertFalse(any(r[0] == "silentinstall" and r[1] != "normal" for r in rows))
        self.assertIn(("!define", "root", r"$localappdata\programs\highlighter native"), rows)
        self.assertIn(("installdir", "${root}"), rows)

        host = r"$instdir\highlighter-host.exe"
        self.assertIn(("!define", "mui_finishpage_run", host), rows)
        self.assertFalse(any(r[:2] == ("!define", "mui_finishpage_run_parameters") for r in rows))
        menu = r"$smprograms\highlighter native\highlighter native.lnk"
        desktop = r"$desktop\highlighter native.lnk"
        published = r"${dir}\highlighter-host.exe"
        shortcuts = []
        for r in rows:
            if r[0] != "createshortcut":
                continue
            if r[2].rsplit("\\", 1)[-1] in {"highlighter-host.exe", "highlighter-native.exe"}:
                self.assertNotIn("--secondary", "".join(r[3:4]), r)
            if r[1] in {desktop, menu}:
                self.assertIn(r[3:4], [(), ("",)], r)
                shortcuts.append(r[1:3])
        self.assertCountEqual(shortcuts, [(menu, published), (desktop, published), (desktop, host)])

        run = r"software\microsoft\windows\currentversion\run"
        startup = [r for r in rows if r[0] in ("writeregstr", "deleteregvalue") and r[2] == run]
        self.assertCountEqual(startup, [
            ("writeregstr", "hkcu", run, "highlighter native", f'"{host}" --start-to-tray'),
            ("deleteregvalue", "hkcu", run, "highlighter native"),
        ])

    def test_published_entrypoints(self):
        self.check_setup(self.source)

    def test_unrelated_shortcuts(self):
        self.check_setup(self.source + r'''
CreateShortcut "$DESKTOP\Help.lnk" "$INSTDIR\help.pdf"
CreateShortcut "$DESKTOP\Tray.lnk" "$INSTDIR\highlighter-host.exe" "--start-to-tray"
''')

    def test_additional_host_shortcut_cannot_force_a_monitor(self):
        shortcut = r'CreateShortcut "$DESKTOP\Other.lnk" "$INSTDIR\highlighter-host.exe" "--secondary"'
        with self.assertRaises(AssertionError):
            self.check_setup(self.source + "\n" + shortcut)

    def test_rejects_regressions(self):
        for old, new in [
            ("!insertmacro MUI_PAGE_DIRECTORY", "; !insertmacro MUI_PAGE_DIRECTORY"),
            ("Unicode true", "Unicode true\nSilentInstall silent"),
            (r"Programs\Highlighter Native", r"Programs\Highlighter"),
            (r'${DIR}\highlighter-host.exe" ""', r'${DIR}\highlighter-host.exe" "--secondary"'),
            ("!define MUI_FINISHPAGE_RUN ", "!define MUI_FINISHPAGE_RUN_PARAMETERS --secondary\n"
                                           "!define MUI_FINISHPAGE_RUN "),
            (r'"$INSTDIR\highlighter-host.exe" --start-to-tray', r'"$INSTDIR\Highlighter.exe"'),
            ('DeleteRegValue HKCU', 'DeleteRegValue HKLM'),
        ]:
            with self.subTest(change=new):
                changed = self.source.replace(old, new, 1)
                self.assertNotEqual(changed, self.source)
                with self.assertRaises(AssertionError):
                    self.check_setup(changed)


if __name__ == "__main__":
    unittest.main()
